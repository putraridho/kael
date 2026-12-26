//! Running a line on a task of its own: its stop channel, its confirmations, its start.

use std::future::Future;
use std::pin::Pin;

use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use super::tty_io::{show, text_width};
use crate::app::screen_state::App;
use crate::command as commands;
use super::beside::Beside;
use crate::console::front::Front;
use crate::render::Style;
use crate::repl::session::turn_race::Interrupt;
use crate::repl::session::{Confirm, Flow, Io, Repl};
use crate::repl::session_cmds::instructions::InitCmd;
use crate::tty::frontend_screen::Screen;

/// Stop requests from the screen, as the session's [`Interrupt`].
pub(super) struct Stops(pub(super) mpsc::UnboundedReceiver<()>);

impl Interrupt for Stops {
    fn wait(&mut self) -> Pin<Box<dyn Future<Output = ()> + Send + '_>> {
        Box::pin(async move {
            if self.0.recv().await.is_none() {
                std::future::pending::<()>().await;
            }
        })
    }

    fn drain(&mut self) {
        while self.0.try_recv().is_ok() {}
    }
}

/// Yes/no questions from commands, answered on a card.
pub(super) struct CardConfirm(pub(super) Option<Front>);

impl Confirm for CardConfirm {
    fn confirm(&mut self, question: &str) -> bool {
        let question = question.trim_end().trim_end_matches("[y/N]").trim_end();
        self.0.as_ref().is_some_and(|f| f.confirm(question))
    }
}

/// A finished line: the session back, its stop channel back, and what to do next.
pub(super) type Done = (Repl, Stops, Flow);

/// Give the planner of the `open` pieces a turn to collect their results, on a task of its own, if the session
/// is idle.
pub(super) fn start_call_back(idle: &mut Option<(Repl, Stops)>, beside: &mut Beside, open: kael_orchestration::domain::open_tasks::OpenTasks) -> Option<JoinHandle<Done>> {
    let (mut repl, mut stops) = idle.take()?;
    beside.open(&mut repl, false);
    Some(tokio::spawn(async move {
        let mut confirm = CardConfirm(repl.console.front());
        let flow = {
            let mut io = Io { interrupt: &mut stops, confirm: Some(&mut confirm) };
            repl.collect_workers(&open, &mut io).await
        };
        (repl, stops, flow)
    }))
}

/// Whether `cmd` may ask a model, and so hand work to workers that ask the person things: the
/// conversation has to be known while it runs, also when it is the first line of one.
fn may_start_a_turn(cmd: &commands::Command) -> bool {
    use commands::Command as C;
    matches!(cmd, C::Prompt(_) | C::Ext(_) | C::Init(_) | C::Review(_) | C::Project(_) | C::Edit | C::Skipped(crate::repl::skipped_cmds::SkippedCmd::Run(_)) | C::Unknown { .. })
}

/// The command `line` types. An `/init` that `waited` opens no choice over what is typed by now.
fn command_of(line: &str, waited: bool) -> commands::Command {
    match commands::parse(line) {
        commands::Command::Init(InitCmd::WriteOrChoose) if waited => commands::Command::Init(InitCmd::Waited),
        cmd => cmd,
    }
}

/// Start running `line` on its own task, if the session is idle. The line is printed above
/// first, as it stays in the scrollback. `waited` when it was not typed just now.
pub(super) fn start(idle: &mut Option<(Repl, Stops)>, beside: &mut Beside, line: &str, waited: bool, style: Style, screen: &mut Screen<std::io::Stdout>, app: &mut App) -> Option<JoinHandle<Done>> {
    let (mut repl, mut stops) = idle.take()?;
    app.suggestion = None;
    show_sent(line, style, screen, app);
    if matches!(commands::parse(line), commands::Command::Prompt(_)) {
        app.session_name = repl.engine.name_from_first_message(line).map(String::from);
    }
    let cmd = command_of(line, waited);
    if may_start_a_turn(&cmd) {
        app.conversation = Some(repl.engine.start_conversation());
    }
    if matches!(cmd, commands::Command::New | commands::Command::Clear | commands::Command::Resume(Some(_)) | commands::Command::Fork(Some(_))) {
        beside.leave_conversation();
    }
    if matches!(cmd, commands::Command::Rename(Some(_))) {
        beside.names.given(&repl);
    }
    beside.open(&mut repl, commands::while_working::leaves_conversation(&cmd));
    Some(tokio::spawn(async move {
        let mut confirm = CardConfirm(repl.console.front());
        let flow = {
            let mut io = Io { interrupt: &mut stops, confirm: Some(&mut confirm) };
            repl.handle(cmd, &mut io).await
        };
        (repl, stops, flow)
    }))
}

/// The line the person sent, above the live area.
pub(super) fn show_sent(line: &str, style: Style, screen: &mut Screen<std::io::Stdout>, app: &mut App) {
    let line = match commands::parse(line) {
        commands::Command::Resume(Some(picked)) if std::path::Path::new(&picked).is_absolute() => "/resume",
        _ => line,
    };
    let first = app.sent == 0;
    app.sent += 1;
    if matches!(commands::parse(line), commands::Command::Shell(_)) {
        if !first {
            show(screen, app, "", style);
        }
    } else {
        let stamp = crate::render::local_clock();
        let block = crate::render::sent_block(line, first, stamp.as_deref(), style, text_width(app));
        show(screen, app, &block, style);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_plain_init_is_another_command_after_it_waited() {
        assert_eq!(command_of("/init", true), commands::Command::Init(InitCmd::Waited));
        for (line, waited) in [("/init", false), ("/init update", true), ("/init edit", true), ("/review", true), ("fix it", true)] {
            assert_eq!(command_of(line, waited), commands::parse(line), "{line}");
        }
    }
}
