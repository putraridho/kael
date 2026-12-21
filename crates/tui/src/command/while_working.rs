//! What a line typed while a turn works does. A message, a skill, a recipe, a custom command
//! or a built-in that asks the model (`/compact`, `/review`) waits for the turn, as a message
//! does. A built-in command is not a message: it never waits in that queue. It runs at once,
//! says at once what it changed and applies it before the next turn, or says why it cannot
//! run while a turn works.
//!
//! The session is busy with the turn (the turn holds it until it ends), so what runs at once
//! is either the screen's own doing or a view the session laid out when the turn started.

use crate::command::{Command, McpCmd};
use crate::permissions_command::PermissionsCmd;
use crate::repl::extended_commands::ExtCmd as TeamCmd;
use crate::repl::guard_commands::GuardCmd;
use crate::repl::project_command::ProjectCmd;
use kael_approval::application::extensions::ExtCmd;

/// What a line typed while a turn works does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WhileWorking {
    /// The screen does it at once, without the session: help, quit, copy, a typo's note.
    Screen,
    /// Shown at once, as the session laid it out when the turn started ([`TURN_VIEWS`]).
    View,
    /// Said at once and applied before the next turn: the running turn already has its
    /// model, mode and settings.
    Setting,
    /// For the model: it waits for the turn, in the queue, as a message does.
    Queue,
    /// Cannot run while a turn works; why, in a few words.
    Refused(&'static str),
}

/// The views the session lays out when a turn starts, so they show at once while it works.
/// Each is cheap to lay out (what the session holds, or a small file) and changes nothing.
pub const TURN_VIEWS: [Command; 24] = [
    Command::Status,
    Command::Cost,
    Command::Context,
    Command::Cache,
    Command::Why,
    Command::Config,
    Command::ShowModel,
    Command::ModelAsks { clear: false },
    Command::Effort(None),
    Command::ShowMode,
    Command::ShowOrchestrate,
    Command::ShowThinking,
    Command::Verify(None),
    Command::Persistent(None),
    Command::Workflows,
    Command::Orchestration,
    Command::Agents,
    Command::Worker(None),
    Command::Rename(None),
    Command::Permissions(PermissionsCmd::List),
    Command::Guard(GuardCmd::BudgetShow),
    Command::Guard(GuardCmd::FailoverShow),
    Command::Guard(GuardCmd::Health),
    Command::Ext(ExtCmd::Settings),
];

const NEW_CONVERSATION: &str = "it starts another conversation";
const FILES_IN_USE: &str = "the turn is still changing files";
const NEEDS_TERMINAL: &str = "it needs the terminal";
/// Why the other reads wait: the ones in [`TURN_VIEWS`] are laid out when a turn starts, and
/// these need the session itself.
const SESSION_BUSY: &str = "the session is busy with the turn";

