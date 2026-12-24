//! Which of Claude Code's built-in tools a turn offers the model (`--tools`).
//!
//! Every tool schema is sent on every request, before the prompt. Claude Code 2.1.341's
//! default set costs about 8k tokens of schemas (Workflow, ScheduleWakeup, ReportFindings,
//! ListAgents, Agent, Skill, ToolSearch, ...), several of which cannot work under Kael:
//! nothing wakes a turn that scheduled itself, and jev runs its own workers. The lean set
//! brings a session's first request from about 14.8k to about 6.4k tokens, and a model
//! switch has that much less prefix to write to the prompt cache again.

use kael_approval::domain::mode::Mode;

/// The setting that picks the set: unset for [`BuiltinTools::Lean`], `all` (or `default`)
/// for Claude Code's own default, else a comma- or space-separated list of tool names.
pub const SETTING: &str = "CODE_CLAUDE_TOOLS";

/// What coding needs: a shell, the file tools and the web.
const LEAN: [&str; 8] = ["Bash", "Read", "Edit", "Write", "Glob", "Grep", "WebFetch", "WebSearch"];

/// What plan mode offers from a longer list: [`LEAN`], since every one of those reaches Kael or only
/// reads, and what plans and delegates reading. Others change something without asking anyone
/// (`EnterWorktree` makes a branch, `CronCreate` a schedule).
const PLANNING: [&str; 8] = ["Agent", "Task", "Skill", "ToolSearch", "TodoWrite", "NotebookRead", "LSP", EXIT_PLAN];

/// Shown to a session with a screen for questions ([`super::ClaudeBackend::asking_questions`]).
const ASK: &str = "AskUserQuestion";

/// How plan mode ends; Claude Code's plan instructions name it.
const EXIT_PLAN: &str = "ExitPlanMode";

/// Loads deferred MCP tool schemas when `--tools` restricts the built-in set.
const TOOL_SEARCH: &str = "ToolSearch";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BuiltinTools {
    /// [`LEAN`], the default.
    Lean,
    /// Claude Code's own default set: no `--tools` flag.
    All,
    /// The tools the person listed.
    Listed(Vec<String>),
}

impl BuiltinTools {
    /// The set a [`SETTING`] value asks for.
    pub fn from_setting(value: Option<&str>) -> Self {
        let Some(value) = value.map(str::trim).filter(|v| !v.is_empty()) else { return Self::Lean };
        if matches!(value.to_ascii_lowercase().as_str(), "all" | "default") {
            return Self::All;
        }
        Self::Listed(value.split([',', ' ']).filter(|t| !t.is_empty()).map(String::from).collect())
    }

    /// The `--tools` value for a turn in `mode`, or `None` for Claude Code's default set.
    /// `questions`: the session shows `AskUserQuestion`, so the tool is kept.
    pub fn arg(&self, mode: Mode, questions: bool) -> Option<String> {
        self.arg_for(mode, questions, false)
    }

    /// Like [`BuiltinTools::arg`], and keeps `ToolSearch` when MCP servers are attached.
    pub(super) fn arg_for(&self, mode: Mode, questions: bool, mcp: bool) -> Option<String> {
        let mut tools: Vec<&str> = match self {
            Self::All if mode == Mode::Plan => LEAN.iter().chain(&PLANNING).copied().collect(),
            Self::All => return None,
            Self::Lean => LEAN.to_vec(),
            Self::Listed(names) => names.iter().map(String::as_str).collect(),
        };
        if mode == Mode::Plan {
            tools.retain(|tool| LEAN.contains(tool) || PLANNING.contains(tool) || *tool == ASK);
        }
        let wanted = [(questions, ASK), (mcp, TOOL_SEARCH), (mode == Mode::Plan, EXIT_PLAN)];
        for (on, tool) in wanted {
            if on && !tools.contains(&tool) {
                tools.push(tool);
            }
        }
        Some(tools.join(","))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unset_or_blank_means_lean() {
        assert_eq!(BuiltinTools::from_setting(None), BuiltinTools::Lean);
        assert_eq!(BuiltinTools::from_setting(Some("  ")), BuiltinTools::Lean);
        assert_eq!(BuiltinTools::Lean.arg(Mode::Edit, false).as_deref(), Some("Bash,Read,Edit,Write,Glob,Grep,WebFetch,WebSearch"));
    }

    #[test]
    fn all_keeps_claude_codes_default_set() {
        for v in ["all", "ALL", "default"] {
            assert_eq!(BuiltinTools::from_setting(Some(v)), BuiltinTools::All);
        }
        assert_eq!(BuiltinTools::All.arg(Mode::Auto, true), None);
    }

    #[test]
    fn plan_mode_leaves_out_tools_that_change_something_without_asking() {
        assert_eq!(BuiltinTools::All.arg(Mode::Plan, false).as_deref(), Some("Bash,Read,Edit,Write,Glob,Grep,WebFetch,WebSearch,Agent,Task,Skill,ToolSearch,TodoWrite,NotebookRead,LSP,ExitPlanMode"));
        assert_eq!(BuiltinTools::from_setting(Some("Read,EnterWorktree,Skill")).arg(Mode::Plan, false).as_deref(), Some("Read,Skill,ExitPlanMode"));
    }

    #[test]
    fn mcp_attachments_keep_tool_search_once() {
        assert_eq!(
            BuiltinTools::Lean.arg_for(Mode::Edit, false, true).as_deref(),
            Some("Bash,Read,Edit,Write,Glob,Grep,WebFetch,WebSearch,ToolSearch")
        );
        assert_eq!(
            BuiltinTools::All.arg_for(Mode::Plan, false, true).as_deref(),
            Some("Bash,Read,Edit,Write,Glob,Grep,WebFetch,WebSearch,Agent,Task,Skill,ToolSearch,TodoWrite,NotebookRead,LSP,ExitPlanMode")
        );
    }

    #[test]
    fn a_list_is_taken_as_written() {
        let listed = BuiltinTools::from_setting(Some("Bash, Read,Agent Skill"));
        assert_eq!(listed.arg(Mode::Ask, false).as_deref(), Some("Bash,Read,Agent,Skill"));
    }

    #[test]
    fn questions_and_plan_mode_add_the_tools_they_need_once() {
        assert_eq!(BuiltinTools::Lean.arg(Mode::Plan, true).as_deref(), Some("Bash,Read,Edit,Write,Glob,Grep,WebFetch,WebSearch,AskUserQuestion,ExitPlanMode"));
        let listed = BuiltinTools::from_setting(Some("Bash,ExitPlanMode"));
        assert_eq!(listed.arg(Mode::Plan, false).as_deref(), Some("Bash,ExitPlanMode"));
    }
}
