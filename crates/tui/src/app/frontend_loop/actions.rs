//! Carrying out what the screen asked for: send, steer, stop, print, suspend, quit.

use crossterm::event::EventStream;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use super::tty_io::{keys_off, keys_on, show};
use super::beside::{typed, Beside};
use super::turn::{start, Done, Stops};
use crate::app::screen_state::{Action, App};
use crate::command::while_working::{while_working, WhileWorking};
use crate::render::Style;
use crate::repl::session::Repl;
use crate::tty::frontend_screen::Screen;

/// What carrying out actions asks of the loop.
#[derive(Default)]
pub(super) struct Next {
    pub(super) start: Option<JoinHandle<Done>>,
    pub(super) exit: Option<i32>,
}

/// Carry out `actions`. A line submitted once the turn is over on screen but before its task
/// has handed the session back (a few milliseconds) waits in the queue and runs as soon as it
/// has, instead of being refused as if a turn were working.
#[allow(clippy::too_many_arguments)]
pub(super) fn carry_out(
    actions: Vec<Action>,
    app: &mut App,
    screen: &mut Screen<std::io::Stdout>,
    events: &mut Option<EventStream>,
    stop_tx: &mpsc::UnboundedSender<()>,
    idle: &mut Option<(Repl, Stops)>,
    beside: &mut Beside,
    style: Style,
    console: &crate::console::terminal_ui::Console,
    state_dir: Option<&std::path::Path>,
) -> Next {
    let mut next = Next::default();
    let mut todo: std::collections::VecDeque<Action> = actions.into();
    while let Some(action) = todo.pop_front() {
        match action {
            Action::Steer(text) => {
                console.steer(&text);
            }
            Action::Unsteer(text) => {
                console.withdraw_steer(&text);
            }
            Action::TakeBack(text) => {
                if !console.withdraw_steer(&text) {
                    app.already_sent(text);
                }
            }
            Action::Submit(line) => {
                if idle.is_some() && beside.is_open() {
                    app.after_stop.push_back(line);
                } else if let Some(started) = start(idle, beside, &line, style, screen, app) {
                    next.start = Some(started);
                } else if app.ending {
                    app.typed_while_ending(line);
                } else if app.working.is_none() && while_working(&typed(&line)) == WhileWorking::Queue {
                    app.queue.push_back(line);
                } else {
                    todo.extend(app.while_working(line));
                }
            }
            Action::Explain(line) => {
                for shown in crate::repl::session::sessionless(&typed(&line), style, console.width()).unwrap_or_default() {
                    todo.extend(app.on_front(shown.message()));
                }
            }
            Action::RunNow(line) => {
                if beside.is_open() {
                    beside.run(typed(&line));
                } else {
                    app.after_stop.push_back(line);
                }
            }
            Action::Stop => {
                let _ = stop_tx.send(());
            }
            Action::StopChecks => beside.stop_checks(),
            Action::StopWorkers => {
                let (text, stopped) = super::call_back::stop(app, state_dir);
                if stopped {
                    super::say(screen, app, &text, style);
                } else {
                    super::report_problem(screen, app, &text, style);
                }
            }
            Action::Desk(answer) => {
                let (text, command) = super::desk::leave(&answer, state_dir, app.conversation.as_deref());
                super::say(screen, app, &text, style);
                if let Some(command) = command {
                    todo.push_back(Action::Submit(command));
                }
            }
            Action::Quit => {
                next.exit = Some(0);
                return next;
            }
            Action::Print(text) => show(screen, app, &text, style),
            Action::Mode(_) => app.mode_picked = Some(std::time::Instant::now()),
            Action::SetTitle(name) => app.session_name = Some(name),
            Action::ClearScreen => {
                if app.fullscreen {
                    app.transcript.clear();
                } else {
                    screen.raw(crate::console::terminal_ui::CLEAR_SCREEN);
                }
                screen.forget();
            }
            Action::Bell => screen.raw("\x07"),
            Action::Copy(text) => {
                let chars = text.chars().count();
                let copied = crate::app::host::clipboard::copy_to_clipboard(&text, true).map(|_| chars);
                let failed = copied.is_err();
                let notice = crate::views::screen_selection::copy_notice(copied);
                if failed {
                    let text = notice.trim_start_matches(['✗', ' ']).to_string();
                    super::report_problem(screen, app, &text, style);
                }
                app.notice = Some((notice, std::time::Instant::now()));
            }
            Action::Open(url) => {
                let opener = if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
                let spawned = std::process::Command::new(opener)
                    .arg(&url)
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .spawn();
                if let Ok(mut child) = spawned {
                    std::thread::spawn(move || child.wait());
                } else {
                    super::report_problem(screen, app, &format!("could not open {url}: {opener} is missing"), style);
                }
            }
            Action::Plan(change) => {
                let done = match idle.as_mut().filter(|_| !beside.is_open()) {
                    Some((repl, _)) => {
                        let done = repl.engine.change_plan(&change);
                        app.conversation = repl.engine.conversation_key();
                        done
                    }
                    None => app.plan_panel.change(app.conversation.as_deref(), &change),
                };
                match done {
                    Ok(plan) => app.plan_panel.changed(app.conversation.as_deref(), plan),
                    Err(why) => {
                        app.plan_panel.refused();
                        app.notice = Some((why, std::time::Instant::now()));
                    }
                }
            }
            Action::BuildPlan(mode) => {
                app.mode = mode;
                app.after_stop.push_back(kael_turn::domain::plan_notes::BUILD.to_string());
            }
            Action::Pilot { worker, message } => {
                let sent = state_dir.ok_or_else(|| std::io::Error::other("no state directory")).and_then(|state| {
                    kael_orchestration::infrastructure::worker_pilot_file::send(state, &worker, &message)
                });
                match sent {
                    Ok(()) => {}
                    Err(e) if e.kind() == std::io::ErrorKind::NotConnected => {
                        let short = crate::render::text::short_worker_id(&worker);
                        app.notice = Some((format!("{short} is not taking messages now, so that did not reach it; esc goes back to the chat"), std::time::Instant::now()));
                    }
                    Err(why) => super::report_problem(screen, app, &format!("could not reach worker {worker}: {why}"), style),
                }
            }
            Action::Suspend(ack) => {
                screen.erase();
                *events = None;
                keys_off();
                let _ = ack.send(());
            }
            Action::Resume => {
                if let Err(e) = keys_on() {
                    eprintln!("kael: cannot take the terminal back: {e}");
                    next.exit = Some(1);
                    return next;
                }
                screen.forget();
                *events = Some(EventStream::new());
                todo.extend(std::mem::take(&mut app.held_back).into_iter().map(Action::Print));
            }
        }
    }
    next
}
