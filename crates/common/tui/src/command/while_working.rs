//! What a line typed while a turn works does. A message, a skill, a recipe, a custom command
//! or a built-in that asks the model (`/compact`, `/review`) waits for the turn, as a message
//! does. Every other command runs at once: the session is busy with the turn, so a copy of it
//! runs the command, and `/skipped 2` shows a long call whole there before it waits its turn ([`crate::repl::session::Repl::beside`]), and what the command set reaches
//! the turn. What would pull the conversation or the files from under the turn stops it first:
//! `/new` and `/clear` at once, `/resume`, `/fork`, `/undo`, `/rewind` and `/diff --review` once the copy
//! found what they are to work on.

use crate::command::Command;
use crate::permissions_command::PermissionsCmd;
use crate::repl::extended_commands::ExtCmd as TeamCmd;
use crate::repl::session_cmds::instructions::InitCmd;
use crate::repl::guard_commands::GuardCmd;
use crate::repl::library_command::SessionsCmd;
use crate::repl::project_command::ProjectCmd;
use kael_approval::application::extensions::ExtCmd;

/// What a line typed while a turn works does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WhileWorking {
    /// The screen does it at once, without the session: help, quit, copy, a typo's note.
    Screen,
    /// A copy of the session runs it at once.
    Now,
    /// It stops the turn, then runs.
    StopFirst,
    /// For the model: it waits for the turn, in the queue, as a message does.
    Queue,
}

/// What `cmd`, typed while a turn works, does. A custom command, skill or recipe is
/// [`Command::Unknown`] until the session looks it up: it is for the model, so it queues; the
/// screen tells a typo apart first ([`WhileWorking::Screen`] then says so at once).
pub fn while_working(cmd: &Command) -> WhileWorking {
    use WhileWorking::{Now, Queue, Screen, StopFirst};
    match cmd {
        Command::Empty | Command::Quit | Command::Help | Command::Learn(_) | Command::Invalid(_) | Command::Copy => Screen,
        Command::Prompt(_) | Command::Shell(_) | Command::Note(_) | Command::Unknown { .. } => Queue,
        Command::Compact(_) | Command::Init(InitCmd::WriteOrChoose | InitCmd::Waited | InitCmd::Update) | Command::Review(_) => Queue,
        Command::Ext(ExtCmd::RunRecipe { .. } | ExtCmd::RunSkill { .. }) => Queue,
        Command::Project(ProjectCmd::Check { fix: true, .. }) => Queue,
        Command::New | Command::Clear => StopFirst,
        _ => Now,
    }
}

/// Whether `cmd` names the conversation it goes on in, or a new one.
pub fn opens_a_conversation(cmd: &Command) -> bool {
    matches!(cmd, Command::New | Command::Clear | Command::Resume(Some(_)) | Command::Fork(Some(_)) | Command::Sessions(SessionsCmd::OwnChats { pick: Some(_), .. }))
}

/// Whether `cmd` goes on in another conversation, or may: `/resume` and `/fork` let the person pick.
pub fn leaves_conversation(cmd: &Command) -> bool {
    opens_a_conversation(cmd) || matches!(cmd, Command::Resume(_) | Command::Fork(_))
}

