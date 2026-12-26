//! What cannot be undone, or reaches other people: a short list on purpose, so that a run left alone
//! is not stopped by it.

use crate::domain::auto_skip::{Refusal, Why};

use super::command::Simple;

fn no(what: &str, instead: &str) -> Option<Refusal> {
    Some(Refusal::new(Why::CannotUndo, what).instead(instead))
}

const DRY: &[&str] = &["--dry-run", "--dry", "--help", "-h"];
const PUBLISH: &str = "publishes a release, which can't be taken back";
const AS_IT_IS: &str = "Get everything ready and leave this step to the person.";

/// Programs a database is changed with.
const DATABASES: &[&str] = &[
    "psql", "mysql", "mariadb", "sqlite3", "sqlite", "duckdb", "mongosh", "mongo", "clickhouse-client", "clickhouse", "cockroach", "sqlcmd", "usql", "pgcli", "mycli", "turso", "wrangler", "bq", "supabase",
];

/// A recursive delete of a folder that only running the command would name.
pub(super) fn unknown_folder() -> Refusal {
    Refusal::new(Why::CannotUndo, "deletes a folder whose name isn't in the command, so an empty value could delete the wrong one").instead("Write the folder's path out in full.")
}

/// Why auto mode doesn't run `simple`. `whole` is the command line it is part of, `depth` how many
/// shells it is in, and `is_scratch` says whether a file is in a temporary folder.
pub(super) fn refuses(simple: &Simple, whole: &str, depth: usize, is_scratch: impl Fn(&str) -> bool) -> Option<Refusal> {
    if simple.has(DRY) {
        return None;
    }
    let args: Vec<&str> = simple.args.iter().map(String::as_str).collect();
    let words: Vec<&str> = args.iter().copied().filter(|arg| !arg.starts_with('-')).collect();
    let name = simple.program.as_str();
    if let Some(refusal) = publishes(name, &words, simple).or_else(|| removes_a_service(name, &words, simple)) {
        return Some(refusal);
    }
    if depth == 0 && shows_a_login(name, &words, simple) {
        return Some(Refusal::new(Why::Secret, "would show a password or a login").instead("Use the tool that has the login directly."));
    }
    match name {
        "git" => git(simple),
        "dropdb" => no("deletes a database", "Make a new database with another name instead."),
        "redis-cli" if words.iter().any(|word| matches!(word.to_ascii_lowercase().as_str(), "flushall" | "flushdb")) => no("empties a database", AS_IT_IS),
        "mysqladmin" if words.contains(&"drop") => no("deletes a database", AS_IT_IS),
        _ if name.starts_with("mkfs") || matches!(name, "wipefs" | "fdisk" | "parted") => no("wipes a disk", AS_IT_IS),
        "diskutil" if words.first().is_some_and(|sub| sub.starts_with("erase") || sub.starts_with("partition")) => no("wipes a disk", AS_IT_IS),
        "dd" if args.iter().any(|arg| arg.strip_prefix("of=/dev/").is_some_and(|dev| !matches!(dev, "null" | "stdout" | "stderr"))) => no("wipes a disk", AS_IT_IS),
        _ if DATABASES.contains(&name) => {
            let scratch = name.starts_with("sqlite") && words.first().is_some_and(|file| *file == ":memory:" || is_scratch(file));
            if scratch || !wipes_data(whole) { None } else { no("deletes data in a database", "If you need a clean one, make a new database with another name.") }
        }
        "prisma" if words.starts_with(&["migrate", "reset"]) || simple.has(&["--force-reset", "--accept-data-loss"]) => no("empties a database", AS_IT_IS),
        "rails" | "rake" if words.iter().any(|task| matches!(*task, "db:drop" | "db:reset" | "db:purge" | "db:drop:all" | "db:migrate:reset")) => no("deletes a database", AS_IT_IS),
        _ if words.contains(&"manage.py") && words.contains(&"flush") => no("empties a database", AS_IT_IS),
        "manage.py" if words.first() == Some(&"flush") => no("empties a database", AS_IT_IS),
        _ => None,
    }
}

