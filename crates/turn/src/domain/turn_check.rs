//! Whether a turn already ran the check itself: after its last tool call that may have changed
//! files, the model ran the check (or a command known to check at least as much) on its own,
//! with nothing that could hide its exit status, and every tool result from then on passed.
//! Running the check again would then only repeat it.

use std::path::Path;

use kael_changes::domain::turn_activity::{reads_only, TOOL_FIELD_LIMIT};

/// One thing a turn's tool calls showed, in the order the backend reported it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ToolStep {
    /// A tool call, as its one-line summary (`Bash cargo test`).
    Call(String),
    /// What a tool call returned; `ok` is false when it failed.
    Result { ok: bool },
}

/// Tools whose summary is the shell command they ran.
const SHELL_TOOLS: &[&str] = &["Bash", "shell"];

/// Commands that check at least what one of the quick checks does, and the flags that only
/// widen or quiet them.
struct Covers {
    check: &'static str,
    by: &'static [&'static str],
    flags: &'static [&'static str],
}

const COVERS: &[Covers] = &[
    Covers { check: "cargo check", by: &["cargo check", "cargo build", "cargo test", "cargo clippy"], flags: &["--workspace", "--all-targets", "-q", "--quiet"] },
    Covers { check: "python3 -m pytest -x -q", by: &["python3 -m pytest", "python -m pytest", "pytest"], flags: &["-x", "-q", "-v"] },
    Covers { check: "go build ./...", by: &["go build ./...", "go test ./..."], flags: &["-v"] },
    Covers { check: "npm test", by: &["npm test", "npm run test"], flags: &[] },
    Covers { check: "pnpm run test", by: &["pnpm run test", "pnpm test"], flags: &[] },
    Covers { check: "yarn run test", by: &["yarn run test", "yarn test"], flags: &[] },
];

/// The command the turn ran that already settles `check` in the project at `dir`, when the
/// last such call came after every call that may have changed files and was followed by at
/// least one result per call from it on, all passed.
pub fn ran_check<'a>(steps: &'a [ToolStep], check: &str, dir: &Path) -> Option<&'a str> {
    let (at, command) = steps.iter().enumerate().rev().find_map(|(i, step)| match step {
        ToolStep::Call(line) => runs(line, check, dir).map(|command| (i, command)),
        ToolStep::Result { .. } => None,
    })?;
    let after = &steps[at + 1..];
    let calls: Vec<&str> = after.iter().filter_map(|step| if let ToolStep::Call(line) = step { Some(line.as_str()) } else { None }).collect();
    let results: Vec<bool> = after.iter().filter_map(|step| if let ToolStep::Result { ok } = step { Some(*ok) } else { None }).collect();
    let settled = calls.iter().all(|line| reads_only(line)) && results.len() > calls.len() && results.iter().all(|ok| *ok);
    settled.then_some(command)
}

/// The shell command of `line` when it runs `check`, or a command covering it, in `dir` and
/// nothing else: no pipe, list, redirection to a file or other folder, so its exit status is
/// the check's. A summary as long as the cut-off may be cut, so it never counts.
fn runs<'a>(line: &'a str, check: &str, dir: &Path) -> Option<&'a str> {
    let (tool, command) = line.split_once(' ')?;
    if !SHELL_TOOLS.contains(&tool) || command.chars().count() >= TOOL_FIELD_LIMIT {
        return None;
    }
    let all: Vec<&str> = command.split_whitespace().collect();
    let mut words = match all.as_slice() {
        ["cd", folder, "&&", rest @ ..] if same_folder(folder, dir) => rest,
        ["cd", ..] => return None,
        whole => whole,
    };
    if let [rest @ .., "2>&1"] = words {
        words = rest;
    }
    (words.iter().all(|word| plain(word)) && covers(check, words)).then_some(command.trim())
}

/// Whether a plain shell tool line runs one of the known project checks.
pub fn is_project_check(line: &str) -> bool {
    COVERS.iter().any(|check| runs(line, check.check, Path::new(".")).is_some())
}

/// A word with nothing the shell would read as more than text.
fn plain(word: &str) -> bool {
    !word.is_empty() && word.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '/' | '=' | ':' | '+' | '@' | '%' | ','))
}

/// `folder` names the project folder `dir` itself, as `.` or the same path.
fn same_folder(folder: &str, dir: &Path) -> bool {
    folder == "." || Path::new(folder) == dir
}