/// What `cmd`, typed while a turn works, does. A custom command, skill or recipe is
/// [`Command::Unknown`] until the session looks it up: it is for the model, so it queues; the
/// screen tells a typo apart first ([`WhileWorking::Screen`] then says so at once).
pub fn while_working(cmd: &Command) -> WhileWorking {
    use WhileWorking::{Queue, Refused, Screen, Setting, View};
    if TURN_VIEWS.contains(cmd) {
        return View;
    }
    match cmd {
        Command::Empty | Command::Quit | Command::Help | Command::Learn(_) | Command::Invalid(_) | Command::Copy | Command::AgentView(_) => Screen,
        Command::Prompt(_) | Command::Shell(_) | Command::Note(_) | Command::Unknown { .. } => Queue,
        Command::Compact(_) | Command::Init | Command::Review(_) => Queue,
        Command::Trust(TeamCmd::Commit(_) | TeamCmd::Pr(_)) => Queue,
        Command::Ext(ExtCmd::RunRecipe { .. } | ExtCmd::RunSkill { .. }) => Queue,
        Command::Project(ProjectCmd::Check { fix: true, .. }) => Queue,
        Command::SetPin(_)
        | Command::SwitchProvider { .. }
        | Command::ModelAsks { clear: true }
        | Command::SetRouting(_)
        | Command::SetOrchestrate(_)
        | Command::UncensoredModel(Some(_))
        | Command::Verify(Some(_))
        | Command::SetThinking(_)
        | Command::Effort(Some(_))
        | Command::Persistent(Some(_))
        | Command::SetMode(_)
        | Command::Rename(Some(_))
        | Command::Panel(Some(_))
        | Command::Trust(TeamCmd::Profile(Some(_)))
        | Command::Permissions(PermissionsCmd::Allow(_) | PermissionsCmd::Remove(_) | PermissionsCmd::Dir(_)) => Setting,
        Command::Guard(
            GuardCmd::BudgetSet(_) | GuardCmd::BudgetClear | GuardCmd::BudgetDaily(_) | GuardCmd::BudgetAllowance(_) | GuardCmd::LocalOnly(_) | GuardCmd::FailoverSet { .. },
        ) => Setting,
        Command::New | Command::Clear | Command::Resume(_) => Refused(NEW_CONVERSATION),
        Command::Undo | Command::Rewind(_) | Command::Diff(_) => Refused(FILES_IN_USE),
        Command::Export(_) => Refused("the turn is not in the conversation yet"),
        Command::Edit | Command::Memory | Command::TerminalSetup { .. } | Command::Mcp(McpCmd::Login(_) | McpCmd::Browse) => Refused(NEEDS_TERMINAL),
        Command::Update | Command::Uninstall => Refused("it reinstalls Kael"),
        Command::Ext(ExtCmd::TrustHooks) => Refused("the turn's hooks are already set"),
        Command::ShowModel
        | Command::ShowOrchestrate
        | Command::UncensoredModel(None)
        | Command::ShowThinking
        | Command::ShowMode
        | Command::Verify(None)
        | Command::Persistent(None)
        | Command::Effort(None)
        | Command::ModelAsks { clear: false }
        | Command::Rename(None)
        | Command::Panel(None)
        | Command::Status
        | Command::Cost
        | Command::Context
        | Command::Cache
        | Command::Why
        | Command::Config
        | Command::Workflows
        | Command::Orchestration
        | Command::Agents
        | Command::Worker(_)
        | Command::Providers { .. }
        | Command::ProbeProviders
        | Command::Mcp(_)
        | Command::Doctor
        | Command::Sessions(_)
        | Command::Project(_)
        | Command::Permissions(_)
        | Command::Guard(_)
        | Command::Trust(_)
        | Command::Ext(_) => Refused(SESSION_BUSY),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::parse;

    fn typed(line: &str) -> WhileWorking {
        while_working(&parse(line))
    }

    #[test]
    fn messages_skills_and_commands_that_ask_the_model_wait_for_the_turn() {
        for line in ["fix the parser", "/compact keep the API", "/review", "/init", "/commit", "/pr", "/skill tidy src", "/recipe fix-tests", "/my-command arg", "!cargo test", "/project check test fix"] {
            assert_eq!(typed(line), WhileWorking::Queue, "{line}");
        }
    }

    #[test]
    fn no_built_in_command_waits_in_the_queue() {
        for c in crate::command_table::COMMANDS {
            let line = if c.example.is_empty() { c.name } else { c.example };
            let what = typed(line);
            let asks_the_model = matches!(c.name, "/compact" | "/init" | "/review" | "/commit" | "/pr" | "/recipe" | "/skill" | "/project");
            assert!(what != WhileWorking::Queue || asks_the_model, "{line} would wait in the queue");
        }
    }

    #[test]
    fn views_show_at_once_and_their_arguments_change_a_setting() {
        for line in ["/status", "/cost", "/usage", "/context", "/model", "/effort", "/mode", "/settings", "/workflows", "/agents", "/budget", "/permissions"] {
            assert_eq!(typed(line), WhileWorking::View, "{line}");
        }
        for line in ["/model codex", "/effort high", "/mode plan", "/thinking on", "/provider off", "/budget usd 5", "/rename parser fix", "/permissions allow Bash(ls:*)", "/providers codex off"] {
            assert_eq!(typed(line), WhileWorking::Setting, "{line}");
        }
    }

    #[test]
    fn help_quit_and_copy_are_the_screens_own() {
        for line in ["/help", "/help diff", "/keys", "/tips", "/whatsnew", "/quit", "/exit", "/copy", "/agentview", "/model nope:x:y"] {
            assert_eq!(typed(line), WhileWorking::Screen, "{line}");
        }
    }

    #[test]
    fn what_would_pull_the_conversation_or_the_files_from_under_the_turn_is_refused() {
        for line in ["/new", "/clear", "/resume", "/rewind 2", "/undo", "/diff", "/export", "/edit", "/update", "/doctor", "/sessions"] {
            assert!(matches!(typed(line), WhileWorking::Refused(_)), "{line}");
        }
    }
}
