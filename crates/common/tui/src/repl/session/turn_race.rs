//! Racing a turn against Ctrl-C: the first press stops the turn (the engine kills the model
//! CLI and everything it started, and reports `Cancelled`), a second one while it is
//! stopping gives up on waiting.

use kael_shared::domain::kbd::word;
use kael_orchestration::infrastructure::worker_tasks_file;
use std::future::Future;
use std::pin::Pin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crate::console::terminal_ui::Console;
use crate::input::typeahead::TypeAhead;
use kael_turn::application::cancel::Cancel;
use kael_turn::application::engine::Engine;
use kael_turn::application::ports::Ui;
use kael_turn::application::remote_answers::RemoteAnswers;
use kael_turn::infrastructure::ask_files::AskFiles;
use kael_turn::application::turn_report::TurnReport;
use kael_session::domain::turn_status::TurnStatus;

/// A source of Ctrl-C presses.
pub trait Interrupt: Send {
    /// Resolves at the next press.
    fn wait(&mut self) -> Pin<Box<dyn Future<Output = ()> + Send + '_>>;
    /// Forget presses that arrived while no turn was running, so a stale one does not stop
    /// the next turn the moment it starts.
    fn drain(&mut self);
}

/// SIGINT as a stream, installed once for the whole run. Installing it early means a
/// Ctrl-C between two turns is queued instead of killing the process (the default action).
#[cfg(unix)]
pub struct SigInt(tokio::signal::unix::Signal);

#[cfg(unix)]
impl SigInt {
    pub fn install() -> std::io::Result<Self> {
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::interrupt()).map(Self)
    }
}

#[cfg(unix)]
impl Interrupt for SigInt {
    fn wait(&mut self) -> Pin<Box<dyn Future<Output = ()> + Send + '_>> {
        Box::pin(async move {
            if self.0.recv().await.is_none() {
                std::future::pending::<()>().await;
            }
        })
    }

    fn drain(&mut self) {
        use futures_util::FutureExt;
        while self.0.recv().now_or_never().flatten().is_some() {}
    }
}

#[cfg(not(unix))]
pub struct SigInt;

#[cfg(not(unix))]
impl SigInt {
    pub fn install() -> std::io::Result<Self> {
        Ok(Self)
    }
}

#[cfg(not(unix))]
impl Interrupt for SigInt {
    fn wait(&mut self) -> Pin<Box<dyn Future<Output = ()> + Send + '_>> {
        Box::pin(async {
            let _ = tokio::signal::ctrl_c().await;
        })
    }

    fn drain(&mut self) {}
}


/// A Ctrl-C stop drops the messages queued meanwhile (Esc keeps them), and says so.
fn drop_queue(console: &Console) {
    let dropped = console.clear_queue();
    if dropped > 0 {
        let noun = if dropped == 1 { "message" } else { "messages" };
        console.err(&format!("  {}", console.err_style().dim(&format!("dropped {dropped} queued {noun} ({ctrl_c}); {esc} stops and keeps them", ctrl_c = word::CTRL_C, esc = word::ESC))));
    }
}

/// Run `job` (a `!command`) on a thread of its own with the working row up, labelled `label`,
/// as a turn runs: Esc or Ctrl-C sets the flag the job watches, and the job ends early and
/// still reports. Keys typed meanwhile queue messages, as during a turn.
pub async fn run_job<T: Send + 'static>(console: &Console, label: &str, interrupt: &mut dyn Interrupt, job: impl FnOnce(&Arc<AtomicBool>) -> T + Send + 'static) -> T {
    interrupt.drain();
    let stop = Arc::new(AtomicBool::new(false));
    console.begin_turn();
    console.set_label(label);
    let _ticker = console.ticker();
    let ahead = console.type_ahead().then(|| TypeAhead::start(console.clone()));
    let flag = stop.clone();
    let mut job = tokio::task::spawn_blocking(move || job(&flag));
    let done = tokio::select! {
        done = &mut job => done,
        key = stop_pressed(interrupt, console, ahead.as_ref()) => {
            stop.store(true, Ordering::SeqCst);
            console.set_activity("stopping...");
            if key == StopKey::CtrlC {
                drop_queue(console);
            }
            job.await
        }
    };
    if let Some(a) = ahead {
        a.finish();
    }
    console.end_turn();
    match done {
        Ok(result) => result,
        Err(e) => std::panic::resume_unwind(e.into_panic()),
    }
}

