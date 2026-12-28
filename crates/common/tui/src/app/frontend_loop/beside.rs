//! Running commands while the session runs a turn: on a copy of it ([`Repl::beside`]), one after
//! the other, so each sees what the one before it set. What they set goes to the turn at once,
//! and to the session when it is back. A command that only shows something gets a copy of its
//! own: a slow one holds nothing up.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use kael_turn::application::engine::Settings;
use tokio::sync::{mpsc, watch};
use tokio::task::{JoinHandle, JoinSet};

use super::names::{self, Names};
use super::status::refresh;
use super::turn::{CardConfirm, Stops};
use crate::app::screen_state::App;
use crate::command::while_working::leaves_a_mark;
use crate::command::{parse, Command};
use crate::repl::project_command::ProjectCmd;
use crate::repl::session::{Before, Io, Repl};

/// How long after the last Shift-Tab the mode it stopped at reaches the turn: the keys pass over
/// modes the person does not mean.
const MODE_SETTLES: Duration = Duration::from_millis(800);

/// How long a stopped `/project check` may take to end when Kael quits.
const CHECKS_END: Duration = Duration::from_secs(3);

/// The copy that stands in for the session while that works.
struct Copy {
    before: Before,
    /// The session may be in another conversation when it is back.
    leaving: bool,
    news: watch::Sender<Settings>,
    /// Not here while a command has it.
    repl: Option<Repl>,
    running: Option<JoinHandle<Repl>>,
    waiting: VecDeque<Command>,
}

/// The commands that run beside the session's work.
#[derive(Default)]
pub(super) struct Beside {
    copy: Option<Copy>,
    shown: JoinSet<(u64, Repl)>,
    /// What only shows something and has ended, until the session or its copy can take it in.
    ended: Vec<Repl>,
    /// The copies that ask a model for the session's name.
    pub(super) names: Names,
    /// Where to stop each `/project check` that runs.
    checks: Vec<mpsc::UnboundedSender<()>>,
    /// How often the person went on in another conversation: what runs since before then has
    /// nothing to add to the one that is open.
    conversations: u64,
}

/// What ended.
pub(super) enum Ended {
    Setting(Result<Repl, tokio::task::JoinError>),
    Shown(Option<(u64, Repl)>),
    Naming(names::Ended),
}

impl Beside {
    /// The session starts to work: `repl` hears of what is set meanwhile. `leaving`: it may go on
    /// in another conversation, which what comes for this one is not for.
    pub(super) fn open(&mut self, repl: &mut Repl, leaving: bool) {
        repl.engine.refresh_guards();
        if let Some(mode) = repl.engine.mode_left_elsewhere() {
            repl.take_over_mode(mode);
        }
        let before = repl.before();
        let (news, heard) = watch::channel(before.settings.clone());
        repl.engine.follow_settings(Some(heard));
        self.copy = Some(Copy { before, leaving, news, repl: Some(repl.beside()), running: None, waiting: VecDeque::new() });
    }

    /// Run `cmd` as soon as the commands before it are done.
    pub(super) fn run(&mut self, cmd: Command) {
        if let Some(copy) = &mut self.copy {
            copy.waiting.push_back(cmd);
        }
        self.start_next();
    }

    fn start_next(&mut self) {
        let Some(copy) = &mut self.copy else { return };
        while let Some(repl) = copy.repl.take() {
            let mut repl = repl;
            repl.engine.hear_session();
            let Some(cmd) = copy.waiting.pop_front() else {
                copy.repl = Some(repl);
                return;
            };
            if matches!(cmd, Command::Rename(Some(_))) {
                self.names.given(&repl);
            }
            if matches!(cmd, Command::Rename(None)) {
                self.names.rename(&repl);
                copy.repl = Some(repl);
            } else if leaves_a_mark(&cmd) {
                let (_, stops) = mpsc::unbounded_channel();
                copy.running = Some(tokio::task::spawn_blocking(move || carry(repl, cmd, stops)));
            } else {
                let (stop, stops) = mpsc::unbounded_channel();
                if matches!(cmd, Command::Project(ProjectCmd::Check { .. })) {
                    self.checks.push(stop);
                }
                let own = repl.beside();
                copy.repl = Some(repl);
                let of = self.conversations;
                self.shown.spawn_blocking(move || (of, carry(own, cmd, stops)));
            }
        }
    }

