//! What a tool call may do in Plan mode, whoever asks: nothing is changed, not even with the
//! person's yes or a rule they saved. They leave the mode first.

use std::path::{Component, Path, PathBuf};

use crate::domain::worker_command::{reads, Reads};

/// What Plan mode says to one tool call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InPlan {
    /// It only reads inside the project, or writes the plan itself.
    Allow,
    /// It reads something further away (another folder, the web): that is still the person's
    /// choice, as in any mode.
    Ask,
    /// It changes something, or nothing says that it does not.
    Refuse,
}

/// How Claude Code shows its plan and asks to go on from it.
pub const SHOWS_THE_PLAN: &str = "ExitPlanMode";

/// Tools that only look, by the names Claude Code and the agents over ACP give them.
const LOOKS: &[&str] = &[
    "Read", "Glob", "Grep", "LS", "NotebookRead", "WebFetch", "WebSearch", "read_file", "view_file", "read_many_files", "list_directory", "list_dir", "glob",
    "grep", "grep_search", "search_file_content", "web_fetch", "web_search", "google_web_search",
];

/// Judge a call of `tool` in the project `project`. `command` is a shell command's text and
/// `file` the file a file tool names; `plans` is the folder Claude Code writes its plan to
/// before it shows it.
pub fn in_plan(tool: &str, command: Option<&str>, file: Option<&str>, project: &Path, plans: Option<&Path>) -> InPlan {
    match (tool, command) {
        ("Bash", Some(command)) => match reads(command, project) {
            Reads::Here => InPlan::Allow,
            Reads::Elsewhere => InPlan::Ask,
            Reads::Not => InPlan::Refuse,
        },
        ("Write" | "Edit", _) if file.zip(plans).is_some_and(|(file, plans)| is_plan_file(Path::new(file), plans)) => InPlan::Allow,
        _ if LOOKS.contains(&tool) || tool == SHOWS_THE_PLAN => InPlan::Ask,
        _ => InPlan::Refuse,
    }
}

/// The folder Claude Code writes plans to: in `config` (`CLAUDE_CONFIG_DIR`), else in `~/.claude`.
pub fn plans_folder(config: Option<String>, home: Option<String>) -> Option<PathBuf> {
    let config = config.map(PathBuf::from).or_else(|| home.map(|home| Path::new(&home).join(".claude")))?;
    Some(config.join("plans"))
}

/// A Markdown file right inside the plans folder.
fn is_plan_file(file: &Path, plans: &Path) -> bool {
    file.parent() == Some(plans)
        && file.is_absolute()
        && file.components().all(|c| !matches!(c, Component::ParentDir))
        && file.extension().is_some_and(|e| e == "md")
}

/// What the model is told when Plan mode refuses its call.
pub const REFUSED: &str = "Kael is in plan mode, where nothing may be changed, and the user cannot allow it from here. \
Only read: use Read, Grep and Glob, or plain read-only shell commands (ls, cat, grep, find, git log, git diff) without scripts, \
substitutions or output files. Then answer with the plan. The user leaves plan mode with Shift+Tab or /mode to have it carried out.";

/// [`REFUSED`] for a read-only worker, which has no person to send it on.
pub const REFUSED_WORKER: &str = "This piece of work is read-only: nothing may be changed. Only read: use Read, Grep and Glob, or plain read-only shell commands without scripts, substitutions or output files. Then reply with your report.";

/// The dim line the person sees for it, under the call it is about.
pub const REFUSED_NOTE: &str = "\u{2717} not run: plan mode changes nothing";

#[cfg(test)]
mod tests {
    use super::*;

    fn bash(command: &str) -> InPlan {
        in_plan("Bash", Some(command), None, Path::new("/home/u/app"), None)
    }

    #[test]
    fn a_command_that_only_reads_the_project_runs() {
        for command in [
            "ls -la",
            "git log --oneline -5",
            "git log --oneline | head -3",
            "git diff HEAD~1 -- src/a.rs",
            "git status --short && git branch -a",
            "grep -rn 'fn main' src | head -20",
            "rg --files | wc -l",
            "find . -name '*.rs' -not -path './target/*' 2>/dev/null | head",
            "sed -n '10,40p' src/a.rs",
            "cat src/a.rs | sort | uniq -c",
            "cd src && ls",
            "cat /home/u/app/src/a.rs",
            "cd /home/u/app && git log -3",
            "cd /home/u/app/src && grep -n x a.rs",
            "tree -L 2",
            "node --version",
        ] {
            assert_eq!(bash(command), InPlan::Allow, "{command}");
        }
    }

    #[test]
    fn a_command_that_reads_elsewhere_is_asked_about() {
        for command in ["cat /etc/hosts", "ls ~/.ssh", "cat ../secret.txt", "cat /home/u/app/../other/x", "cat /home/u/application/x", "docker ps", "npm view react"] {
            assert_eq!(bash(command), InPlan::Ask, "{command}");
        }
    }

    #[test]
    fn a_command_that_changes_something_or_could_is_refused() {
        for command in [
            "echo hi > shell.txt",
            "echo hi >> shell.txt",
            "rm -rf victim",
            "mkdir x",
            "touch x",
            "git commit -am x",
            "git add .",
            "git push --force",
            "git branch -D old",
            "git stash",
            "git log --output=x",
            "git diff --outp=x",
            "python3 -c 'print(1)'",
            "cargo test",
            "cargo metadata",
            "npm test",
            "npx tsc --noEmit",
            "make",
            "curl https://example.com",
            "sort -o a a",
            "uniq a b",
            "tree -o out",
            "tree --output=out",
            "find . -delete",
            "find . -name x -exec rm {} +",
            "sed -i s/a/b/ a",
            "cat $(ls)",
            "for f in *; do cat $f; done",
            "ls; rm x",
            "ls & rm x",
            "ls | tee x",
            "ls | xargs rm",
            "./ls",
            "/tmp/ls",
            "PATH=. ls",
            "",
        ] {
            assert_eq!(bash(command), InPlan::Refuse, "{command}");
        }
    }

    #[test]
    fn looking_is_the_persons_choice_and_any_other_tool_is_refused() {
        let judge = |tool: &str| in_plan(tool, None, Some("/home/u/app/a.rs"), Path::new("/home/u/app"), Some(Path::new("/home/u/.claude/plans")));
        for tool in ["Read", "Grep", "WebFetch", "ExitPlanMode"] {
            assert_eq!(judge(tool), InPlan::Ask, "{tool}");
        }
        for tool in ["Write", "Edit", "NotebookEdit", "mcp__db__query", "acp_Write", "Agent", "Bash"] {
            assert_eq!(judge(tool), InPlan::Refuse, "{tool}");
        }
    }

    #[test]
    fn only_the_plan_itself_is_written() {
        let write = |file: &str| in_plan("Write", None, Some(file), Path::new("/home/u/app"), Some(Path::new("/home/u/.claude/plans")));
        assert_eq!(write("/home/u/.claude/plans/add-a-flag.md"), InPlan::Allow);
        for file in ["/home/u/.claude/plans/x.sh", "/home/u/.claude/plans/../settings.md", "/home/u/.claude/plans/a/b.md", "/home/u/.claude/CLAUDE.md", ".claude/plans/x.md", "/home/u/app/.claude/plans/x.md"] {
            assert_eq!(write(file), InPlan::Refuse, "{file}");
        }
    }
}