/// How a turn ended, as far as the loop cares.
#[derive(Debug)]
pub enum TurnEnd {
    Done(Box<TurnReport>, Duration),
    /// A second Ctrl-C while the turn was stopping: the engine's future was dropped (which
    /// kills the model CLI and its children) and the program should exit.
    Aborted,
}

/// The next Ctrl-C that is meant for the turn. One pressed while an approval's pager is open
/// went to the pager too (it ends a search there) and does not stop the turn.
pub(super) async fn press_outside_pager(interrupt: &mut dyn Interrupt, console: &Console) {
    loop {
        interrupt.wait().await;
        if !console.is_paging() {
            return;
        }
    }
}

/// Which key asked a turn to stop.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StopKey {
    CtrlC,
    Esc,
}

/// The next press that stops the turn: Ctrl-C (outside a pager), or Esc when keys are read
/// during the turn.
async fn stop_pressed(interrupt: &mut dyn Interrupt, console: &Console, ahead: Option<&TypeAhead>) -> StopKey {
    let esc = async {
        match ahead {
            Some(a) => a.escaped().await,
            None => std::future::pending::<()>().await,
        }
    };
    tokio::select! {
        _ = press_outside_pager(interrupt, console) => StopKey::CtrlC,
        _ = esc => StopKey::Esc,
    }
}

/// The turn's UI: the console, with every question it asks also posted in the state folder
/// so Flashboard's Agents monitor can answer it (the first answer wins). A console that
/// cannot ask, or a run with no state folder, posts nothing.
fn turn_ui(engine: &Engine, console: &Console) -> Box<dyn Ui> {
    match engine.state_dir() {
        Some(dir) if console.can_ask() => {
            let board = Arc::new(AskFiles::new(dir));
            Box::new(RemoteAnswers::new(console.clone(), board, Arc::new(kael_shared::infrastructure::jsonl_log::now_ms), engine.mode(), std::process::id()))
        }
        _ => Box::new(console.clone()),
    }
}

/// Says, while it lives, that a turn of the conversation runs in this program, so no other one
/// open on it collects the workers this turn may still be waiting for or handing work to.
struct TurnHere(Option<(std::path::PathBuf, String)>);

impl TurnHere {
    /// `conversation` is `None` for the first turn of one, which nobody else can have open.
    fn mark(conversation: Option<String>) -> Self {
        let here = kael_shared::infrastructure::jsonl_log::state_dir().zip(conversation);
        if let Some((state, conversation)) = &here {
            worker_tasks_file::turn_began(state, conversation);
        }
        Self(here)
    }
}

impl Drop for TurnHere {
    fn drop(&mut self) {
        if let Some((state, conversation)) = &self.0 {
            worker_tasks_file::turn_ended(state, conversation);
        }
    }
}

/// Run one turn that Ctrl-C (or Esc) can stop. The status line shows while it runs and is
/// gone when this returns. With type-ahead on, keys typed meanwhile queue messages on the
/// console; a Ctrl-C stop drops that queue (Esc keeps it: it is how a message is sent now).
pub async fn run_turn(engine: &mut Engine, console: &Console, prompt: &str, interrupt: &mut dyn Interrupt) -> TurnEnd {
    let _here = TurnHere::mark(engine.conversation_key());
    interrupt.drain();
    let cancel = Cancel::new();
    let started = Instant::now();
    console.begin_turn();
    let _ticker = console.ticker();
    let ahead = console.type_ahead().then(|| TypeAhead::start(console.clone()));
    let mut ui = turn_ui(engine, console);
    let mut stopped_by: Option<StopKey> = None;
    let report = {
        let turn = engine.run_cancellable(prompt, ui.as_mut(), &cancel);
        tokio::pin!(turn);
        tokio::select! {
            report = &mut turn => Some(report),
            key = stop_pressed(interrupt, console, ahead.as_ref()) => {
                stopped_by = Some(key);
                cancel.cancel();
                console.set_activity("stopping...");
                tokio::select! {
                    report = &mut turn => Some(report),
                    _ = press_outside_pager(interrupt, console) => None,
                }
            }
        }
    };
    console.pager_closed().await;
    if let Some(a) = ahead {
        a.finish();
    }
    let cancelled = report.as_ref().is_some_and(|r| r.status == TurnStatus::Cancelled);
    if stopped_by == Some(StopKey::CtrlC) || (cancelled && stopped_by != Some(StopKey::Esc)) {
        drop_queue(console);
    }
    console.end_turn();
    match report {
        Some(r) => TurnEnd::Done(Box::new(r), started.elapsed()),
        None => TurnEnd::Aborted,
    }
}
