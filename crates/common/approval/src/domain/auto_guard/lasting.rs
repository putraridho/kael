//! What cannot be undone, or reaches other people: a short list on purpose, so that a run left alone
//! is not stopped by it. The commands themselves are in [`tables`].

mod data;
mod git;
mod tables;

use crate::domain::auto_skip::{Refusal, Why};

use super::command::Simple;
use super::words::is_a_login;

pub(super) use data::is_for_tests;
pub(super) use git::{git_config, git_subcommand, tag_made};

fn no(what: &str, instead: &str) -> Option<Refusal> {
    Some(Refusal::new(Why::CannotUndo, what).instead(instead))
}

fn later(what: &str, instead: &str) -> Option<Refusal> {
    Some(Refusal::new(Why::RunsLater, what).instead(instead))
}

const PUBLISH: &str = "publishes a release, which can't be taken back";
const DEPLOY: &str = "deploys to a server that people may use";
const AS_IT_IS: &str = "Get everything ready and leave this step to the person.";

const DELETES_DATA: &str = "deletes data in a database";
const CLEAN_ONE: &str = "If you need a clean one, make a new database with \"test\" in its name.";

/// Programs a database is changed with.
const DATABASES: &[&str] = &[
    "psql", "mysql", "mariadb", "sqlite3", "sqlite", "duckdb", "mongosh", "mongo", "clickhouse-client", "clickhouse", "cockroach", "sqlcmd", "usql", "pgcli", "mycli", "turso", "wrangler", "bq", "supabase", "cqlsh",
];

/// A recursive delete of a folder that only running the command would name.
pub(super) fn unknown_folder() -> Refusal {
    Refusal::new(Why::CannotUndo, "deletes a folder whose name isn't in the command, so an empty value could delete the wrong one").instead("Write the folder's path out in full.")
}

/// A command that says it only shows what it would do. `-h` at the end asks for help; anywhere else it
/// can name a host.
fn only_shows(simple: &Simple) -> bool {
    let args = &simple.args;
    let dry = args.iter().any(|arg| match arg.split_once('=') {
        Some(("--dry-run", value)) => !matches!(value, "none" | "false"),
        _ => matches!(arg.as_str(), "--dry-run" | "--dryrun" | "--dry" | "--help" | "--snapshot" | "--skip-publish"),
    });
    let asks = args.last().is_some_and(|last| matches!(last.as_str(), "-h" | "--version" | "-V"));
    dry || asks || (tables::RUN_TARGETS.contains(&simple.program.as_str()) && simple.letter('n'))
}

/// A server on this machine: a registry, a cloud's stand-in or a cluster for trying things out.
fn is_here(simple: &Simple) -> bool {
    simple.args.iter().map(|arg| arg.split_once('=').filter(|_| arg.starts_with('-')).map_or(arg.as_str(), |(_, value)| value)).any(|arg| {
        let start = arg.split("://").last().unwrap_or(arg).split(['/', ':']).next().unwrap_or_default();
        matches!(start, "localhost" | "127.0.0.1" | "0.0.0.0" | "host.docker.internal" | "minikube" | "docker-desktop" | "orbstack" | "testpypi") || arg.starts_with("kind-") || arg.starts_with("k3d-")
    })
}

/// `docker-compose`, `php artisan`, `python manage.py`: the call by the name the tables have.
fn by_its_name(simple: &Simple) -> Simple {
    let (program, args) = (simple.program.as_str(), simple.args.as_slice());
    let program = program.split_once('@').map(|(name, _)| name).filter(|name| !name.is_empty()).unwrap_or(program);
    let under = |at: usize| Simple { program: args[at].rsplit('/').next().unwrap_or_default().split('@').next().unwrap_or_default().to_ascii_lowercase(), args: args[at + 1..].to_vec() };
    let first = args.iter().position(|arg| !arg.starts_with('-'));
    match (program, first) {
        ("docker-compose" | "podman-compose", _) => Simple { program: "docker".into(), args: std::iter::once("compose".to_string()).chain(args.iter().cloned()).collect() },
        ("python" | "python3" | "py" | "php" | "ruby", Some(at)) if args[at].ends_with("manage.py") || args[at] == "artisan" || args[at] == "bin/rails" => under(at),
        _ => Simple { program: program.to_string(), args: args.to_vec() },
    }
}

/// What a command is run with, as far as the line it stands in says.
#[derive(Clone, Copy)]
pub(super) struct Around<'a> {
    /// The text it reads: from a pipe or a heredoc.
    pub given: &'a str,
    /// The model sees what it prints.
    pub seen: bool,
    /// The value of a variable that the line sets.
    pub set_to: &'a dyn Fn(&str) -> Option<String>,
    /// The tags that the line made before.
    pub tags: &'a [String],
    /// Whether a file is in a temporary folder.
    pub is_scratch: &'a dyn Fn(&str) -> bool,
}