    /// The next command that ends, or never.
    pub(super) async fn ended(&mut self) -> Ended {
        let setting = async {
            match self.copy.as_mut().and_then(|c| c.running.as_mut()) {
                Some(running) => running.await,
                None => std::future::pending().await,
            }
        };
        let shown = async {
            match self.shown.join_next().await {
                Some(done) => done.ok(),
                None => std::future::pending().await,
            }
        };
        tokio::select! {
            done = setting => Ended::Setting(done),
            done = self.names.ended() => Ended::Naming(done),
            done = shown => Ended::Shown(done),
        }
    }

    /// Take in what ended: the turn hears of a setting, and the screen shows it.
    pub(super) fn take(&mut self, ended: Ended, app: &mut App, session: Option<&mut Repl>) {
        match ended {
            Ended::Setting(done) => {
                let Some(copy) = &mut self.copy else { return };
                copy.running = None;
                let Ok(repl) = done else {
                    self.copy = None;
                    return;
                };
                let set = repl.engine.settings();
                if set.mode != copy.news.borrow().mode {
                    app.mode = set.mode;
                }
                refresh(app, &repl);
                if repl.engine.guards.privacy.local_only() {
                    self.names.keep_private(&repl);
                }
                copy.news.send_replace(set);
                copy.repl = Some(repl);
            }
            Ended::Shown(done) => {
                self.checks.retain(|stop| !stop.is_closed());
                self.ended.extend(done.map(|(of, mut repl)| {
                    if of != self.conversations {
                        repl.forget_notes();
                    }
                    repl
                }));
            }
            Ended::Naming(done) => self.names.take(done),
        }
        if let Some(repl) = self.copy.as_mut().filter(|c| !c.leaving).and_then(|c| c.repl.as_mut()) {
            self.names.give(app, repl);
        }
        let copy = self.copy.as_mut().and_then(|c| c.repl.as_mut());
        if let Some(to) = session.or(copy) {
            for done in self.ended.drain(..) {
                to.take_shown(done);
            }
        }
        self.start_next();
    }

    /// The mode the keys stopped at reaches the turn.
    pub(super) fn settle_mode(&mut self, app: &mut App, now: Instant) {
        let settled = app.mode_picked.is_some_and(|at| now.saturating_duration_since(at) >= MODE_SETTLES);
        let Some((copy, repl)) = self.copy.as_mut().filter(|_| settled).and_then(|c| c.repl.take().map(|r| (c, r))) else { return };
        let mut repl = repl;
        app.mode_picked = None;
        if repl.engine.mode() != app.mode {
            app.mode = repl.adopt_mode(app.mode);
            copy.news.send_replace(repl.engine.settings());
        }
        copy.repl = Some(repl);
    }

    /// A mode picked for this conversation in another program meanwhile reaches the turn, when it
    /// asks as much as this one.
    pub(super) fn follow_mode(&mut self, app: &mut App) {
        let Some(copy) = self.copy.as_mut() else { return };
        let Some(repl) = copy.repl.as_mut().filter(|_| app.mode_picked.is_none()) else { return };
        repl.engine.hear_session();
        let Some(mode) = repl.engine.mode_left_elsewhere() else { return };
        repl.take_over_mode(mode);
        let set = repl.engine.settings();
        if set.mode != copy.news.borrow().mode {
            app.mode = set.mode;
            copy.news.send_replace(set);
        }
    }

