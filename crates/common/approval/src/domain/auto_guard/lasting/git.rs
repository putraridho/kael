//! What git cannot take back, and which of its settings run a program.

use crate::domain::auto_skip::{Refusal, Why};

use super::super::command::Simple;
use super::super::script;
use super::{no, AS_IT_IS};

/// Remotes that build and start what is pushed to them.
const REMOTES_THAT_DEPLOY: &[&str] = &["heroku", "dokku", "production", "prod", "live"];

/// The subcommand of a git call and its arguments, past git's own flags.
pub(in super::super) fn git_subcommand(args: &[String]) -> Option<(&str, &[String])> {
    let mut i = 0;
    while let Some(arg) = args.get(i).filter(|arg| arg.starts_with('-')) {
        i += if matches!(arg.as_str(), "-C" | "-c" | "--git-dir" | "--work-tree" | "--namespace" | "--config-env") { 2 } else { 1 };
    }
    args.get(i).map(|sub| (sub.as_str(), &args[i + 1..]))
}

fn is_number(text: &str) -> bool {
    !text.is_empty() && text.chars().all(|c| c.is_ascii_digit())
}

/// `1.2` or `1.2.3`, the latter with anything after it (`1.2.3-rc.1`); `v1` only with its `v`.
fn is_version(word: &str) -> bool {
    let digits = word.strip_prefix('v').unwrap_or(word);
    let parts: Vec<&str> = digits.splitn(3, '.').collect();
    match parts.as_slice() {
        [major] => digits.len() < word.len() && is_number(major),
        [major, minor] => is_number(major) && is_number(minor),
        [major, minor, patch] => is_number(major) && is_number(minor) && patch.starts_with(|c: char| c.is_ascii_digit()),
        _ => false,
    }
}

/// Whether `word`, given to `git push`, is a tag that names a version. A branch can have a version
/// in its name (`release/1.2`, `react-19.0`), so only a name that is nothing else counts, or one
/// that ends the way packages are tagged (`kael-v1.2.0`, `kael@1.2.0`).
fn is_version_tag(word: &str) -> bool {
    let name = word.trim_start_matches('+').rsplit(':').next().unwrap_or(word);
    if name.starts_with("refs/") {
        return name.starts_with("refs/tags/");
    }
    let made_at_run_time = name.strip_prefix('v').is_some_and(|rest| rest.starts_with('$') || script::is_unknown(rest) && !rest.starts_with(|c: char| c.is_alphanumeric()));
    let of_a_package = |version: &str| version.matches('.').count() >= 2 && is_version(version);
    made_at_run_time
        || is_version(name)
        || name.rsplit_once('@').is_some_and(|(_, version)| of_a_package(version))
        || (!name.contains('/') && name.rsplit_once("-v").is_some_and(|(_, version)| of_a_package(version)))
}

/// The names `simple` gives to a tag, with the words of its message among them.
pub(in super::super) fn tag_made(simple: &Simple) -> Vec<String> {
    match git_subcommand(&simple.args).filter(|_| simple.program == "git") {
        Some(("tag", args)) => args.iter().filter(|arg| !arg.starts_with('-')).cloned().collect(),
        _ => Vec::new(),
    }
}

pub(super) fn refuses(simple: &Simple, tags: &[String]) -> Option<Refusal> {
    let (sub, args) = git_subcommand(&simple.args)?;
    let rest = Simple { program: "git".into(), args: args.to_vec() };
    let operands = rest.operands();
    match sub {
        "push" => pushes(simple, &rest, tags),
        "clean" if (rest.letter('x') || rest.letter('X')) && !rest.letter('n') => {
            let named = !operands.is_empty() && operands.iter().all(|path| !path.starts_with(['.', '/', '~', '*', '$']));
            if named { None } else { no("deletes files that git ignores, such as .env", "Leave out -x, or delete the build folder by its name.") }
        }
        "stash" if operands.first() == Some(&"clear") => no("deletes all stashed work", "Leave the stash as it is."),
        "reflog" if matches!(operands.first(), Some(&("expire" | "delete"))) => no("deletes what brings lost commits back", "Leave it as it is."),
        "gc" if args.iter().any(|arg| arg.starts_with("--prune=") && arg != "--prune=never") || (rest.has(&["--prune"]) && !operands.is_empty()) => no("deletes commits that are on no branch", "Run git gc without --prune."),
        "prune" if !rest.letter('n') => no("deletes commits that are on no branch", "Leave them; git gc drops old ones by itself."),
        "filter-repo" | "filter-branch" => no("rewrites every commit of the repository", AS_IT_IS),
        "update-ref" if rest.letter('d') => no("deletes a branch or a tag without a way back", "Use git branch -d."),
        "worktree" if operands.first() == Some(&"remove") && operands.iter().any(|path| path.replace('\\', "/").contains("kael/worktrees/")) => {
            no("deletes the copy a worker of Kael's works in, with what isn't merged yet", "Leave it to Kael, which cleans up by itself.")
        }
        _ => None,
    }
}

fn is_default_branch(name: &str) -> bool {
    let target = name.rsplit(':').next().unwrap_or(name);
    let target = target.strip_prefix("refs/heads/").unwrap_or(target);
    matches!(target, "main" | "master")
}