/// Variables that say which of a project's databases is meant.
const NAMES_THE_DATABASE: &[&str] = &["RAILS_ENV", "MIX_ENV", "NODE_ENV", "APP_ENV", "DJANGO_ENV", "FLASK_ENV", "DATABASE_URL"];

/// Why auto mode doesn't run `simple`.
pub(super) fn refuses(simple: &Simple, around: &Around<'_>) -> Option<Refusal> {
    let simple = &by_its_name(simple);
    let name = simple.program.as_str();
    let words = tables::words_of(name, &simple.args);
    let named = |table| tables::names(table, name, &words);
    if (name == "crontab" && !simple.letter('l')) || (name == "at" && !simple.letter('l') && !simple.args.is_empty()) {
        return later("changes what the computer runs on a schedule", AS_IT_IS);
    }
    if asks_nobody(simple, around) {
        return later("starts an AI that may do everything unasked", "Do the work yourself, or start it without that flag.");
    }
    if only_shows(simple) {
        return None;
    }
    if around.seen && shows_a_login(simple, &words) {
        return Some(Refusal::new(Why::Secret, "would show a password or a login").instead("Use the tool that has the login directly."));
    }
    if named(tables::WIDENS_AN_AI) {
        return later("changes what an AI is connected to or may do", AS_IT_IS);
    }
    if matches!(name, "npm" | "pnpm") && (words.starts_with(&["set".into()]) || words.starts_with(&["config".into(), "set".into()])) {
        return later("changes .npmrc, which says where packages come from", "Give the setting as a flag of the one command.");
    }
    if named(tables::RUNS_LATER) {
        return later("sets up something that runs by itself later", AS_IT_IS);
    }
    if !is_here(simple) {
        if let Some(refusal) = reaches_others(simple, &words) {
            return Some(refusal);
        }
    }
    let for_tests = simple.args.iter().any(|arg| data::is_for_tests(arg)) || NAMES_THE_DATABASE.iter().any(|name| (around.set_to)(name).is_some_and(|value| data::is_for_tests(&value)));
    if named(tables::DELETES_VOLUMES) || (tables::names(&[(&["docker", "podman", "nerdctl"], &["compose down", "system prune"])], name, &words) && (simple.letter('v') || simple.has(&["--volumes"]))) {
        return if for_tests { None } else { no("deletes a volume, and the data in it", "Leave out the volumes.") };
    }
    let spare_database = matches!(name, "redis-cli" | "valkey-cli") && words.first().is_some_and(|word| word == "flushdb") && simple.args.windows(2).any(|pair| pair[0] == "-n" && pair[1] != "0");
    if (named(tables::EMPTIES_A_DATABASE) || (name == "prisma" && simple.has(&["--force-reset", "--accept-data-loss"]))) && !for_tests && !spare_database {
        return no("empties or deletes a database", CLEAN_ONE);
    }
    if matches!(name, "redis-cli" | "valkey-cli") && around.given.to_ascii_lowercase().contains("flushall") {
        return no("empties a database", AS_IT_IS);
    }
    match name {
        "git" => git::refuses(simple, around.tags),
        _ if name.starts_with("mkfs") || matches!(name, "wipefs" | "fdisk" | "parted") => no("wipes a disk", AS_IT_IS),
        "diskutil" if words.first().is_some_and(|sub| sub.starts_with("erase") || sub.starts_with("partition")) => no("wipes a disk", AS_IT_IS),
        "dd" if simple.args.iter().any(|arg| arg.strip_prefix("of=/dev/").is_some_and(|dev| !matches!(dev, "null" | "stdout" | "stderr"))) => no("wipes a disk", AS_IT_IS),
        "supabase" if simple.has(&["--linked"]) && words.iter().any(|word| word == "reset") => no("empties a database on a server", AS_IT_IS),
        _ if DATABASES.contains(&name) => {
            let scratch = for_tests || simple.has(&["--local"]) || (name.starts_with("sqlite") && simple.operands().first().is_some_and(|file| *file == ":memory:" || (around.is_scratch)(file)));
            if scratch || !wipes_a_database(simple, around.given) { None } else { no(DELETES_DATA, CLEAN_ONE) }
        }
        _ => None,
    }
}

/// Folders of another machine or a container that hold nothing to keep.
const SPARE_ELSEWHERE: &[&str] = &["/tmp/", "/var/tmp/", "/var/cache/", "/var/lib/apt/lists/", "/root/.cache/"];

