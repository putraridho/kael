//! What a tool call may do in Plan mode, whoever asks: nothing is changed, not even with the
//! person's yes or a rule they saved. They leave the mode first.

use kael_shared::domain::kbd::{text, word};
use std::path::{Component, Path, PathBuf};

use crate::domain::grantable::PathFacts;
use crate::domain::read_command::{reads, reads_with_facts, Reads};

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

/// Tools that only look, in the names Claude Code and the agents over ACP give them, without case
/// and `_`.
const LOOKS: &[&str] = &[
    "read", "glob", "grep", "ls", "notebookread", "toolsearch", "lsp", "todowrite", "webfetch", "websearch", "readfile", "viewfile", "readmanyfiles",
    "listdirectory", "listdir", "grepsearch", "codebasesearch", "searchfilecontent", "googlewebsearch", "searchweb", "readurlcontent",
];

pub(super) fn looks(tool: &str) -> bool {
    let name: String = tool.strip_prefix("acp_").unwrap_or(tool).chars().filter(|c| *c != '_').collect::<String>().to_ascii_lowercase();
    LOOKS.contains(&name.as_str())
}

/// Judge a call of `tool` in the project `project`. `command` is a shell command's text and
/// `file` the file a file tool names; `plans` is the folder Claude Code writes its plan to
/// before it shows it.
pub fn in_plan(tool: &str, command: Option<&str>, file: Option<&str>, project: &Path, plans: Option<&Path>) -> InPlan {
    in_plan_impl(tool, command, file, project, plans, None)
}

/// [`in_plan`] resolving symlinks through `facts`.
pub fn in_plan_with_facts(tool: &str, command: Option<&str>, file: Option<&str>, project: &Path, plans: Option<&Path>, facts: &dyn PathFacts) -> InPlan {
    in_plan_impl(tool, command, file, project, plans, Some(facts))
}

fn in_plan_impl(tool: &str, command: Option<&str>, file: Option<&str>, project: &Path, plans: Option<&Path>, facts: Option<&dyn PathFacts>) -> InPlan {
    match (tool, command) {
        ("Bash", Some(command)) => {
            let result = match facts {
                Some(facts) => reads_with_facts(command, project, facts),
                None => reads(command, project),
            };
            match result {
                Reads::Here => InPlan::Allow,
                Reads::Elsewhere => InPlan::Ask,
                Reads::Not => InPlan::Refuse,
            }
        }
        ("Write" | "Edit", _) if file.zip(plans).is_some_and(|(file, plans)| is_plan_file(Path::new(file), plans, facts)) => InPlan::Allow,
        ("mcp__kael__party_list" | "mcp__kael__party_read" | "mcp__kael__party_wait", _) => InPlan::Allow,
        _ if looks(tool) || tool == SHOWS_THE_PLAN => InPlan::Ask,
        _ => InPlan::Refuse,
    }
}

/// The folder Claude Code writes plans to: its `plansDirectory` setting when that is inside the
/// project, else `plans` in `config` (`CLAUDE_CONFIG_DIR`) or `~/.claude`.
pub fn plans_folder(setting: Option<&str>, project: &Path, config: Option<String>, home: Option<String>) -> Option<PathBuf> {
    let inside = |dir: &str| {
        let parts = Path::new(dir).strip_prefix(project).unwrap_or(Path::new(dir)).components().filter(|c| *c != Component::CurDir);
        let folder: PathBuf = parts.clone().collect();
        parts.clone().all(|c| matches!(c, Component::Normal(_))).then(|| if folder.as_os_str().is_empty() { project.to_path_buf() } else { project.join(folder) })
    };
    if let Some(folder) = setting.and_then(inside) {
        return Some(folder);
    }
    let config = config.map(PathBuf::from).or_else(|| home.map(|home| Path::new(&home).join(".claude")))?;
    Some(config.join("plans"))
}

/// A Markdown file right inside the plans folder.
fn is_plan_file(file: &Path, plans: &Path, facts: Option<&dyn PathFacts>) -> bool {
    let clean_file: PathBuf = file.components().collect();
    let clean_plans: PathBuf = plans.components().collect();
    let lexical = clean_file.parent() == Some(clean_plans.as_path())
        && (clean_file.is_absolute() || clean_file.has_root())
        && clean_file.components().all(|c| !matches!(c, Component::ParentDir))
        && clean_file.extension().is_some_and(|e| e == "md");
    if !lexical {
        return false;
    }
    let Some(facts) = facts else { return true };
    if facts.is_symlink(&clean_file) || facts.is_symlink(&clean_plans) {
        return false;
    }
    if let (Some(real_file), Some(real_plans)) = (facts.real_path(&clean_file), facts.real_path(&clean_plans)) {
        return real_file.parent() == Some(real_plans.as_path());
    }
    true
}