fn pushes(simple: &Simple, rest: &Simple, tags: &[String]) -> Option<Refusal> {
    let operands = rest.operands();
    let refs = operands.get(1..).unwrap_or_default();
    let lease_on_default = rest.args.iter().any(|arg| {
        arg.strip_prefix("--force-with-lease=").is_some_and(|spec| is_default_branch(spec.split(':').next().unwrap_or(spec)))
            || (arg == "--force-with-lease" && refs.iter().any(|r| is_default_branch(r)))
    });
    let forced = rest.letter('f')
        || rest.args.iter().any(|arg| arg == "--force" || arg == "--mirror")
        || lease_on_default
        || operands.iter().any(|arg| arg.starts_with('+'));
    if forced {
        return no("overwrites commits on the server", "Push to a new branch instead.");
    }
    if rest.letter('d') || rest.has(&["--delete", "--prune"]) || refs.iter().any(|arg| arg.starts_with(':') && arg.len() > 1) {
        return no("deletes a branch or a tag on the server", AS_IT_IS);
    }
    let follows = rest.has(&["--tags", "--follow-tags"]) || simple.args.iter().any(|arg| arg.eq_ignore_ascii_case("push.followtags=true"));
    let new_branch = rest.letter('u') || rest.has(&["--set-upstream"]) || refs.iter().any(|arg| arg.starts_with("HEAD:"));
    let tag = |arg: &&str| *arg == "tag" || arg.contains("refs/tags/") || (!new_branch && (is_version_tag(arg) || tags.iter().any(|tag| tag == arg)));
    if follows || refs.iter().any(tag) {
        return no("pushes a version tag, which can start a release", "Push the branch without the tag.");
    }
    if operands.first().is_some_and(|remote| REMOTES_THAT_DEPLOY.contains(remote)) {
        return no("deploys to a server that people may use", AS_IT_IS);
    }
    None
}

/// Settings that name a program git runs, or a file with more of them: whole sections, and ends of
/// a name.
const SECTIONS_THAT_RUN: &[&str] = &["alias.", "pager.", "filter.", "difftool.", "mergetool.", "include.", "includeif.", "hook.", "url.", "sendemail.", "credential.", "browser.", "guitool.", "man."];
const ENDS_THAT_RUN: &[&str] = &[
    "command", "cmd", "program", "editor", "helper", "driver", "textconv", "path", "hook", "pager", "tool", "pack", "askpass", "gitproxy", "fsmonitor", "external", "difffilter",
    "browser", "templatedir", "worktree", "attributesfile", "vcs", "proxy", ".allow",
];

/// `git config` reads, or changes a setting. A setting for this repository may be changed, but for
/// one that names a program: the person's next git command would run that.
pub(in super::super) fn git_config(args: &[String]) -> Option<Refusal> {
    const READS: &[&str] = &["--get", "--get-all", "--get-regexp", "--get-urlmatch", "--list", "-l", "--show-origin", "--show-scope", "--name-only", "--get-color", "--get-colorbool"];
    if args.iter().any(|arg| READS.contains(&arg.as_str())) {
        return None;
    }
    let mut words: Vec<&str> = Vec::new();
    let mut file: Option<&str> = args.iter().find_map(|arg| arg.strip_prefix("--file="));
    let mut takes: Option<&str> = None;
    for arg in args {
        match takes.take() {
            Some("-f" | "--file") => file = Some(arg),
            Some(_) => {}
            None if matches!(arg.as_str(), "-f" | "--file" | "--blob" | "--type" | "--default" | "--comment") => takes = Some(arg),
            None if !arg.starts_with('-') => words.push(arg),
            None => {}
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
    let of_the_person = args.iter().any(|arg| matches!(arg.as_str(), "--global" | "--system")) || file.is_some_and(|file| file.starts_with(['/', '~', '$']) || file.contains(".."));
    if of_the_person {
        return Some(Refusal::new(Why::RunsLater, "changes git's settings for all of the person's projects").instead("Set it for this repository only, without --global."));
    }
    let key = key.to_ascii_lowercase();
    let edits_all = key.is_empty() && args.iter().any(|arg| arg == "-e" || arg == "--edit" || arg == "edit");
    if edits_all {
        return Some(Refusal::new(Why::RunsLater, "opens an editor and waits for it").instead("Set the one setting by its name."));
    }
    let takes_away = args.iter().any(|arg| arg.starts_with("--unset") || arg == "--remove-section") || matches!(words.first(), Some(&("unset" | "remove-section")));
    let section = SECTIONS_THAT_RUN.iter().any(|section| key.starts_with(section));
    let update = key.starts_with("submodule.") && key.ends_with(".update") && words.iter().any(|word| word.starts_with('!'));
    if takes_away || !(section || update || ENDS_THAT_RUN.iter().any(|end| key.ends_with(end))) {
        return None;
    }
    Some(Refusal::new(Why::RunsLater, format!("changes a git setting that can run commands ({key})")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_version_tag_is_told_from_a_branch() {
        for word in ["v1", "v1.2.3", "1.72.0", "v1.2", "v2.0.0-rc.1", "refs/tags/x", "HEAD:refs/tags/v1.0", "kael-v1.2.0", "release@1.0.0", "@a/b@1.0.0", "v$V"] {
            assert!(is_version_tag(word), "{word}");
        }
        for word in ["main", "fix/v2-api", "feat/1234", "release/next", "release/1.2", "release/v1.2.0", "feature/v2.0", "react-19.0", "chore/bump-serde-1.0.200", "v2.0-dev", "HEAD:refs/heads/v1.2", "2026-12-26", "$BRANCH", "vnext"] {
            assert!(!is_version_tag(word), "{word}");
        }
    }
}