/// Why auto mode doesn't run `simple` on another machine or in a container, where the files are not
/// those Kael knows: only what is lost there for good counts. A container's own files are made again with it.
pub(super) fn refuses_elsewhere(simple: &Simple, around: &Around<'_>, in_a_container: bool) -> Option<Refusal> {
    let recursive = simple.letter('r') || simple.letter('R') || simple.has(&["--recursive"]);
    let deletes = simple.program == "rm" && recursive;
    if deletes && !in_a_container && simple.operands().iter().any(|path| path.starts_with(['/', '~', '$']) && !SPARE_ELSEWHERE.iter().any(|spare| path.starts_with(spare))) {
        return no("deletes a folder on another machine", AS_IT_IS);
    }
    refuses(simple, around).filter(|refusal| refusal.why != Why::RunsLater)
}

/// Whether the arguments say that it is for trying out: `--stage dev`, `myapp-staging`, `DevStack`.
fn is_a_trial(simple: &Simple) -> bool {
    const TRIALS: &[&str] = &["dev", "development", "staging", "preview", "test", "testing", "sandbox", "qa", "uat"];
    let values = simple.args.iter().filter_map(|arg| if arg.starts_with('-') { arg.split_once('=').map(|(_, value)| value) } else { Some(arg) });
    let words: Vec<String> = values.flat_map(super::words_of).collect();
    let says_production = simple.has(&["--prod", "--production"]);
    !says_production && words.iter().any(|word| TRIALS.contains(&word.as_str())) && !words.iter().any(|word| matches!(word.as_str(), "prod" | "production" | "live"))
}

/// Releases, deployments and what is deleted on a server.
fn reaches_others(simple: &Simple, words: &[String]) -> Option<Refusal> {
    let name = simple.program.as_str();
    let named = |table| tables::names(table, name, words);
    let word = |at: usize| words.get(at).map(String::as_str).unwrap_or_default();
    let script = match name {
        "npm" | "pnpm" | "yarn" | "bun" if matches!(word(0), "run" | "run-script") => tables::is_release_script(word(1)),
        "pnpm" | "yarn" | "bun" => tables::is_release_script(word(0)) && (name, word(0)) != ("pnpm", "deploy"),
        "fastlane" | "rake" | "make" | "gmake" | "just" | "task" => words.iter().any(|target| tables::is_release_script(target)),
        "cargo" => word(0) == "release" && (simple.has(&["--execute"]) || simple.letter('x')),
        _ => false,
    };
    let pushes_an_image = matches!(name, "docker" | "podman" | "nerdctl") && simple.has(&["--push"]) && matches!(word(0), "build" | "buildx" | "compose");
    let by_the_api = name == "gh" && word(0) == "api" && words.iter().any(|path| path.trim_end_matches('/').ends_with("/releases")) && !simple.args.iter().any(|arg| arg.eq_ignore_ascii_case("get"))
        && (words.iter().any(|word| word == "post") || simple.letter('f') || simple.letter('F') || simple.has(&["--field", "--raw-field", "--input"]));
    let to_a_channel = name == "eas" && word(0) == "update" && is_a_trial(simple);
    if script || pushes_an_image || by_the_api || (named(tables::PUBLISHES) && !to_a_channel) {
        return no(PUBLISH, AS_IT_IS);
    }
    let to_production = simple.has(&["--prod", "--production"]) || simple.args.windows(2).any(|pair| pair[0] == "--target" && pair[1] == "production") || simple.args.iter().any(|arg| arg == "--target=production");
    let deploys = matches!(name, "vercel" | "netlify" | "ntl") && to_production && !matches!(word(0), "ls" | "list" | "inspect" | "logs" | "env" | "pull" | "build");
    let of_sst = name == "sst" && word(0) == "deploy" && simple.args.iter().any(|arg| arg.contains("prod"));
    if name == "gh" && word(0) == "workflow" && word(1) == "run" && tables::is_release_script(word(2).rsplit('/').next().unwrap_or_default().trim_end_matches(".yml").trim_end_matches(".yaml")) {
        return no("starts a release or a deployment", AS_IT_IS);
    }
    if (deploys || of_sst || named(tables::DEPLOYS)) && !is_a_trial(simple) {
        return no(DEPLOY, AS_IT_IS);
    }
    let public = name == "gh" && match (word(0), word(1)) {
        ("repo", "edit") => simple.args.iter().any(|arg| arg == "public" || arg == "--visibility=public"),
        ("repo" | "gist", "create") => simple.has(&["--public"]) || (word(0) == "gist" && simple.letter('p')),
        _ => false,
    };
    if public {
        return no("makes something public", AS_IT_IS);
    }
    if deletes_on_a_server(simple, words) {
        return no("deletes something on a server, which can't be brought back", AS_IT_IS);
    }
    None
}