/// What the model is told when Plan mode refuses its call.
pub const REFUSED: &str = text!("Kael is in plan mode, where nothing may be changed, and the user cannot allow it from here. \
Only read: use Read, Grep and Glob, or plain read-only shell commands (ls, cat, grep, find, git log, git diff) without scripts, \
substitutions or output files. Then answer with the plan. The user leaves plan mode with ", word::SHIFT_TAB, " or /mode to have it carried out.");

/// What the model is told when it shows a plan for a yes in a turn that only reads and that nobody
/// watches (a review, a summary, started in auto mode).
pub const ANSWER_INSTEAD: &str = "This turn only reads, and nobody is there to approve a plan. Don't show one for approval: write what you have as your answer.";

/// [`REFUSED`] for a read-only worker, which has no person to send it on.
pub const REFUSED_WORKER: &str = "This piece of work is read-only: nothing may be changed. Only read: use Read, Grep and Glob, or plain read-only shell commands without scripts, substitutions or output files. Then reply with your report.";

/// The dim line the person sees for it, under the call it is about, in place of [`REFUSED`].
pub const REFUSED_NOTE: &str = "\u{2717} not run: plan mode changes nothing";

/// The same when it only needed a yes (a file outside the project, the web) and nobody could be
/// asked: no setting allows it ahead in this mode.
pub const DENIED_UNASKED: &str = "\u{2717} not run: it reads outside the project, and nobody can be asked in this run";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_is_judged_by_what_it_reads() {
        for (command, expected) in [("git log -3", InPlan::Allow), ("cat /etc/hosts", InPlan::Ask), ("echo hi > shell.txt", InPlan::Refuse)] {
            assert_eq!(in_plan("Bash", Some(command), None, Path::new("/home/u/app"), None), expected, "{command}");
        }
    }

    #[test]
    fn looking_is_the_persons_choice_and_any_other_tool_is_refused() {
        let judge = |tool: &str| in_plan(tool, None, Some("/home/u/app/a.rs"), Path::new("/home/u/app"), Some(Path::new("/home/u/.claude/plans")));
        for tool in ["Read", "Grep", "WebFetch", "ExitPlanMode", "acp_ViewFile", "read_file", "ToolSearch", "LSP", "NotebookRead", "TodoWrite"] {
            assert_eq!(judge(tool), InPlan::Ask, "{tool}");
        }
        for tool in ["Write", "Edit", "NotebookEdit", "mcp__db__query", "acp_Write", "Agent", "Bash", "party_list", "party_read", "party_wait", "mcp__kael__party_start", "mcp__kael__party_send", "mcp__kael__party_stop", "mcp__kael__party_resolve"] {
            assert_eq!(judge(tool), InPlan::Refuse, "{tool}");
        }
        for tool in ["mcp__kael__party_list", "mcp__kael__party_read", "mcp__kael__party_wait"] {
            assert_eq!(judge(tool), InPlan::Allow, "{tool}");
        }
    }

    #[test]
    fn plans_go_where_claude_code_puts_them() {
        let folder = |setting: Option<&str>, config: Option<&str>| plans_folder(setting, Path::new("/home/u/app"), config.map(String::from), Some("/home/u".into())).unwrap().display().to_string().replace('\\', "/");
        assert_eq!(folder(None, None), "/home/u/.claude/plans");
        assert_eq!(folder(None, Some("/c")), "/c/plans");
        assert_eq!(folder(Some("./docs/plans"), Some("/c")), "/home/u/app/docs/plans");
        assert_eq!(folder(Some("/home/u/app/docs"), None), "/home/u/app/docs");
        for outside in ["../plans", "/etc", "a/../../b"] {
            assert_eq!(folder(Some(outside), None), "/home/u/.claude/plans", "{outside}");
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

    #[cfg(unix)]
    #[test]
    fn symlinks_in_plan_mode_ask_instead_of_auto_allowing() {
        let root = std::env::temp_dir().join(format!("kael-plan-symlink-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let proj = root.join("proj");
        std::fs::create_dir_all(&proj).unwrap();
        let secret = root.join("secret.txt");
        std::fs::write(&secret, "top-secret").unwrap();
        std::os::unix::fs::symlink(&secret, proj.join("leak.txt")).unwrap();
        let sys = crate::infrastructure::path_facts::SystemPathFacts;
        assert_eq!(in_plan_with_facts("Bash", Some("cat leak.txt"), None, &proj, None, &sys), InPlan::Ask);
        let _ = std::fs::remove_dir_all(&root);
    }
}
