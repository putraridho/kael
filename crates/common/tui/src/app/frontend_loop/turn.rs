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
    beside.open(&mut repl);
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
fn may_start_a_turn(cmd: &commands::Command, project: &std::path::Path) -> bool {
    use commands::Command as C;
    matches!(cmd, C::Init(init) if init.asks_the_model(project)) || matches!(cmd, C::Prompt(_) | C::Ext(_) | C::Review(_) | C::Project(_) | C::Edit | C::Unknown { .. })
}

/// The command `line` types; `queued` when it waited for a turn first.
fn command_of(line: &str, queued: bool) -> commands::Command {
    match commands::parse(line) {
        commands::Command::Init(InitCmd::WriteOrChoose) if queued => commands::Command::Init(InitCmd::Waited),
        cmd => cmd,
    }
}

/// Start running `line` on its own task, if the session is idle. The line is printed above
/// first, as it stays in the scrollback. `queued` when it waited for a turn first.
pub(super) fn start(idle: &mut Option<(Repl, Stops)>, beside: &mut Beside, line: &str, queued: bool, style: Style, screen: &mut Screen<std::io::Stdout>, app: &mut App) -> Option<JoinHandle<Done>> {
    let (mut repl, mut stops) = idle.take()?;
    app.suggestion = None;
    show_sent(line, style, screen, app);
    if matches!(commands::parse(line), commands::Command::Prompt(_)) {
        app.session_name = repl.engine.name_from_first_message(line).map(String::from);
    }
    let cmd = command_of(line, queued);
    if may_start_a_turn(&cmd, &app.project) {
        app.conversation = Some(repl.engine.start_conversation());
    }
    if matches!(cmd, commands::Command::New | commands::Command::Clear | commands::Command::Resume(Some(_)) | commands::Command::Fork(Some(_))) {
        beside.leave_conversation();
    }
    beside.open(&mut repl);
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
    fn init_starts_a_turn_only_where_it_asks_the_model() {
        let dir = kael_testkit::scratch_dir::unique_scratch_dir("turn", "init");
        let starts = |line: &str| may_start_a_turn(&command_of(line, false), &dir);
        assert_eq!((starts("/init"), starts("/init update"), starts("/init edit"), starts("/memory")), (true, true, false, false));
        std::fs::write(dir.join("AGENTS.md"), "rules").unwrap();
        assert_eq!((starts("/init"), starts("/init update"), starts("/init edit"), starts("/memory")), (false, true, false, false));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn only_a_plain_init_is_another_command_after_it_waited() {
        assert_eq!(command_of("/init", true), commands::Command::Init(InitCmd::Waited));
        assert_eq!(command_of("/init", false), commands::Command::Init(InitCmd::WriteOrChoose));
        for line in ["/init update", "/init edit", "/review", "fix it"] {
            assert_eq!(command_of(line, true), commands::parse(line), "{line}");
        }
    }
}