/// The words are `check` itself, or a command listed as covering it with only its flags added.
fn covers(check: &str, words: &[&str]) -> bool {
    if check.split_whitespace().eq(words.iter().copied()) {
        return true;
    }
    COVERS.iter().filter(|c| c.check == check).any(|c| {
        c.by.iter().any(|by| {
            let base: Vec<&str> = by.split(' ').collect();
            words.starts_with(&base) && words[base.len()..].iter().all(|word| c.flags.contains(word))
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const DIR: &str = "/work/proj";

    fn call(line: &str) -> ToolStep {
        ToolStep::Call(line.to_string())
    }

    const OK: ToolStep = ToolStep::Result { ok: true };
    const FAILED: ToolStep = ToolStep::Result { ok: false };

    fn ran(steps: &[ToolStep], check: &str) -> Option<String> {
        ran_check(steps, check, Path::new(DIR)).map(String::from)
    }

    #[test]
    fn a_passing_check_after_the_last_edit_settles_it() {
        let steps = [call("Edit /work/proj/src/a.rs"), OK, call("Bash cargo check"), OK];
        assert_eq!(ran(&steps, "cargo check").as_deref(), Some("cargo check"));
        let codex = [call("edit src/a.rs"), call("shell cargo test --workspace"), OK];
        assert_eq!(ran(&codex, "cargo check").as_deref(), Some("cargo test --workspace"));
    }

    #[test]
    fn a_failed_result_after_the_check_does_not() {
        assert_eq!(ran(&[call("Edit a.rs"), OK, call("Bash cargo check"), FAILED], "cargo check"), None);
        let parallel = [call("Bash cargo check"), call("Read a.rs"), OK, FAILED];
        assert_eq!(ran(&parallel, "cargo check"), None, "the failure may be the check's");
    }

    #[test]
    fn a_change_after_the_check_does_not() {
        assert_eq!(ran(&[call("Bash cargo check"), OK, call("Edit a.rs"), OK], "cargo check"), None);
        assert_eq!(ran(&[call("Bash cargo check"), OK, call("Bash git status"), OK], "cargo check"), None, "a shell call may change files");
        let reads = [call("Bash cargo check"), OK, call("Read a.rs"), OK, call("Grep foo"), OK];
        assert_eq!(ran(&reads, "cargo check").as_deref(), Some("cargo check"));
        let again = [call("Bash cargo check"), FAILED, call("Edit a.rs"), OK, call("Bash cargo check"), OK];
        assert_eq!(ran(&again, "cargo check").as_deref(), Some("cargo check"), "the last run counts");
    }

    #[test]
    fn a_missing_result_does_not() {
        assert_eq!(ran(&[call("Bash cargo check")], "cargo check"), None, "a backend that reports no results");
        assert_eq!(ran(&[call("Bash cargo check"), call("Read a.rs"), OK], "cargo check"), None, "fewer results than calls");
    }

    #[test]
    fn anything_that_could_hide_the_exit_status_does_not() {
        for command in [
            "cargo check | tail -20",
            "cargo check 2>&1 | tail",
            "cargo check; echo done",
            "cargo check || true",
            "cargo check && rm -rf target",
            "cargo check > out.txt",
            "cargo check &",
            "FOO=$(x) cargo check",
            "cargo check -p one",
            "cargo test some_test",
            "cargo clippy -- -D warnings",
            "cd /elsewhere && cargo check",
            "cd /work/proj; cargo check",
            "cargo check\nrm -rf src",
        ] {
            assert_eq!(ran(&[call(&format!("Bash {command}")), OK], "cargo check"), None, "{command}");
        }
    }

    #[test]
    fn the_project_folder_and_merged_stderr_are_allowed() {
        for command in ["cd /work/proj && cargo check", "cd /work/proj/ && cargo build 2>&1", "cd . && cargo clippy --all-targets", "cargo test -q 2>&1"] {
            assert!(ran(&[call(&format!("Bash {command}")), OK], "cargo check").is_some(), "{command}");
        }
    }

    #[test]
    fn only_listed_commands_cover_a_quick_check() {
        assert!(ran(&[call("Bash pytest -x"), OK], "python3 -m pytest -x -q").is_some());
        assert!(ran(&[call("Bash go test ./..."), OK], "go build ./...").is_some());
        assert!(ran(&[call("Bash pnpm test"), OK], "pnpm run test").is_some());
        assert_eq!(ran(&[call("Bash cargo test"), OK], "npm test"), None);
        assert_eq!(ran(&[call("Bash cargo check"), OK], "cargo test"), None, "a quick check does not cover the tests");
    }

    #[test]
    fn a_chosen_command_counts_only_as_written() {
        assert!(ran(&[call("Bash make  check"), OK], "make check").is_some());
        assert_eq!(ran(&[call("Bash make check-all"), OK], "make check"), None);
    }

    #[test]
    fn a_summary_that_may_be_cut_does_not() {
        let long = format!("Bash cd /{} && cargo check", "d".repeat(90));
        assert_eq!(ran(&[call(&long), OK], "cargo check"), None);
        assert_eq!(ran(&[call("Task cargo check"), OK], "cargo check"), None, "not a shell call");
    }
}