/// SQL that deletes tables or every row.
fn wipes_data(whole: &str) -> bool {
    let text = whole.to_ascii_lowercase().split_whitespace().collect::<Vec<_>>().join(" ");
    let deletes_all = text.match_indices("delete from ").any(|(at, _)| !text[at..].split(';').next().unwrap_or_default().contains(" where "));
    ["drop table", "drop database", "drop schema", "truncate ", "dropdatabase(", ".drop(", "deletemany({})"].iter().any(|sql| text.contains(sql)) || deletes_all
}

fn publishes(name: &str, words: &[&str], simple: &Simple) -> Option<Refusal> {
    let first = words.first().copied().unwrap_or_default();
    let is = match name {
        "npm" | "pnpm" | "yarn" | "bun" => {
            let sub = if name == "yarn" && first == "npm" { words.get(1).copied().unwrap_or_default() } else { first };
            let script = if matches!(sub, "run" | "run-script") { words.get(1).copied().unwrap_or_default() } else { "" };
            matches!(sub, "publish" | "unpublish" | "deprecate" | "dist-tag") && words.get(1) != Some(&"ls") || matches!(script, "publish" | "release" | "deploy" | "deploy:prod" | "deploy:production")
        }
        "cargo" => matches!(first, "publish" | "yank" | "release"),
        "twine" => first == "upload",
        "uv" | "poetry" | "flit" | "hatch" | "pdm" => first == "publish",
        "gem" => matches!(first, "push" | "yank"),
        "docker" | "podman" | "nerdctl" => first == "push" || (matches!(first, "image" | "buildx" | "manifest") && (words.get(1) == Some(&"push") || simple.has(&["--push"]))) || (first == "build" && simple.has(&["--push"])),
        "helm" => first == "push",
        "gh" => matches!((first, words.get(1).copied()), ("release", Some("create" | "delete" | "edit" | "upload" | "delete-asset"))),
        "make" | "just" | "task" | "gmake" => words.iter().any(|target| matches!(*target, "release" | "publish" | "deploy" | "deploy-prod")),
        "vercel" | "netlify" | "ntl" => simple.has(&["--prod", "--production"]),
        "fly" | "flyctl" | "firebase" | "wrangler" | "serverless" | "sls" | "cdk" => matches!(first, "deploy" | "publish"),
        "gcloud" => words.contains(&"deploy"),
        "eas" | "fastlane" | "goreleaser" | "semantic-release" | "release-it" => !matches!(first, "build" | "check" | "init"),
        "vsce" | "ovsx" | "lerna" | "changeset" => first == "publish",
        _ => false,
    };
    if is { no(PUBLISH, AS_IT_IS) } else { None }
}

fn removes_a_service(name: &str, words: &[&str], simple: &Simple) -> Option<Refusal> {
    let first = words.first().copied().unwrap_or_default();
    let second = words.get(1).copied().unwrap_or_default();
    let is = match name {
        "gh" => matches!((first, second), ("repo", "delete" | "archive" | "rename")) || (first == "api" && simple.args.windows(2).any(|w| matches!(w[0].as_str(), "-X" | "--method") && w[1].eq_ignore_ascii_case("delete"))) || simple.args.iter().any(|arg| arg.eq_ignore_ascii_case("-XDELETE") || arg.eq_ignore_ascii_case("--method=delete")),
        "terraform" | "tofu" | "pulumi" => first == "destroy" || (first == "apply" && simple.has(&["-destroy", "--destroy"])),
        "kubectl" | "oc" => first == "delete",
        "helm" => matches!(first, "uninstall" | "delete"),
        "docker" | "podman" | "nerdctl" => (first == "volume" && matches!(second, "rm" | "prune")) || (first == "system" && second == "prune" && simple.has(&["--volumes"])) || (first == "compose" && words.contains(&"down") && (simple.letter('v') || simple.has(&["--volumes"]))),
        "docker-compose" => first == "down" && (simple.letter('v') || simple.has(&["--volumes"])),
        "aws" => words.iter().any(|word| word.starts_with("delete-") || word.starts_with("terminate-")) || (first == "s3" && matches!(second, "rm" | "rb")),
        "gcloud" | "az" | "doctl" | "heroku" | "fly" | "flyctl" => words.iter().any(|word| matches!(*word, "delete" | "destroy" | "apps:destroy" | "pg:reset")),
        "gsutil" => matches!(first, "rm" | "rb") || words.contains(&"rm"),
        "supabase" => simple.has(&["--linked"]) && words.contains(&"reset"),
        _ => false,
    };
    if is { no("deletes something on a server, which can't be brought back", AS_IT_IS) } else { None }
}