/// Parts of an issue or a pull request that anyone who may take them away may put back.
const PUT_BACK_EASILY: &[&str] = &["/labels/", "/labels", "/requested_reviewers", "/assignees", "/reactions/", "/subscription", "/lock"];

fn deletes_on_a_server(simple: &Simple, words: &[String]) -> bool {
    let name = simple.program.as_str();
    let word = |at: usize| words.get(at).map(String::as_str).unwrap_or_default();
    match (name, word(0)) {
        ("gh", "api") => {
            let method = simple.args.iter().enumerate().any(|(at, arg)| {
                let next = simple.args.get(at + 1).map(String::as_str).unwrap_or_default();
                let value = match arg.as_str() { "-X" | "--method" => next, _ => arg.strip_prefix("--method=").or_else(|| arg.strip_prefix("-X")).unwrap_or_default() };
                value.eq_ignore_ascii_case("delete")
            });
            method && !words.iter().any(|path| PUT_BACK_EASILY.iter().any(|part| if part.ends_with('/') { path.contains(part) } else { path.ends_with(part) }))
        }
        ("terraform" | "tofu" | "terragrunt", "apply") => simple.has(&["-destroy", "--destroy"]),
        ("aws", "help") => false,
        ("aws", "s3") if word(1) == "sync" => simple.has(&["--delete"]),
        ("kubectl" | "oc", "delete") => !matches!(word(1).split('/').next().unwrap_or_default(), "pod" | "pods" | "po"),
        _ => tables::names(tables::DELETES_ON_A_SERVER, name, words),
    }
}

/// An AI started so that it asks nobody, or Kael told ahead of time what to allow.
fn asks_nobody(simple: &Simple, around: &Around<'_>) -> bool {
    let is_ai = tables::names(tables::WIDENS_AN_AI, &simple.program, &["mcp".into(), "add".into()]);
    let bypasses = simple.has(tables::ASKS_NOBODY) || simple.args.windows(2).any(|pair| pair[0] == "--permission-mode" && pair[1] == "bypassPermissions");
    is_ai && (bypasses || (matches!(simple.program.as_str(), "kael" | "jev") && (around.set_to)("CODE_ALLOWED_TOOLS").is_some()))
}

/// Statements that a program's own code sends to a database.
pub(super) fn refuses_statements(text: &str) -> Option<Refusal> {
    data::wipes_data(text).then(|| no(DELETES_DATA, CLEAN_ONE)).flatten()
}

fn wipes_a_database(simple: &Simple, given: &str) -> bool {
    let own = simple.args.iter().filter(|arg| arg.contains(char::is_whitespace) || arg.contains('(')).any(|arg| {
        let text = match arg.strip_prefix("--") {
            Some(flag) => flag.split_once('=').map_or("", |(_, text)| text),
            None => arg.strip_prefix(['-']).and_then(|rest| rest.get(1..)).unwrap_or(arg),
        };
        data::wipes_data(text)
    });
    own || data::wipes_data(given)
}

fn shows_a_login(simple: &Simple, words: &[String]) -> bool {
    let name = simple.program.as_str();
    let word = |at: usize| words.get(at).map(String::as_str).unwrap_or_default();
    match name {
        "printenv" => simple.operands().iter().any(|variable| is_a_login(variable)),
        "gh" if word(0) == "auth" && word(1) == "status" => simple.has(&["-t", "--show-token"]),
        "security" if word(0).starts_with("find-") => word(0).ends_with("-password") && (simple.letter('w') || simple.letter('g')),
        "pass" => !words.is_empty() && !matches!(word(0), "ls" | "list" | "find" | "init" | "git" | "insert" | "generate" | "rm" | "mv" | "cp" | "edit"),
        "doppler" if word(0) == "secrets" => words.len() == 1 || matches!(word(1), "get" | "download"),
        "gpg" | "gpg2" => simple.args.iter().any(|arg| arg.starts_with("--export-secret")),
        "aws" if word(0) == "ssm" && word(1).starts_with("get-parameter") => simple.has(&["--with-decryption"]),
        "kubectl" | "oc" if word(0) == "config" && word(1) == "view" => simple.has(&["--raw"]),
        "kubectl" | "oc" if word(0) == "get" => {
            let secret = matches!(word(1).split('/').next().unwrap_or_default(), "secret" | "secrets");
            secret && simple.args.iter().enumerate().any(|(at, arg)| {
                let format = match arg.as_str() { "-o" | "--output" => simple.args.get(at + 1).map(String::as_str), _ => arg.strip_prefix("--output=").or_else(|| arg.strip_prefix("-o")) };
                format.is_some_and(|format| !matches!(format, "name" | "wide"))
            })
        }
        _ => tables::names(tables::SHOWS_A_LOGIN, name, words),
    }
}