    /// The session is back: it takes in what was set, once no command is still setting something.
    /// `true` when it did, or there was no copy.
    pub(super) fn close(&mut self, repl: &mut Repl) -> bool {
        let Some(copy) = self.copy.take_if(|c| c.repl.is_some()) else { return self.copy.is_none() };
        if let Some(from) = copy.repl {
            repl.take_in(&copy.before, from);
        }
        true
    }

    /// Whether the session works on something that may open another conversation.
    pub(super) fn is_leaving(&self) -> bool {
        self.copy.as_ref().is_some_and(|c| c.leaving)
    }

    /// Whether the session is back but a command still sets something.
    pub(super) fn is_open(&self) -> bool {
        self.copy.is_some()
    }

    /// The session is back: it takes the names that copies asked for, if they have come.
    pub(super) fn take_names(&mut self, app: &mut App, repl: &mut Repl) {
        self.names.settle(app, repl);
        if repl.engine.guards.privacy.local_only() {
            self.names.keep_private(repl);
        }
    }

    /// The person goes on in another conversation: a `/project check` of this one is stopped.
    pub(super) fn leave_conversation(&mut self) {
        self.conversations += 1;
        self.ended.iter_mut().for_each(Repl::forget_notes);
        self.stop_checks();
    }

    /// Whether a `/project check` runs.
    pub(super) fn checks(&self) -> bool {
        !self.checks.is_empty()
    }

    /// Stop every `/project check` that runs.
    pub(super) fn stop_checks(&mut self) {
        for stop in &self.checks {
            let _ = stop.send(());
        }
    }

    /// Kael quits: leave no `/project check` and no model running behind it. `true` when the
    /// person still waited for a name.
    pub(super) async fn end(&mut self) -> bool {
        let unnamed = self.names.end().await;
        self.stop_checks();
        let ended = async {
            while self.checks() && self.shown.join_next().await.is_some() {
                self.checks.retain(|stop| !stop.is_closed());
            }
        };
        let _ = tokio::time::timeout(CHECKS_END, ended).await;
        unnamed
    }
}

/// Run `cmd` on `repl`, on a thread of its own: it may wait for the person or for a program.
fn carry(mut repl: Repl, cmd: Command, stops: mpsc::UnboundedReceiver<()>) -> Repl {
    let mut stops = Stops(stops);
    let mut confirm = CardConfirm(repl.console.front());
    let mut io = Io { interrupt: &mut stops, confirm: Some(&mut confirm) };
    let later = counts_later(&cmd) || (matches!(cmd, Command::ModelAsks { clear: true }) && *repl.engine.pin() == kael_routing::domain::decide::Pin::Auto);
    let grilling = matches!(cmd, Command::Grilling(Some(_)));
    let read_only = matches!(cmd, Command::SetMode(_)) && repl.engine.stays_read_only();
    tokio::runtime::Handle::current().block_on(repl.handle(cmd, &mut io));
    let note = if read_only && repl.engine.mode() != kael_approval::domain::mode::Mode::Plan {
        Some("what runs now only reads, and stays so; this counts after it")
    } else if grilling {
        Some("this counts from your next message")
    } else {
        later.then_some("the running answer goes on as it started; this counts after it")
    };
    if let Some(note) = note {
        repl.console.out(&format!("  {}", repl.out_style().dim(note)));
    }
    repl
}

/// Whether the running answer cannot take `cmd` up, or has no need to.
fn counts_later(cmd: &Command) -> bool {
    use crate::repl::guard_commands::GuardCmd;
    use kael_approval::application::extensions::ExtCmd;
    use kael_routing::domain::decide::Pin;
    matches!(
        cmd,
        Command::SetPin(Pin::Auto)
            | Command::SetRouting(_)
            | Command::SetOrchestrate(_)
            | Command::Persistent(Some(_))
            | Command::UncensoredModel(Some(_))
            | Command::SwitchProvider { on: false, .. }
            | Command::Guard(GuardCmd::LocalOnly(true))
            | Command::Ext(ExtCmd::TrustHooks)
    )
}

/// The command `line` types.
pub(super) fn typed(line: &str) -> Command {
    parse(line)
}