fn shows_a_login(name: &str, words: &[&str], simple: &Simple) -> bool {
    match name {
        "gh" => words.starts_with(&["auth", "token"]) || (words.starts_with(&["auth", "status"]) && simple.has(&["-t", "--show-token"])),
        "git" => words.starts_with(&["credential", "fill"]),
        "security" => words.first().is_some_and(|sub| sub.starts_with("find-") && sub.ends_with("-password")) && (simple.letter('w') || simple.letter('g')),
        "pass" => !matches!(words.first(), None | Some(&("ls" | "list" | "find" | "init"))),
        "op" => matches!(words, ["read", ..] | ["item", "get", ..]),
        "gcloud" => words.first() == Some(&"auth") && words.last().is_some_and(|sub| sub.starts_with("print-")),
        "aws" => words.starts_with(&["configure", "export-credentials"]),
        _ => false,
    }
}

/// The subcommand of a git call and its arguments, past git's own flags.
pub(super) fn git_subcommand(args: &[String]) -> Option<(&str, &[String])> {
    let mut i = 0;
    while let Some(arg) = args.get(i).filter(|arg| arg.starts_with('-')) {
        i += if matches!(arg.as_str(), "-C" | "-c" | "--git-dir" | "--work-tree" | "--namespace" | "--config-env") { 2 } else { 1 };
    }
    args.get(i).map(|sub| (sub.as_str(), &args[i + 1..]))
}

/// Whether `word` names a version, as a tag that starts a release does.
fn is_version(word: &str) -> bool {
    let word = word.rsplit('/').next().unwrap_or(word);
    let digits = word.rsplit(['v', '-', '@']).next().unwrap_or(word);
    let digits = if digits.contains('.') { digits } else { word.trim_start_matches('v') };
    let mut parts = digits.split('.');
    parts.clone().count() >= 2 && parts.next().is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit())) && parts.next().is_some_and(|n| n.starts_with(|c: char| c.is_ascii_digit()))
}

fn git(simple: &Simple) -> Option<Refusal> {
    let (sub, args) = git_subcommand(&simple.args)?;
    let rest = Simple { program: "git".into(), args: args.to_vec() };
    let operands = rest.operands();
    match sub {
        "push" => {
            let forced = rest.letter('f') || args.iter().any(|arg| arg == "--force" || arg.starts_with("--force-with-lease") || arg == "--mirror") || operands.iter().any(|arg| arg.starts_with('+'));
            if forced {
                return no("overwrites commits on the server", "Push to a new branch instead.");
            }
            if rest.letter('d') || rest.has(&["--delete", "--prune"]) || operands.iter().skip(1).any(|arg| arg.starts_with(':') && arg.len() > 1) {
                return no("deletes a branch or a tag on the server", AS_IT_IS);
            }
            let tags = rest.has(&["--tags", "--follow-tags"]) || operands.iter().skip(1).any(|arg| *arg == "tag" || arg.contains("refs/tags/") || is_version(arg));
            if tags { no("pushes a version tag, which can start a release", "Push the branch without the tag.") } else { None }
        }
        "clean" if (rest.letter('x') || rest.letter('X')) && !rest.letter('n') => no("deletes files that git ignores, such as .env", "Leave out -x, or delete the build folder by its name."),
        "stash" if matches!(operands.first(), Some(&("clear" | "drop"))) => no("deletes stashed work", "Leave the stash as it is."),
        "reflog" if matches!(operands.first(), Some(&("expire" | "delete"))) => no("deletes what brings lost commits back", "Leave it as it is."),
        "gc" if args.iter().any(|arg| arg.starts_with("--prune=") && arg != "--prune=never") => no("deletes commits that are on no branch", "Run git gc without --prune."),
        "update-ref" if rest.letter('d') => no("deletes a branch or a tag without a way back", "Use git branch -d."),
        _ => None,
    }
}

