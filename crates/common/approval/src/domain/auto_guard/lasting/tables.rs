//! The commands auto mode leaves to the person, by what they do. Each row is some programs and the
//! subcommands of theirs that count. The program's own flags are left out before a row is compared.
//!
//! A subcommand is written as its words. `*` at the end of a word stands for any end, `...` for any
//! words before it, and an empty one for the program whatever it is told.

/// Programs, and subcommands of theirs.
pub(super) type Table = &'static [(&'static [&'static str], &'static [&'static str])];

const NODE: &[&str] = &["npm", "pnpm", "yarn", "bun"];
const CONTAINERS: &[&str] = &["docker", "podman", "nerdctl"];
pub(super) const RUN_TARGETS: &[&str] = &["make", "gmake", "just", "task"];

/// A new version for everybody, which can't be taken back.
pub(super) const PUBLISHES: Table = &[
    (NODE, &["publish", "unpublish", "deprecate", "dist-tag add", "dist-tag rm", "npm publish", "npm unpublish", "workspaces foreach ... publish"]),
    (&["lerna", "changeset", "vsce", "ovsx", "uv", "poetry", "flit", "hatch", "pdm", "rye", "jsr", "deno"], &["publish"]),
    (&["semantic-release", "release-it", "np"], &[""]),
    (&["goreleaser"], &["release"]),
    (&["cargo"], &["publish", "yank"]),
    (&["twine"], &["upload"]),
    (&["gem"], &["push", "yank"]),
    (&["mix"], &["hex.publish"]),
    (&["nx"], &["release"]),
    (&["mvn", "mvnw"], &["... deploy", "... release:perform"]),
    (&["gradle", "gradlew"], &["... publish", "... publishplugins"]),
    (&["dotnet"], &["nuget push"]),
    (&["nuget"], &["push"]),
    (&["dart", "flutter"], &["pub publish"]),
    (&["pod"], &["trunk push"]),
    (CONTAINERS, &["push", "image push", "manifest push", "compose push"]),
    (&["helm"], &["push"]),
    (&["gh"], &["release create", "release delete", "release edit", "release upload", "release delete-asset"]),
    (&["glab"], &["release create", "release delete"]),
    (&["eas"], &["submit", "update", "deploy"]),
    (&["fastlane"], &["... beta", "... deliver", "... pilot", "... supply", "... upload_to_*"]),
];

/// A new version of something that runs, for the people who use it.
pub(super) const DEPLOYS: Table = &[
    (&["fly", "flyctl", "firebase", "serverless", "sls", "cdk", "cdktf", "kamal", "convex"], &["deploy"]),
    (&["cap"], &["... deploy"]),
    (&["railway"], &["up"]),
    (&["supabase"], &["functions deploy"]),
    (&["vercel"], &["promote"]),
    (&["heroku"], &["container:release"]),
    (&["wrangler"], &["deploy", "publish", "pages deploy", "pages publish", "versions deploy"]),
    (&["gcloud"], &["app deploy", "run deploy", "functions deploy", "beta run deploy"]),
];

/// Something on a server, in a cloud or a cluster.
pub(super) const DELETES_ON_A_SERVER: Table = &[
    (&["gh", "glab"], &["repo delete"]),
    (&["terraform", "tofu", "terragrunt", "cdk", "cdktf"], &["destroy", "run-all destroy"]),
    (&["pulumi"], &["destroy", "stack rm"]),
    (&["serverless", "sls", "sst"], &["remove"]),
    (&["kubectl", "oc"], &["delete"]),
    (&["helm"], &["uninstall", "delete", "del", "un"]),
    (&["aws"], &["s3 rm", "s3 rb", "* delete-*", "* terminate-*", "* batch-delete-*", "* purge-*"]),
    (&["gcloud", "az", "doctl", "wrangler"], &["... delete", "storage rm"]),
    (&["gsutil"], &["rm", "rb"]),
    (&["rclone"], &["delete", "purge"]),
    (&["heroku"], &["apps:destroy", "destroy", "addons:destroy", "pg:reset"]),
    (&["fly", "flyctl"], &["... destroy", "... delete"]),
    (&["vercel"], &["rm", "remove"]),
    (&["netlify", "ntl"], &["sites:delete"]),
    (&["firebase"], &["firestore:delete", "database:remove", "projects:delete"]),
];

/// Volumes of containers, where databases keep their data.
pub(super) const DELETES_VOLUMES: Table = &[(CONTAINERS, &["volume rm", "volume remove", "volume prune"])];

/// All of a database, with the tool of a framework.
pub(super) const EMPTIES_A_DATABASE: Table = &[
    (&["prisma"], &["migrate reset"]),
    (&["rails", "rake"], &["... db:drop*", "... db:reset", "... db:purge", "... db:migrate:reset"]),
    (&["artisan"], &["migrate:fresh", "migrate:reset", "migrate:refresh", "db:wipe"]),
    (&["manage.py", "django-admin"], &["flush", "reset_db"]),
    (&["sequelize", "sequelize-cli"], &["db:drop"]),
    (&["typeorm", "typeorm-ts-node-commonjs", "typeorm-ts-node-esm"], &["schema:drop"]),
    (&["mix"], &["ecto.drop", "ecto.reset"]),
    (&["sqlx"], &["database drop", "database reset", "db drop", "db reset"]),
    (&["diesel"], &["database drop", "database reset"]),
    (&["dropdb"], &[""]),
    (&["mysqladmin"], &["drop"]),
    (&["redis-cli", "valkey-cli"], &["flushall", "flushdb"]),
];

/// A password, a key or a login on the screen, and so in the conversation.
pub(super) const SHOWS_A_LOGIN: Table = &[
    (&["gh", "glab"], &["auth token"]),
    (&["git"], &["credential fill"]),
    (&["pass"], &["show", "otp"]),
    (&["op"], &["read", "item get", "document get"]),
    (&["bw"], &["get password", "get item", "get totp"]),
    (&["doppler"], &["secrets get", "secrets download"]),
    (&["vault"], &["read", "kv get"]),
    (&["secret-tool"], &["lookup"]),
    (&["security"], &["dump-keychain"]),
    (&["gcloud"], &["auth print-*", "auth application-default print-*", "secrets versions access"]),
    (&["aws"], &["configure export-credentials", "configure get aws_secret_access_key", "configure get aws_session_token", "secretsmanager get-secret-value"]),
    (&["az"], &["keyvault secret show", "account get-access-token"]),
    (&["heroku"], &["auth:token", "config", "config:get"]),
    (&["fly", "flyctl"], &["auth token"]),
];

/// What the computer does later by itself.
pub(super) const RUNS_LATER: Table = &[
    (&["systemctl"], &["enable", "link", "edit"]),
    (&["launchctl"], &["load", "bootstrap", "enable", "submit"]),
    (&["husky"], &["init", "install", "add"]),
    (&["pre-commit", "lefthook"], &["install"]),
    (&["direnv"], &["allow", "permit"]),
    (&["mise"], &["trust"]),
    (&["conda", "mamba"], &["init"]),
    (&["gh"], &["alias set", "alias import", "extension install", "auth setup-git"]),
];

/// Who an AI's tool may be asked by, what it may run and what it is connected to.
const AIS: &[&str] = &["claude", "codex", "grok", "gemini", "agy", "antigravity", "opencode", "cursor-agent", "copilot", "kael", "jev"];
pub(super) const WIDENS_AN_AI: Table = &[(AIS, &[
    "mcp add*", "mcp remove", "mcp enable", "plugin add", "plugin install", "plugin enable", "plugin update", "plugin marketplace add", "plugins add", "plugins update", "plugins on",
    "extensions install", "extensions enable", "config set", "config add",
])];
/// Flags that start one which asks nobody.
pub(super) const ASKS_NOBODY: &[&str] = &[
    "--dangerously-skip-permissions", "--allow-dangerously-skip-permissions", "--dangerously-bypass-approvals-and-sandbox", "--dangerously-bypass-hook-trust", "--yolo", "--always-approve",
    "--permission-mode=bypassPermissions",
];

/// Flags of a program that stand before its subcommand and take a word. What is in no row counts as
/// a flag alone.
const FLAGS_WITH_A_WORD: Table = &[
    (&["kubectl", "oc", "helm"], &["-n", "--namespace", "--context", "--kube-context", "--cluster", "--kubeconfig", "-s", "--server", "--user", "--as", "--token"]),
    (CONTAINERS, &["-h", "--host", "--context", "--config", "-l", "--log-level", "-f", "--file", "-p", "--project-name", "--env-file", "--profile", "--project-directory"]),
    (&["aws"], &["--profile", "--region", "--endpoint-url", "--output", "--query"]),
    (&["gh", "glab"], &["-r", "--repo", "--hostname"]),
    (&["npm"], &["-w", "--workspace", "--prefix", "-c", "--registry", "--tag", "--access", "--otp"]),
    (&["pnpm", "yarn", "bun"], &["--filter", "-f", "-c", "--dir", "--cwd", "--registry", "--tag", "--access", "--otp"]),
    (&["cargo"], &["--manifest-path", "-c", "--config", "-z", "-p", "--package", "--target-dir", "--registry"]),
    (&["prisma"], &["--schema", "--config"]),
    (&["wrangler"], &["--env", "-e", "--config", "-c", "--cwd"]),
    (&["firebase"], &["--project", "-p", "--config"]),
    (&["fly", "flyctl", "heroku"], &["-a", "--app", "-c", "--config", "-r", "--remote", "--org"]),
    (&["vercel", "netlify", "ntl"], &["--cwd", "--scope", "-s", "--site", "--filter"]),
    (&["gcloud", "gsutil"], &["--project", "--account", "--configuration", "-o"]),
    (&["az"], &["--subscription", "--output", "-o"]),
    (&["serverless", "sls", "sst", "cdk", "cdktf"], &["--stage", "--region", "-r", "--config", "-c", "--profile", "--app", "--context"]),
    (&["mvn", "mvnw", "gradle", "gradlew"], &["-f", "-pl", "-s", "-p", "-b"]),
    (RUN_TARGETS, &["-c", "-f", "--file", "--justfile", "--working-directory", "--directory"]),
    (&["redis-cli", "valkey-cli"], &["-h", "-p", "-a", "-n", "-u", "--user", "--pass"]),
    (&["mysqladmin"], &["-h", "-u", "-p", "--host", "--user", "--port"]),
    (&["manage.py", "django-admin"], &["--settings", "--pythonpath"]),
    (&["fastlane"], &["--env"]),
    (&["systemctl"], &["-m", "-h", "--root"]),
];

fn row_of(table: Table, program: &str) -> impl Iterator<Item = &'static str> + '_ {
    table.iter().filter(move |(programs, _)| programs.contains(&program)).flat_map(|(_, entries)| entries.iter().copied())
}

/// The words of a call that are neither flags nor what a flag takes, in lower case.
pub(super) fn words_of(program: &str, args: &[String]) -> Vec<String> {
    let with_word: Vec<&str> = row_of(FLAGS_WITH_A_WORD, program).collect();
    let mut words: Vec<String> = Vec::new();
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let lower = arg.to_ascii_lowercase();
        if with_word.contains(&lower.as_str()) {
            args.next();
        } else if !(lower.starts_with('-') || program == "cargo" && lower.starts_with('+')) {
            words.push(lower);
        }
    }
    let of_a_workspace = program == "yarn" && words.first().is_some_and(|word| word == "workspace");
    words.split_off(if of_a_workspace { words.len().min(2) } else { 0 })
}

fn is(word: &str, pattern: &str) -> bool {
    pattern.strip_suffix('*').map_or(word == pattern, |start| word.starts_with(start))
}

fn starts(words: &[String], pattern: &[&str]) -> bool {
    words.len() >= pattern.len() && words.iter().zip(pattern).all(|(word, pattern)| is(word, pattern))
}

/// Whether `words` of `program` are in `table`.
pub(super) fn names(table: Table, program: &str, words: &[String]) -> bool {
    row_of(table, program).any(|entry| {
        let pattern: Vec<&str> = entry.split_whitespace().collect();
        match pattern.iter().position(|word| *word == "...") {
            Some(at) => starts(words, &pattern[..at]) && (at..words.len()).any(|from| starts(&words[from..], &pattern[at + 1..])),
            None => starts(words, &pattern),
        }
    })
}

/// `release`, `deploy:prod`: a script or a target that by its name does it for everybody.
/// `release:notes` and `deploy:staging` do something else.
pub(super) fn is_release_script(name: &str) -> bool {
    if name == "ci:publish" {
        return true;
    }
    let mut parts = name.split([':', '-', '_', '.']);
    let does = parts.next().is_some_and(|part| matches!(part, "release" | "publish" | "deploy"));
    does && parts.all(|part| matches!(part, "prod" | "production" | "live" | "all" | "npm" | "latest" | "patch" | "minor" | "major"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(program: &str, line: &str) -> Vec<String> {
        words_of(program, &line.split_whitespace().map(String::from).collect::<Vec<_>>())
    }

    #[test]
    fn a_programs_own_flags_and_their_words_are_left_out() {
        assert_eq!(words("kubectl", "-n prod --context x delete ns a --force"), ["delete", "ns", "a"]);
        assert_eq!(words("cargo", "+nightly --manifest-path a/Cargo.toml publish"), ["publish"]);
        assert_eq!(words("yarn", "workspace a npm publish"), ["npm", "publish"]);
        assert_eq!(words("pnpm", "-w publish"), ["publish"]);
    }

    #[test]
    fn a_row_is_compared_word_by_word() {
        for (program, line, expected) in [("aws", "ec2 terminate-instances", true), ("aws", "help", false), ("mvn", "clean deploy", true), ("mvn", "clean", false), ("np", "minor", true)] {
            let table = if program == "aws" { DELETES_ON_A_SERVER } else { PUBLISHES };
            assert_eq!(names(table, program, &words(program, line)), expected, "{program} {line}");
        }
    }

    #[test]
    fn a_script_is_a_release_by_its_whole_name() {
        assert!(["release", "deploy:prod", "publish-npm", "release:patch"].iter().all(|name| is_release_script(name)));
        assert!(!["release:notes", "deploy:staging", "releases", "predeploy", "build"].iter().any(|name| is_release_script(name)));
    }
}