/// Whether `cmd` changes something the session keeps, so the next command and the session itself
/// have to see it. The rest only show something, however long that takes.
pub fn leaves_a_mark(cmd: &Command) -> bool {
    match cmd {
        Command::SetPin(_)
        | Command::SwitchProvider { .. }
        | Command::SwitchModel { .. }
        | Command::ModelAsks { clear: true }
        | Command::SetRouting(_)
        | Command::SetOrchestrate(_)
        | Command::UncensoredModel(Some(_))
        | Command::Grilling(Some(_))
        | Command::Verify(Some(_))
        | Command::SetThinking(_)
        | Command::SetTools(_)
        | Command::Effort(Some(_))
        | Command::Persistent(Some(_))
        | Command::AutoGuard(Some(_))
        | Command::SetMode(_)
        | Command::Rename(Some(_))
        | Command::Panel(Some(_))
        | Command::Sessions(_)
        | Command::Trust(TeamCmd::Profile(Some(_)))
        | Command::Permissions(PermissionsCmd::Allow(_) | PermissionsCmd::Remove(_) | PermissionsCmd::Dir(_))
        | Command::Guard(GuardCmd::LocalOnly(_) | GuardCmd::AllowChat(_) | GuardCmd::FailoverSet { .. })
        | Command::Ext(ExtCmd::TrustHooks) => true,
        Command::Project(cmd) => !matches!(cmd, ProjectCmd::Overview | ProjectCmd::Notes | ProjectCmd::Check { .. }),
        _ => false,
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
        for line in ["fix the parser", "/compact keep the API", "/review", "/init", "/init update", "/skill tidy src", "/recipe fix-tests", "/my-command arg", "!cargo test", "/project check test fix"] {
            assert_eq!(typed(line), WhileWorking::Queue, "{line}");
        }
    }

    #[test]
    fn no_built_in_command_waits_in_the_queue() {
        for c in crate::command_table::COMMANDS {
            let line = if c.example.is_empty() { c.name } else { c.example };
            let what = typed(line);
            let asks_the_model = matches!(c.name, "/compact" | "/init" | "/review" | "/recipe" | "/skill" | "/project");
            assert!(what != WhileWorking::Queue || asks_the_model, "{line} would wait in the queue");
        }
    }

    #[test]
    fn views_and_settings_run_at_once_and_only_settings_leave_a_mark() {
        for line in ["/status", "/usage", "/model", "/effort", "/mode", "/settings", "/doctor", "/sessions", "/diff", "/diff --all", "/diff --review", "/undo", "/rewind 2", "/resume 2", "/fork", "/fork 2", "/export", "/providers refresh", "/resume", "/rewind", "/skipped", "/skipped 2", "/skipped clear", "/edit", "/init edit", "/memory", "/mcp", "/update"] {
            assert_eq!(typed(line), WhileWorking::Now, "{line}");
        }
        for line in ["/model codex", "/effort high", "/mode plan", "/thinking on", "/tools detail", "/provider off", "/failover paid-fallback off", "/rename parser fix", "/permissions allow Bash(ls:*)", "/providers codex off", "/project map", "/hooks trust"] {
            assert_eq!(typed(line), WhileWorking::Now, "{line}");
            assert!(leaves_a_mark(&parse(line)), "{line}");
        }
        for line in ["/doctor", "/model", "/effort", "/tools", "/tools show", "/diff", "/providers refresh", "/project check test"] {
            assert!(!leaves_a_mark(&parse(line)), "{line}");
        }
    }

    #[test]
    fn help_quit_and_copy_are_the_screens_own() {
        for line in ["/help", "/help diff", "/keys", "/tips", "/whatsnew", "/quit", "/exit", "/copy", "/model nope:x:y"] {
            assert_eq!(typed(line), WhileWorking::Screen, "{line}");
        }
    }

    #[test]
    fn what_may_open_another_conversation_is_known() {
        for line in ["/new", "/clear", "/resume 2", "/fork 2", "/sessions import codex 2"] {
            assert!(leaves_conversation(&parse(line)) && opens_a_conversation(&parse(line)), "{line}");
        }
        for line in ["/resume", "/fork"] {
            assert!(leaves_conversation(&parse(line)) && !opens_a_conversation(&parse(line)), "{line}");
        }
        for line in ["/sessions import codex", "/sessions", "/undo", "/compact", "/rename", "fix it"] {
            assert!(!leaves_conversation(&parse(line)), "{line}");
        }
    }

    #[test]
    fn a_new_conversation_stops_the_turn_first() {
        for line in ["/new", "/clear"] {
            assert_eq!(typed(line), WhileWorking::StopFirst, "{line}");
        }
    }
}