/// Settings of a repository that only say how git shows things or who commits.
const PLAIN_SETTINGS: &[&str] = &[
    "user.name", "user.email", "init.defaultbranch", "pull.", "push.default", "push.autosetupremote", "core.autocrlf", "core.eol", "core.filemode", "core.quotepath", "core.ignorecase",
    "core.longpaths", "core.abbrev", "color.", "advice.", "branch.", "fetch.", "merge.conflictstyle", "merge.ff", "rerere.", "rebase.", "commit.gpgsign", "tag.gpgsign", "diff.algorithm",
    "diff.renames", "diff.colormoved", "log.", "status.", "gc.auto", "remote.",
];

/// `git config` reads, or changes a setting. Only those of [`PLAIN_SETTINGS`], and only for this
/// repository: others name a program that git runs, or are the person's own for every project.
pub(super) fn git_config(args: &[String]) -> Option<Refusal> {
    const READS: &[&str] = &["--get", "--get-all", "--get-regexp", "--get-urlmatch", "--list", "-l", "--show-origin", "--show-scope", "--name-only", "--get-color", "--get-colorbool"];
    if args.iter().any(|arg| READS.contains(&arg.as_str())) {
        return None;
    }
    let mut words: Vec<&str> = Vec::new();
    let mut skip = false;
    for arg in args {
        if std::mem::take(&mut skip) {
            continue;
        }
        skip = matches!(arg.as_str(), "-f" | "--file" | "--blob" | "--type" | "--default" | "--comment");
        if !arg.starts_with('-') {
            words.push(arg);
        }
    }
    let changes = args.iter().any(|arg| arg == "-e" || arg == "--edit" || arg.starts_with("--unset") || arg.starts_with("--add") || arg.starts_with("--replace") || arg.contains("-section"));
    let (key, sets) = match words.as_slice() {
        [] => ("", changes),
        ["get" | "list" | "get-all", ..] => return None,
        ["set" | "unset", key, ..] => (*key, true),
        ["edit" | "remove-section" | "rename-section", ..] => ("", true),
        [key] => (*key, changes),
        [key, ..] => (*key, true),
    };
    if !sets {
        return None;
    }
    let key = key.to_ascii_lowercase();
    let elsewhere = args.iter().any(|arg| matches!(arg.as_str(), "--global" | "--system" | "-f" | "--file") || arg.starts_with("--file="));
    if elsewhere {
        return Some(Refusal::new(Why::RunsLater, "changes git's settings for all of the person's projects").instead("Set it for this repository only, without --global."));
    }
    // A remote's address is plain; a program on the other side is not.
    let runs = key.ends_with("pack") || key.starts_with("remote.") && key.ends_with("vcs");
    if !runs && PLAIN_SETTINGS.iter().any(|plain| if plain.ends_with('.') { key.starts_with(plain) } else { key == *plain }) {
        return None;
    }
    Some(Refusal::new(Why::RunsLater, format!("changes a git setting that can run commands ({key})")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_version_is_told_from_a_branch() {
        for word in ["v1.2.3", "1.72.0", "refs/tags/v1.0", "kael-v1.2.0", "release@1.0.0"] {
            assert!(is_version(word), "{word}");
        }
        for word in ["main", "fix/v2-api", "feat/1234", "release/next", "v2", "2026-12-26"] {
            assert!(!is_version(word), "{word}");
        }
    }
}
