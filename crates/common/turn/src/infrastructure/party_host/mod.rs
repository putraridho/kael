//! The daemon side of `kael party`: tasks keyed by conversation, their turns run here, every
//! event sent to every terminal. Closing a terminal stops nothing (R1). One queue and one
//! worker per task run messages one at a time, in arrival order (R6).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::Duration;

use kael_approval::domain::auto_skip::{skipped_line, Skipped};
use kael_approval::domain::mode::Mode;
use kael_orchestration::application::ports::{BoxFut, GrillDesk, Records as _};
use kael_orchestration::domain::grilling::{GrillMode, StuckAnswer};
use kael_orchestration::domain::open_tasks::{OpenTasks, COLLECT_BY_HAND, COLLECT_PROMPT, CUT_OFF, TRY_AGAIN};
use kael_orchestration::domain::leave::{mode_file, Leave};
use kael_orchestration::domain::worker_step::WorkerStep;
use kael_orchestration::infrastructure::grill_desk_file::DeskFiles;
use kael_orchestration::infrastructure::worker_file::{self, Store, Store as WorkerStore};
use kael_orchestration::infrastructure::worker_tasks_file::{self, Taken};
use kael_orchestration::interface::mcp::daemon::{PartyDoor, PartyHello, PartyRead, PartyWrite};
use kael_routing::domain::decide::Pin;
use kael_session::domain::turn_record::STOPPED_NOTE;
use kael_session::domain::turn_status::TurnStatus;
use kael_session::infrastructure::session_file::{project_hash, project_sessions_dir};
use kael_session::infrastructure::task_db::{self, TaskRow};
use kael_session::infrastructure::session_db;
use kael_shared::application::host::Host as _;
use kael_shared::domain::audit::Surface;
use kael_shared::infrastructure::project_folders;
use kael_shared::infrastructure::system_host::SystemHost;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt};
use tokio::sync::{broadcast, mpsc, watch as latest};

use crate::application::cancel::Cancel;
use crate::application::engine::{CallBackBlocked, Engine, Settings};
use crate::application::party_feed::{Clock, TaskFeed};
use crate::application::party_ui::{AnswerError, BeginTurn, PartyQuestions, PartySteering, PartyUi};
use crate::application::ports::Ui;
use crate::application::remote_answers::RemoteAnswers;
use crate::application::skips::Skips;
use crate::domain::party_event::{
    hands_out, is_channel, BoardQuestion, BoardSchedule, BoardTask, BoardWorker, Numbered, PartyCommand, PartyEvent, PartyLine, CHANNEL_PREFIX, HERE,
};
use crate::infrastructure::ask_files::AskFiles;
use crate::infrastructure::party_schedules;
use crate::infrastructure::party_wire::{command_refusal, parse_command, write_line};

mod control;
mod watch;
mod web;
mod web_auth;

/// Default TTL for auto-pruning resolved tasks (14 days in milliseconds).
pub const RESOLVED_TTL_MS: u64 = 14 * 24 * 60 * 60 * 1000;

fn resolved_ttl_ms_from(raw: Option<&str>) -> Option<u64> {
    match raw.map(str::trim) {
        Some("0") => None,
        Some(val) => match val.parse::<u64>() {
            Ok(0) => None,
            Ok(days) => Some(days.saturating_mul(24 * 60 * 60 * 1000)),
            Err(_) => Some(RESOLVED_TTL_MS),
        },
        None => Some(RESOLVED_TTL_MS),
    }
}

fn resolved_ttl_ms() -> Option<u64> {
    resolved_ttl_ms_from(std::env::var("KAEL_PARTY_RESOLVED_DAYS").ok().as_deref())
}

/// Stable key of the pinned Chief-of-Staff coordinator chat (`e` / `/everything`).
pub use crate::domain::party_event::EVERYTHING_KEY;

pub type AskedNameResult = Result<(Box<dyn std::any::Any + Send>, String), String>;

/// The engine, or a fake in tests.
pub trait TurnRunner: Send {
    fn run<'a>(&'a mut self, prompt: &'a str, ui: &'a mut dyn Ui, cancel: &'a Cancel) -> BoxFut<'a, (TurnStatus, String)>;

    fn conversation_key(&self) -> Option<String> {
        None
    }

    fn start_conversation(&mut self) -> String {
        String::new()
    }

    fn resume(&mut self, _state: &Path, _key: &str) {}

    fn adopt_conversation_key(&mut self, _state: Option<&Path>, _key: &str) {}

    fn saved_turns(&self) -> Vec<(String, String)> {
        Vec::new()
    }

    /// Puts `messages`, whose turns Kael was stopped in, in the conversation saved under `key`: shown
    /// again, and told to the next model. `false` leaves it as it was.
    fn stopped_in(&mut self, _state: &Path, _key: &str, _messages: &[String]) -> bool {
        false
    }

    fn prepare_call_back(&mut self, _planner: &str, _asked: &[String], _grill: GrillMode) {}

    fn finish_call_back(&mut self) {}

    /// The next turn hears of a mode picked while it runs; `None` hears of none.
    fn follow_mode(&mut self, _news: Option<latest::Receiver<Mode>>) {}

    fn call_back_blocked(&self, _planner: &str, _asked: &[String]) -> Option<CallBackBlocked> {
        None
    }

    /// Run the next turns in `mode`.
    fn set_mode(&mut self, _mode: Mode) {}

    /// Lets the next turn hear of another mode while it runs.
    fn mode_switch(&mut self) -> Option<ModeSwitch> {
        None
    }

    /// What auto mode skipped in the conversation, shared with the runner.
    fn skips(&self) -> Skips {
        Skips::default()
    }

    fn name_from_first_message(&mut self, _message: &str) -> Option<String> {
        None
    }

    fn wants_session_name(&self) -> bool {
        false
    }

    fn start_naming(&self) -> Option<BoxFut<'static, Box<dyn std::any::Any + Send>>> {
        None
    }

    fn take_naming(&mut self, _done: Box<dyn std::any::Any + Send>) -> Option<String> {
        None
    }

    fn set_explicit_name(&mut self, _name: &str) {}

    fn start_asked_naming(&self) -> Option<BoxFut<'static, AskedNameResult>> {
        None
    }

    fn take_asked_naming(&mut self, _copy: Box<dyn std::any::Any + Send>, name: &str) -> Option<String> {
        Some(name.to_string())
    }
}

/// Puts a running turn into another mode.
pub type ModeSwitch = Box<dyn Fn(Mode) + Send + Sync>;

impl TurnRunner for Engine {
    fn run<'a>(&'a mut self, prompt: &'a str, ui: &'a mut dyn Ui, cancel: &'a Cancel) -> BoxFut<'a, (TurnStatus, String)> {
        Box::pin(async move {
            let found = crate::application::attach::extract(prompt, self.dir());
            for image in &found.images {
                let name = image.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                ui.event(&kael_backend::Event::Hint(format!("⎘ image: {name}")));
            }
            self.attach_images(found.images);
            let report = self.run_cancellable(&found.text, ui, cancel).await;
            let text = if report.status == TurnStatus::Answered { report.text } else { report.message };
            (report.status, text)
        })
    }

    fn conversation_key(&self) -> Option<String> {
        Engine::conversation_key(self)
    }

    fn start_conversation(&mut self) -> String {
        Engine::start_conversation(self)
    }

    fn resume(&mut self, state: &Path, key: &str) {
        let path = kael_session::infrastructure::session_file::project_sessions_dir(state, self.dir()).join(format!("{key}.json"));
        if self.resume_from(&path).is_err() {
            Engine::adopt_conversation_key(self, key, Some(path));
        }
    }

    fn adopt_conversation_key(&mut self, state: Option<&Path>, key: &str) {
        let path = state.map(|s| kael_session::infrastructure::session_file::project_sessions_dir(s, self.dir()).join(format!("{key}.json")));
        Engine::adopt_conversation_key(self, key, path);
    }

    fn saved_turns(&self) -> Vec<(String, String)> {
        crate::infrastructure::desktop_history::saved_turns(self)
            .into_iter()
            .filter(|t| !t.note)
            .map(|t| (t.prompt, t.reply))
            .collect()
    }

    fn stopped_in(&mut self, state: &Path, key: &str, messages: &[String]) -> bool {
        let path = kael_session::infrastructure::session_file::project_sessions_dir(state, self.dir()).join(format!("{key}.json"));
        Engine::stopped_in(self, &path, messages)
    }

    fn prepare_call_back(&mut self, planner: &str, asked: &[String], grill: GrillMode) {
        Engine::call_planner_back(self, planner, asked, grill);
    }

    fn finish_call_back(&mut self) {
        Engine::planner_called(self);
    }

    fn follow_mode(&mut self, news: Option<latest::Receiver<Mode>>) {
        let Some(mut mode) = news else { return self.follow_settings(None) };
        let (settings, heard) = latest::channel(self.settings());
        self.follow_settings(Some(heard));
        tokio::spawn(async move {
            loop {
                let picked = *mode.borrow_and_update();
                settings.send_if_modified(|s| std::mem::replace(&mut s.mode, picked) != picked);
                tokio::select! {
                    changed = mode.changed() => if changed.is_err() { return },
                    _ = settings.closed() => return,
                }
            }
        });
    }

    fn call_back_blocked(&self, planner: &str, asked: &[String]) -> Option<CallBackBlocked> {
        Engine::call_back_blocked(self).or_else(|| Engine::no_planner_for(self, planner, asked))
    }

    fn set_mode(&mut self, mode: Mode) {
        self.follow_settings(None);
        if self.mode() != mode {
            Engine::set_mode(self, mode);
        }
    }

    fn mode_switch(&mut self) -> Option<ModeSwitch> {
        let settings = self.settings();
        let (news, heard) = tokio::sync::watch::channel(settings.clone());
        self.follow_settings(Some(heard));
        Some(Box::new(move |mode| {
            let mut settings: Settings = settings.clone();
            settings.mode = mode;
            let _ = news.send(settings);
        }))
    }

    fn skips(&self) -> Skips {
        Engine::skips(self).clone()
    }

    fn name_from_first_message(&mut self, message: &str) -> Option<String> {
        let found = crate::application::attach::extract(message, self.dir());
        Engine::name_from_first_message(self, &found.text).map(str::to_string)
    }

    fn wants_session_name(&self) -> bool {
        Engine::wants_session_name(self)
    }

    fn start_naming(&self) -> Option<BoxFut<'static, Box<dyn std::any::Any + Send>>> {
        if !self.wants_session_name() || self.guards.privacy.local_only() {
            return None;
        }
        let mut copy = self.beside();
        Some(Box::pin(async move {
            copy.name_session().await;
            Box::new(copy) as Box<dyn std::any::Any + Send>
        }))
    }

    fn take_naming(&mut self, done: Box<dyn std::any::Any + Send>) -> Option<String> {
        let copy = done.downcast::<Engine>().ok()?;
        self.take_name(&copy).map(str::to_string)
    }

    fn set_explicit_name(&mut self, name: &str) {
        self.sessions.set_name(Some(name));
        let _ = self.save_name();
    }

    fn start_asked_naming(&self) -> Option<BoxFut<'static, AskedNameResult>> {
        let mut copy = self.beside();
        Some(Box::pin(async move {
            match copy.ask_for_a_name(|| {}).await {
                Ok(name) => Ok((Box::new(copy) as Box<dyn std::any::Any + Send>, name)),
                Err(why) => {
                    use crate::application::engine::NoName;
                    let msg = match why {
                        NoName::NothingAnswered => "nothing is answered yet".into(),
                        NoName::JustCompacted => "nothing is asked since /compact".into(),
                        NoName::Uncensored => "cannot ask a naming model about an uncensored chat".into(),
                        NoName::Private(p) => p,
                        NoName::NoModel => "no naming model is usable right now".into(),
                        NoName::Failed(e) => e,
                    };
                    Err(msg)
                }
            }
        }))
    }

    fn take_asked_naming(&mut self, copy: Box<dyn std::any::Any + Send>, name: &str) -> Option<String> {
        let copy = copy.downcast::<Engine>().ok()?;
        self.take_naming_spend(&copy);
        let landed = self.take_asked_name(&copy, name);
        let _ = self.save_name();
        match landed {
            crate::application::engine::Landed::Here(_) => self.sessions.name().map(str::to_string),
            crate::application::engine::Landed::Left(_) => Some(name.to_string()),
        }
    }
}

pub type MakeRunner = Arc<dyn Fn(PathBuf, Mode) -> BoxFut<'static, Box<dyn TurnRunner>> + Send + Sync>;

pub fn engine_runner() -> MakeRunner {
    Arc::new(|dir, mode| {
        Box::pin(async move {
            let mut built = crate::infrastructure::desktop_engine::build_desktop_engine(dir, mode, true, Pin::Auto, true).await;
            let outlive = kael_orchestration::interface::mcp::compose::daemon_on(
                kael_shared::infrastructure::env_file::lookup("JEV_DELEGATE_DAEMON").as_deref(),
            );
            built.engine.set_calls_back(outlive);
            Box::new(built.engine.with_surface(Surface::Party)) as Box<dyn TurnRunner>
        })
    })
}

pub fn status_word(status: TurnStatus) -> &'static str {
    match status {
        TurnStatus::Answered => "answered",
        TurnStatus::NoRoute => "no_route",
        TurnStatus::Failed => "failed",
        TurnStatus::Cancelled => "cancelled",
    }
}

struct Queued {
    id: u64,
    /// Its row in `task_messages`, until its turn is over.
    kept: Option<i64>,
    text: String,
    cancel: Cancel,
    /// The call from the `/skipped` list that this message has the model make.
    pass: Option<usize>,
}

enum RenameOp {
    Explicit(String),
    Generate(u64),
}

#[derive(Clone)]
struct TaskMeta {
    title: String,
    status: String,
    group: String,
    last_ended: String,
    updated_ms: u64,
}

#[derive(Clone, Default)]
struct TaskLive {
    last_activity: Option<String>,
    open_questions: Vec<BoardQuestion>,
    todos: Vec<kael_backend::Todo>,
    workers: Vec<BoardWorker>,
    grill: Option<String>,
}

struct LiveFields {
    summary: Option<String>,
    question: Option<BoardQuestion>,
    todos: Vec<kael_backend::Todo>,
    workers: Vec<BoardWorker>,
    grill: Option<String>,
}

fn one_line_summary(text: &str) -> Option<String> {
    text.lines()
        .map(kael_shared::domain::text::one_line)
        .find(|l| !l.is_empty())
}

pub(super) struct PartyTask {
    key: String,
    dir: PathBuf,
    mode: Mutex<Mode>,
    mode_news: latest::Sender<Mode>,
    /// While a turn runs that can hear of another mode.
    switch: Mutex<Option<ModeSwitch>>,
    skips: Skips,
    /// When auto mode tries again to collect the workers' work.
    collect_again: Mutex<Option<tokio::time::Instant>>,
    /// The daemon run's epoch, sent in `joined`.
    epoch: String,
    /// Where messages are kept until their turns are over; `None` keeps none.
    state_dir: Option<PathBuf>,
    /// Another Kael left messages of this task behind.
    look_again: AtomicBool,
    /// Tasks that this chat started may have something to tell.
    reports_due: AtomicBool,
    /// Counts the times it began to wait for the person, so a late alert knows its own.
    waits: AtomicU64,
    feed: Arc<TaskFeed>,
    questions: Arc<PartyQuestions>,
    steering: Arc<PartySteering>,
    meta: Mutex<TaskMeta>,
    live: Mutex<TaskLive>,
    /// Serializes `persist_row` / `Status` / `Board` side-effects so concurrent updates never land out of order.
    status_lock: Mutex<()>,
    /// Held while the user event is pushed and queued, so feed order matches run order.
    queue: Mutex<mpsc::UnboundedSender<Queued>>,
    rename_tx: mpsc::UnboundedSender<RenameOp>,
    pending: Mutex<Vec<(u64, Cancel)>>,
    queued: AtomicU64,
    /// Turns queued or running; keeps the daemon up.
    working: AtomicUsize,
    /// Cached by `watch_workers` and refreshed after turns so `update_meta` and `PartyDoor::busy` stay race-free.
    workers_active: AtomicBool,
    /// Set when ready workers cannot auto-collect yet (e.g. plan mode or no planner).
    collect_blocked: AtomicBool,
    /// Wakes `work()` when finished workers may be ready to collect or report given-up.
    collect_wake: tokio::sync::Notify,
    /// Last `noted_ms` for which a given-up note was emitted (`u64::MAX` means none).
    given_up_noted: AtomicU64,
    /// Set when the task is evicted from RAM or deleted so `work()` exits cleanly.
    closed: AtomicBool,
    /// Set once the task receives an explicit name (`Everything`, a channel or `/rename <title>`),
    /// so background auto-naming never overwrites it.
    explicitly_named: AtomicBool,
    /// Incremented on every explicit rename so in-flight background naming results are discarded.
    rename_gen: AtomicU64,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl PartyTask {
    fn start(
        host: PartyHost,
        key: String,
        dir: PathBuf,
        mode: Mode,
        meta: TaskMeta,
        runner: Box<dyn TurnRunner>,
        saved: Vec<(String, String)>,
    ) -> Arc<Self> {
        let initial_turns = saved.len() as u64;
        let (tx, rx) = mpsc::unbounded_channel();
        let (rename_tx, rename_rx) = mpsc::unbounded_channel();
        let feed = Arc::new(TaskFeed::new(key.clone(), host.inner.clock.clone()));
        let questions = Arc::new(PartyQuestions::default());
        let steering = Arc::new(PartySteering::default());
        let named = hands_out(&key);
        let task = Arc::new(Self {
            key,
            dir,
            mode: Mutex::new(mode),
            mode_news: latest::Sender::new(mode),
            switch: Mutex::default(),
            skips: runner.skips(),
            collect_again: Mutex::default(),
            epoch: host.inner.epoch.clone(),
            state_dir: host.inner.state_dir.clone(),
            look_again: AtomicBool::new(false),
            reports_due: AtomicBool::new(false),
            waits: AtomicU64::new(0),
            feed: feed.clone(),
            questions: questions.clone(),
            steering,
            meta: Mutex::new(meta),
            live: Mutex::default(),
            status_lock: Mutex::default(),
            queue: Mutex::new(tx),
            rename_tx,
            pending: Mutex::default(),
            queued: AtomicU64::new(0),
            working: AtomicUsize::new(0),
            workers_active: AtomicBool::new(false),
            collect_blocked: AtomicBool::new(false),
            collect_wake: tokio::sync::Notify::new(),
            given_up_noted: AtomicU64::new(u64::MAX),
            closed: AtomicBool::new(false),
            explicitly_named: AtomicBool::new(named),
            rename_gen: AtomicU64::new(0),
        });
        feed.watch({
            let host = host.clone();
            let task = Arc::downgrade(&task);
            Arc::new(move |event| {
                if let Some(task) = task.upgrade() {
                    if task.record_live(event) {
                        host.broadcast_board();
                    }
                }
            })
        });
        questions.watch({
            let host = host.clone();
            let task = Arc::downgrade(&task);
            Arc::new(move |open| {
                if let Some(task) = task.upgrade() {
                    host.questions_changed(&task, open);
                }
            })
        });
        for (idx, (prompt, reply)) in saved.into_iter().enumerate() {
            task.feed.push(PartyEvent::User { text: prompt });
            if !reply.is_empty() {
                task.feed.push(PartyEvent::Text { answer: (idx + 1) as u64, text: reply });
            }
        }
        if let Some(state_dir) = host.inner.state_dir.clone() {
            tokio::spawn(watch_grill_desk(Arc::downgrade(&task), state_dir.clone()));
            tokio::spawn(watch_workers(host.clone(), Arc::downgrade(&task), state_dir));
        }
        tokio::spawn(work(host, task.clone(), runner, rx, rename_rx, initial_turns));
        task
    }

    fn mode(&self) -> Mode {
        *lock(&self.mode)
    }

    /// Go on in `mode`, a running turn too. `false` when it is in it already.
    fn change_mode(&self, mode: Mode) -> bool {
        if std::mem::replace(&mut *lock(&self.mode), mode) == mode {
            return false;
        }
        self.mode_news.send_replace(mode);
        if let Some(switch) = &*lock(&self.switch) {
            switch(mode);
        }
        let mode = mode.name();
        self.feed.push(PartyEvent::Note { text: format!("{mode} mode: a terminal joined with --mode {mode}.") });
        true
    }

    fn send(&self, text: String) -> Option<u64> {
        self.queue(text.clone(), text, None)
    }

    /// Queue `text` for the model, shown as `shown`.
    fn queue(&self, shown: String, text: String, pass: Option<usize>) -> Option<u64> {
        let queue = lock(&self.queue);
        if self.is_closed() {
            return None;
        }
        let (id, cancel) = (self.queued.fetch_add(1, Ordering::SeqCst), Cancel::new());
        self.begin(id, &cancel);
        let was_working = self.working.fetch_add(1, Ordering::SeqCst) > 0;
        let steer_text = (was_working && pass.is_none()).then(|| text.clone());
        let steer_cancel = cancel.clone();
        let kept = self.state_dir.as_deref().filter(|_| pass.is_none()).and_then(|state| task_db::keep_message(state, &self.key, &text).ok());
        if queue.send(Queued { id, kept, text, cancel, pass }).is_err() {
            self.message_done(kept);
            self.forget(id);
            self.working.fetch_sub(1, Ordering::SeqCst);
            return None;
        }
        let seq = self.feed.push(PartyEvent::User { text: shown });
        if let Some(msg) = steer_text {
            self.steering.enqueue(id, msg, steer_cancel);
        }
        Some(seq)
    }

    /// The turn of the message kept as `kept` is over.
    fn message_done(&self, kept: Option<i64>) {
        if let Some((state, id)) = self.state_dir.as_deref().zip(kept) {
            let _ = task_db::message_done(state, id);
        }
    }

    /// Stops the running turn and the queued ones.
    fn stop(&self) -> bool {
        let running = {
            let pending = lock(&self.pending);
            pending.iter().for_each(|(_, cancel)| cancel.cancel());
            !pending.is_empty()
        };
        if let Some(state_dir) = &self.state_dir {
            let _ = task_db::unwatch(state_dir, &self.key);
        }
        running
    }

    /// The task has a turn to run from here until [`PartyTask::forget`] takes the last one out, and no
    /// other Kael calls its planner back or takes its messages meanwhile.
    fn begin(&self, id: u64, cancel: &Cancel) {
        lock(&self.pending).push((id, cancel.clone()));
        if let Some(state_dir) = &self.state_dir {
            worker_tasks_file::turn_began(state_dir, &self.key);
        }
    }

    fn forget(&self, id: u64) {
        let mut pending = lock(&self.pending);
        pending.retain(|(at, _)| *at != id);
        if let Some(state_dir) = self.state_dir.as_deref().filter(|_| pending.is_empty()) {
            worker_tasks_file::turn_ended(state_dir, &self.key);
        }
    }

    fn close(&self) {
        let _queue = lock(&self.queue);
        self.closed.store(true, Ordering::SeqCst);
        self.collect_wake.notify_one();
    }

    fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }

    /// Every terminal on the task hears of it, and so does the running turn.
    fn set_mode(&self, mode: Mode) -> u64 {
        if std::mem::replace(&mut *lock(&self.mode), mode) == mode {
            return self.feed.last();
        }
        self.mode_news.send_replace(mode);
        if let Some(switch) = &*lock(&self.switch) {
            switch(mode);
        }
        self.collect_wake.notify_one();
        self.feed.push(PartyEvent::Mode { mode: mode.name().into() })
    }

    fn joined_line(&self, first: u64, last: u64) -> PartyLine {
        PartyLine::Joined {
            task: self.key.clone(),
            dir: self.dir.display().to_string(),
            mode: self.mode().name().into(),
            first,
            last,
            terminals: self.feed.terminals(),
            epoch: self.epoch.clone(),
        }
    }

    fn row(&self) -> TaskRow {
        let meta = lock(&self.meta);
        TaskRow {
            key: self.key.clone(),
            dir: self.dir.display().to_string(),
            title: meta.title.clone(),
            status: meta.status.clone(),
            group: meta.group.clone(),
            updated_ms: meta.updated_ms,
        }
    }

    fn record_live(&self, event: &PartyEvent) -> bool {
        let mut live = lock(&self.live);
        match event {
            PartyEvent::Question { id, ask, summary, choices } => {
                live.open_questions.retain(|q| q.id != *id);
                live.open_questions.push(BoardQuestion {
                    id: id.clone(),
                    ask: ask.clone(),
                    summary: summary.clone(),
                    choices: choices.clone(),
                });
                true
            }
            PartyEvent::Answered { id, .. } | PartyEvent::QuestionWithdrawn { id } => {
                let before = live.open_questions.len();
                live.open_questions.retain(|q| q.id != *id);
                live.open_questions.len() != before
            }
            PartyEvent::Tool { text, .. } | PartyEvent::Thinking { text } | PartyEvent::Text { text, .. } => {
                let next = one_line_summary(text);
                if next.is_some() && next != live.last_activity {
                    live.last_activity = next;
                    true
                } else {
                    false
                }
            }
            PartyEvent::TurnEnded { status, text, .. } => {
                if status != "answered" || !text.trim().is_empty() {
                    let next = one_line_summary(text);
                    if next.is_some() && next != live.last_activity {
                        live.last_activity = next;
                        return true;
                    }
                }
                false
            }
            PartyEvent::Todos { items } if live.todos != *items => {
                live.todos = items.clone();
                true
            }
            PartyEvent::SubAgent { agent_id, nickname, state, .. } => {
                let who = nickname.as_deref().unwrap_or(agent_id);
                let next = Some(format!("agent {who} {state}"));
                if next != live.last_activity {
                    live.last_activity = next;
                    true
                } else {
                    false
                }
            }
            _ => false,
        }
    }

    /// The last thing that its last turn said: an answered one ends with all of it, also said on the way.
    fn last_said(&self) -> String {
        let mut whole = String::new();
        for numbered in self.feed.snapshot().into_iter().rev() {
            match numbered.event {
                PartyEvent::TurnStarted { .. } => break,
                PartyEvent::TurnEnded { status, text, .. } if status == status_word(TurnStatus::Answered) => whole = text,
                PartyEvent::TurnEnded { text, .. } | PartyEvent::Text { text, .. } if !text.trim().is_empty() => return text,
                _ => {}
            }
        }
        whole
    }

    fn live_fields(&self) -> LiveFields {
        let live = lock(&self.live);
        let question = live.open_questions.first().cloned();
        let summary = question
            .as_ref()
            .and_then(|q| one_line_summary(&q.summary).or_else(|| one_line_summary(&q.ask)))
            .or_else(|| live.last_activity.clone());
        LiveFields {
            summary,
            question,
            todos: live.todos.clone(),
            workers: live.workers.clone(),
            grill: live.grill.clone(),
        }
    }

    fn refresh_workers_snapshot(&self, state_dir: &Path, open: Option<&OpenTasks>) -> bool {
        let workers_dir = state_dir.join("workers");
        let mut saved: Vec<_> = WorkerStore { dir: workers_dir }
            .load()
            .into_iter()
            .filter(|s| s.conversation.as_deref() == Some(self.key.as_str()))
            .collect();
        saved.sort_by_key(|s| (s.created_ms, s.worker_id.clone()));

        let workers: Vec<BoardWorker> = saved
            .into_iter()
            .map(|s| {
                let title = if s.part.title.trim().is_empty() { s.worker_id.clone() } else { s.part.title.clone() };
                let state = if s.running && s.grilling {
                    "grilling"
                } else if s.running {
                    "running"
                } else if !s.merged.is_empty() {
                    "merged"
                } else {
                    "done"
                };
                let activity = worker_file::worker_steps(state_dir, &s.worker_id).into_iter().rev().find_map(|step| match step {
                    WorkerStep::Tool(t) => one_line_summary(&t),
                    WorkerStep::Said(t) | WorkerStep::Note(t) | WorkerStep::Thought(t) => one_line_summary(&t),
                    WorkerStep::Result { ok: false, text } => one_line_summary(&text).map(|l| format!("✗ {l}")),
                    _ => None,
                });
                BoardWorker {
                    id: s.worker_id,
                    title,
                    provider: s.provider,
                    model: s.model,
                    state: state.into(),
                    activity,
                    started_ms: s.created_ms,
                }
            })
            .collect();

        let grilling_n = workers.iter().filter(|w| w.state == "grilling").count();
        let desk = DeskFiles::new(state_dir);
        let grill = if grilling_n > 0 {
            Some(format!("{grilling_n} grilling"))
        } else if !desk.waiting(&self.key).is_empty() {
            Some("grill stuck".into())
        } else if !desk.unanswered(&self.key).is_empty() {
            Some("grill asking".into())
        } else if open.is_some_and(|o| matches!(o.grill, GrillMode::On)) {
            Some("grill on".into())
        } else {
            None
        };

        let mut live = lock(&self.live);
        if live.workers == workers && live.grill == grill {
            return false;
        }
        live.workers = workers;
        live.grill = grill;
        true
    }
}

fn question_of(key: &str) -> &str {
    key.split_once('-').map_or(key, |(q, _)| q)
}

const SKIPPED_USAGE: &str = "usage: /skipped [<number> | clear]";

/// What `/skipped` lists, each call whole.
fn skipped_note(rows: &[(usize, Skipped)]) -> String {
    if rows.is_empty() {
        return "Nothing was skipped in this task since Kael's background process started.".into();
    }
    let mut lines = vec!["Skipped in auto mode:".to_string()];
    for (number, skipped) in rows {
        let worker = skipped.worker.as_deref().map_or(String::new(), |title| format!(" (worker {title})"));
        lines.push(format!("{number}. {}{worker}: {}", skipped.tool, skipped.shown().join("\n   ")));
        lines.push(format!("   it {}", kael_shared::domain::text::one_line(&skipped.what)));
    }
    if rows.iter().any(|(_, skipped)| skipped.can_run()) {
        lines.push("/skipped <number> runs one once.".into());
    }
    lines.join("\n")
}

/// `/skipped` as a terminal typed it, with what follows it; `None` for any other message.
fn skipped_command(text: &str) -> Option<&str> {
    let rest = text.trim().strip_prefix("/skipped")?;
    (rest.is_empty() || rest.starts_with(char::is_whitespace)).then(|| rest.trim())
}

impl PartyTask {
    /// Answers `/skipped <word>`: the number of the event that says so, or why not.
    fn skipped(&self, word: &str) -> Result<u64, String> {
        let say = |text: String| Ok(self.feed.push(PartyEvent::Note { text }));
        match word {
            "" => say(skipped_note(&self.skips.rows())),
            "clear" => say(format!("The list of skipped calls is empty ({} dropped).", self.skips.clear())),
            _ => {
                let number: usize = word.parse().map_err(|_| SKIPPED_USAGE.to_string())?;
                let skipped = self.skips.get(number).ok_or_else(|| format!("there is no {number} on the list of skipped calls"))?;
                if !skipped.can_run() {
                    return Err(format!("{number} cannot be run from here"));
                }
                if self.mode() == Mode::Plan {
                    return Err("plan mode changes nothing".into());
                }
                self.queue(format!("/skipped {number}"), skipped.go_ahead(), Some(number))
                    .ok_or_else(|| "task is no longer running".to_string())
            }
        }
    }
}

/// Puts what a task's workers wait for on its page. In auto mode nobody is asked, so an open question
/// is taken back and the workers go on without an answer.
async fn watch_grill_desk(task: Weak<PartyTask>, state_dir: PathBuf) {
    let desk = Arc::new(DeskFiles::new(&state_dir));
    let records = Store { dir: state_dir.join("workers") };
    let mut ask_keys: HashMap<String, String> = HashMap::new();
    let mut stuck_ids: HashMap<String, (String, u32, Arc<AtomicBool>)> = HashMap::new();
    loop {
        let Some(task) = task.upgrade() else { return };
        if task.is_closed() {
            return;
        }
        let resolved = lock(&task.meta).group == "resolved";
        let auto = records.leave(&task.key) == Leave::All;
        for news in desk.take_news(&task.key) {
            task.feed.push(PartyEvent::Note { text: news });
        }
        for skipped in desk.take_skipped(&task.key) {
            let worker = skipped.worker.as_deref().map_or(String::new(), |title| format!("{title}: "));
            task.feed.push(PartyEvent::Note { text: format!("{worker}{}", skipped_line(&skipped)) });
            task.skips.add(skipped);
        }
        let raw_asks: HashSet<String> = desk.unanswered(&task.key).into_iter().filter(|_| !auto).map(|(_, key)| key).collect();
        let current_groups: HashSet<String> = raw_asks.iter().map(|k| question_of(k).to_string()).collect();
        ask_keys.retain(|group, qid| {
            if current_groups.contains(group) {
                return true;
            }
            if task.questions.take(qid).is_some() {
                task.feed.push(PartyEvent::QuestionWithdrawn { id: qid.clone() });
            }
            false
        });
        if !resolved {
            let mut groups: Vec<String> = current_groups.into_iter().collect();
            groups.sort();
            for group in groups {
                if ask_keys.contains_key(&group) {
                    continue;
                }
                let (tx, rx) = tokio::sync::oneshot::channel();
                let choices = vec!["grill".into(), "skip".into()];
                let qid = task.questions.open_with(tx, choices.clone(), false);
                task.feed.push(PartyEvent::Question {
                    id: qid.clone(),
                    ask: "grill".into(),
                    summary: format!("Grill worker work before merging? ({group})"),
                    choices,
                });
                ask_keys.insert(group.clone(), qid);
                let desk = Arc::clone(&desk);
                let conv = task.key.clone();
                tokio::spawn(async move {
                    if let Ok(choice) = rx.await {
                        desk.decide(&conv, &group, choice == "grill");
                    }
                });
            }
        }
        let waiting = if auto { Vec::new() } else { desk.waiting(&task.key) };
        let current_stuck: HashMap<&str, u32> = waiting.iter().map(|s| (s.worker_id.as_str(), s.rounds)).collect();
        stuck_ids.retain(|worker_id, (qid, rounds, done)| {
            if !task.questions.is_open(qid) && done.load(Ordering::SeqCst) {
                return false;
            }
            if current_stuck.get(worker_id.as_str()).copied() == Some(*rounds) {
                return true;
            }
            if task.questions.take(qid).is_some() {
                task.feed.push(PartyEvent::QuestionWithdrawn { id: qid.clone() });
            }
            false
        });
        if !resolved {
            for stuck in waiting {
                if stuck_ids.contains_key(&stuck.worker_id) {
                    continue;
                }
                let (tx, rx) = tokio::sync::oneshot::channel();
                let choices = vec!["keep fixing".into(), "merge anyway".into(), "drop".into()];
                let qid = task.questions.open_with(tx, choices.clone(), false);
                let summary = format!("{} ({}) stuck after {} rounds: {}", stuck.part, stuck.worker_id, stuck.rounds, stuck.wrong.join("; "));
                task.feed.push(PartyEvent::Question {
                    id: qid.clone(),
                    ask: "grill".into(),
                    summary,
                    choices,
                });
                let worker_id = stuck.worker_id.clone();
                let done = Arc::new(AtomicBool::new(false));
                stuck_ids.insert(worker_id.clone(), (qid, stuck.rounds, Arc::clone(&done)));
                let desk = Arc::clone(&desk);
                let conv = task.key.clone();
                tokio::spawn(async move {
                    if let Ok(choice) = rx.await {
                        let answer = match choice.as_str() {
                            "keep fixing" => StuckAnswer::KeepFixing,
                            "merge anyway" => StuckAnswer::MergeAnyway,
                            "drop" => StuckAnswer::Drop,
                            _ => StuckAnswer::AskPlanner,
                        };
                        desk.answer(&conv, &worker_id, answer);
                    }
                    done.store(true, Ordering::SeqCst);
                });
            }
        }
        if !auto && (!ask_keys.is_empty() || !stuck_ids.is_empty() || task.working.load(Ordering::SeqCst) > 0) {
            let mut keys: Vec<&str> = raw_asks.iter().map(String::as_str).collect();
            keys.sort_unstable();
            desk.attend(&task.key, &keys);
        }
        drop(task);
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

fn blocked_kind(why: &CallBackBlocked) -> &'static str {
    match why {
        CallBackBlocked::PlanMode => "plan",
        CallBackBlocked::RoutingOff => "routing_off",
        CallBackBlocked::Uncensored => "uncensored",
        CallBackBlocked::NoTool => "no_tool",
        CallBackBlocked::NoPlanner { .. } => "no_planner",
    }
}

fn blocked_note(why: &CallBackBlocked) -> &'static str {
    match why {
        CallBackBlocked::PlanMode => "workers finished, but plan mode cannot merge; switch mode or send a message to collect.",
        CallBackBlocked::RoutingOff | CallBackBlocked::Uncensored | CallBackBlocked::NoTool => {
            "workers finished, but auto-collect is unavailable in this mode; send a message to collect."
        }
        CallBackBlocked::NoPlanner { .. } => "workers finished, but the planner provider is unavailable right now.",
    }
}

fn give_up_note(state_dir: &Path, key: &str, open: &OpenTasks) -> String {
    if open.cut_off {
        let unmerged = worker_tasks_file::unmerged(state_dir, key);
        worker_tasks_file::forget(state_dir, key);
        if unmerged == 0 {
            "Nothing of your workers' is left to merge, but Kael was stopped before it had checked it all. Look at the changes before you rely on them.".into()
        } else {
            format!("Finished worker work is kept ({unmerged} unmerged). Send \"{COLLECT_BY_HAND}\" to collect it.")
        }
    } else {
        format!("Finished worker work is kept. Send \"{COLLECT_BY_HAND}\" to collect it.")
    }
}

/// Whether another Kael runs a turn of task `key`, or any runs its workers.
fn at_work(state_dir: &Path, key: &str) -> bool {
    worker_tasks_file::turn_elsewhere(state_dir, key) || worker_tasks_file::open_tasks(state_dir, key).is_some_and(|open| open.running > 0 && worker_tasks_file::server_alive(&open))
}

fn refresh_workers_active(host: &PartyHost, task: &PartyTask) {
    let Some(state_dir) = &host.inner.state_dir else {
        task.workers_active.store(false, Ordering::SeqCst);
        return;
    };
    let resolved = lock(&task.meta).group == "resolved";
    let active = !resolved
        && !task.collect_blocked.load(Ordering::SeqCst)
        && worker_tasks_file::open_tasks(state_dir, &task.key).is_some_and(|open| {
            (open.running > 0 && worker_tasks_file::server_alive(&open))
                || (open.ready() && worker_tasks_file::call_back_eligible(state_dir, &task.key, &open))
        });
    task.workers_active.store(active, Ordering::SeqCst);
}

async fn watch_workers(host: PartyHost, task: Weak<PartyTask>, state_dir: PathBuf) {
    let mut was_active = false;
    let mut last_open_sig: Option<(usize, usize, u8)> = None;
    let mut tick_count: u8 = 0;
    loop {
        let Some(task) = task.upgrade() else { return };
        if task.is_closed() {
            return;
        }
        let resolved = lock(&task.meta).group == "resolved";
        let mut open = if resolved {
            None
        } else {
            worker_tasks_file::note_cut_off(&state_dir, &task.key);
            worker_tasks_file::open_tasks(&state_dir, &task.key)
        };
        if let Some(ref current) = open {
            if current.running > 0 && !worker_tasks_file::server_alive(current) {
                let stopped = current.running;
                let kept = worker_tasks_file::server_gone(&state_dir, &task.key, current);
                let lost = stopped.saturating_sub(kept);
                let text = if kept > 0 {
                    format!("Worker server stopped ({lost} lost; {kept} finished work kept).")
                } else {
                    format!("Worker server stopped ({stopped} running).")
                };
                task.feed.push(PartyEvent::Note { text });
                open = worker_tasks_file::open_tasks(&state_dir, &task.key);
            }
        }
        let due = lock(&task.collect_again).take_if(|at| *at <= tokio::time::Instant::now()).is_some();
        if due && open.is_some() {
            if (Store { dir: state_dir.join("workers") }).leave(&task.key) == Leave::All {
                worker_tasks_file::allow_again(&state_dir, &task.key);
            } else {
                task.feed.push(PartyEvent::Note { text: "Auto mode is off, so Kael goes on with your workers' work after your next message is answered.".into() });
            }
        }
        let open_sig = open.as_ref().map(|o| (o.running, o.ended, u8::from(matches!(o.grill, GrillMode::On))));
        tick_count = tick_count.wrapping_add(1);
        if open_sig != last_open_sig || tick_count.is_multiple_of(10) {
            last_open_sig = open_sig;
            if task.refresh_workers_snapshot(&state_dir, open.as_ref()) {
                host.broadcast_board();
            }
        }
        let mut active_now = false;
        if let Some(open) = open {
            if open.running > 0 {
                task.collect_blocked.store(false, Ordering::SeqCst);
                active_now = true;
            } else if open.ready() {
                if worker_tasks_file::given_up(&state_dir, &task.key, &open) {
                    task.collect_blocked.store(false, Ordering::SeqCst);
                    if task.given_up_noted.load(Ordering::SeqCst) != open.noted_ms && task.working.load(Ordering::SeqCst) == 0 {
                        task.collect_wake.notify_one();
                    }
                } else if worker_tasks_file::call_back_eligible(&state_dir, &task.key, &open) {
                    active_now = !task.collect_blocked.load(Ordering::SeqCst);
                    if task.working.load(Ordering::SeqCst) == 0 {
                        task.collect_wake.notify_one();
                    }
                } else {
                    task.collect_blocked.store(false, Ordering::SeqCst);
                }
            } else {
                task.collect_blocked.store(false, Ordering::SeqCst);
            }
        } else {
            task.collect_blocked.store(false, Ordering::SeqCst);
        }
        task.workers_active.store(active_now, Ordering::SeqCst);
        if active_now != was_active {
            was_active = active_now;
            host.recompute_status(&task);
        }
        drop(task);
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

/// Counts the turn back and takes it out of the pending ones however it ends,
/// even if the runner panics: a dead turn must not keep the daemon up for ever.
struct Done<'a>(&'a PartyHost, &'a PartyTask, u64, bool);

impl Drop for Done<'_> {
    fn drop(&mut self) {
        self.1.steering.finish_id(self.2);
        self.1.forget(self.2);
        self.1.working.fetch_sub(1, Ordering::SeqCst);
        if std::thread::panicking() {
            if self.3 {
                if let Some(state_dir) = &self.0.inner.state_dir {
                    worker_tasks_file::call_back_failed(state_dir, &self.1.key);
                }
            }
            refresh_workers_active(self.0, self.1);
            self.0.finish_turn_status(self.1, "failed");
        }
    }
}

/// Ensures queued turns never wedge `working` / `pending` if `work()` exits or panics.
struct WorkCleanup<'a> {
    host: &'a PartyHost,
    task: &'a PartyTask,
    queue: &'a mut mpsc::UnboundedReceiver<Queued>,
}

impl Drop for WorkCleanup<'_> {
    fn drop(&mut self) {
        self.queue.close();
        while let Ok(q) = self.queue.try_recv() {
            self.task.steering.finish_id(q.id);
            self.task.forget(q.id);
            self.task.working.fetch_sub(1, Ordering::SeqCst);
        }
        for qid in self.task.questions.abandon_all() {
            self.task.feed.push(PartyEvent::QuestionWithdrawn { id: qid });
        }
        if std::thread::panicking() {
            refresh_workers_active(self.host, self.task);
            self.host.finish_turn_status(self.task, "failed");
            let mut tasks = lock(&self.host.inner.tasks);
            if tasks.get(&self.task.key).is_some_and(|t| std::ptr::eq(t.as_ref(), self.task)) {
                tasks.remove(&self.task.key);
            }
            self.task.close();
        }
    }
}

fn try_auto_collect(
    host: &PartyHost,
    task: &PartyTask,
    runner: &dyn TurnRunner,
    last_blocked: &mut Option<(u64, &'static str)>,
) -> Option<OpenTasks> {
    let state_dir = host.inner.state_dir.as_deref()?;
    if lock(&task.meta).group == "resolved" {
        return None;
    }
    worker_tasks_file::note_cut_off(state_dir, &task.key);
    let open = worker_tasks_file::open_tasks(state_dir, &task.key)?;
    if !open.ready() {
        return None;
    }
    if worker_tasks_file::given_up(state_dir, &task.key, &open) {
        task.collect_blocked.store(false, Ordering::SeqCst);
        if task.given_up_noted.swap(open.noted_ms, Ordering::SeqCst) != open.noted_ms {
            let text = give_up_note(state_dir, &task.key, &open);
            task.feed.push(PartyEvent::Note { text });
        }
        refresh_workers_active(host, task);
        host.recompute_status(task);
        return None;
    }
    if !worker_tasks_file::call_back_eligible(state_dir, &task.key, &open) {
        return None;
    }
    if let Some(why) = runner.call_back_blocked(&open.planner, &open.asked) {
        let key = (open.noted_ms, blocked_kind(&why));
        task.collect_blocked.store(true, Ordering::SeqCst);
        task.workers_active.store(false, Ordering::SeqCst);
        if *last_blocked != Some(key) {
            *last_blocked = Some(key);
            task.feed.push(PartyEvent::Note { text: blocked_note(&why).into() });
        }
        host.recompute_status(task);
        return None;
    }
    task.collect_blocked.store(false, Ordering::SeqCst);
    *last_blocked = None;
    match worker_tasks_file::take_call_back(state_dir, &task.key, &open) {
        Taken::Yes => Some(open),
        Taken::GivenUp => {
            if task.given_up_noted.swap(open.noted_ms, Ordering::SeqCst) != open.noted_ms {
                let text = give_up_note(state_dir, &task.key, &open);
                task.feed.push(PartyEvent::Note { text });
            }
            refresh_workers_active(host, task);
            host.recompute_status(task);
            None
        }
        Taken::NotNow => {
            refresh_workers_active(host, task);
            host.recompute_status(task);
            None
        }
    }
}

/// One turn in the mode the task is in, which a terminal may change while it runs.
async fn run_in_its_mode(task: &PartyTask, runner: &mut dyn TurnRunner, prompt: &str, ui: &mut dyn Ui, cancel: &Cancel) -> (TurnStatus, String) {
    let before = task.skips.rows().last().map_or(0, |(number, _)| *number);
    {
        let mut switch = lock(&task.switch);
        runner.set_mode(task.mode());
        runner.follow_mode(Some(task.mode_news.subscribe()));
        *switch = runner.mode_switch();
    }
    let ended = runner.run(prompt, ui, cancel).await;
    runner.follow_mode(None);
    *lock(&task.switch) = None;
    let new = task.skips.rows().iter().filter(|(number, skipped)| *number > before && skipped.worker.is_none()).count();
    if new > 0 {
        let things = if new == 1 { "thing" } else { "things" };
        task.feed.push(PartyEvent::Note { text: format!("{new} {things} skipped in auto. /skipped shows what.") });
    }
    ended
}

async fn run_user_turn(
    host: &PartyHost,
    task: &PartyTask,
    runner: &mut dyn TurnRunner,
    answers: &Arc<AtomicU64>,
    turns: &mut u64,
    queued: Queued,
) -> bool {
    let Queued { id, kept, text, cancel, pass } = queued;
    let done = Done(host, task, id, false);
    if task.steering.begin_turn(id) == BeginTurn::AlreadySteered {
        task.message_done(kept);
        refresh_workers_active(host, task);
        drop(done);
        host.recompute_status(task);
        return false;
    }
    if cancel.is_cancelled() {
        task.message_done(kept);
        task.feed.push(PartyEvent::Note { text: "Stopped before it started.".into() });
        refresh_workers_active(host, task);
        drop(done);
        host.recompute_status(task);
        return false;
    }
    if let Some(number) = pass.filter(|number| task.skips.allow(*number).is_none()) {
        task.feed.push(PartyEvent::Note { text: format!("{number} is no longer on the list of skipped calls.") });
        refresh_workers_active(host, task);
        drop(done);
        host.recompute_status(task);
        return false;
    }
    *turns += 1;
    host.recompute_status(task);
    task.feed.push(PartyEvent::TurnStarted { turn: *turns });
    let mut ui = host.ui_for(task, Arc::clone(answers));
    let (status, said) = run_in_its_mode(task, runner, &text, &mut *ui, &cancel).await;
    drop(ui);
    task.message_done(kept);
    if let Some(number) = pass {
        task.skips.end_pass();
        if task.skips.get(number).is_some() {
            task.feed.push(PartyEvent::Note { text: format!("The model did not make this call, so it is still {number} on the /skipped list.") });
        }
    }
    if status == TurnStatus::Answered {
        *lock(&task.collect_again) = None;
        if let Some(state_dir) = &host.inner.state_dir {
            worker_tasks_file::allow_again(state_dir, &task.key);
        }
    }
    task.feed.push(PartyEvent::TurnEnded { turn: *turns, status: status_word(status).into(), text: said });
    refresh_workers_active(host, task);
    let next_status = match status {
        TurnStatus::Answered => "ready for review",
        TurnStatus::Failed | TurnStatus::NoRoute => "failed",
        TurnStatus::Cancelled => "stopped",
    };
    drop(done);
    host.finish_turn_status(task, next_status);
    if status == TurnStatus::Answered {
        task.collect_wake.notify_one();
    }
    status == TurnStatus::Answered
}

async fn run_collecting_turn(
    host: &PartyHost,
    task: &PartyTask,
    runner: &mut dyn TurnRunner,
    answers: &Arc<AtomicU64>,
    turns: &mut u64,
    open: OpenTasks,
    last_blocked: &mut Option<(u64, &'static str)>,
) -> bool {
    let (id, cancel) = (task.queued.fetch_add(1, Ordering::SeqCst), Cancel::new());
    task.begin(id, &cancel);
    task.working.fetch_add(1, Ordering::SeqCst);
    let done = Done(host, task, id, true);

    task.feed.push(PartyEvent::Note { text: "Collecting workers' finished work...".into() });
    let prompt = if open.cut_off {
        format!("{COLLECT_PROMPT}{CUT_OFF}")
    } else {
        COLLECT_PROMPT.to_string()
    };
    runner.prepare_call_back(&open.planner, &open.asked, open.grill.clone());
    *turns += 1;
    host.recompute_status(task);
    task.feed.push(PartyEvent::TurnStarted { turn: *turns });
    let mut ui = host.ui_for(task, Arc::clone(answers));
    let (status, said) = run_in_its_mode(task, runner, &prompt, &mut *ui, &cancel).await;
    drop(ui);
    runner.finish_call_back();

    if let Some(state_dir) = &host.inner.state_dir {
        if matches!(status, TurnStatus::Failed | TurnStatus::NoRoute) {
            worker_tasks_file::call_back_failed(state_dir, &task.key);
        } else {
            worker_tasks_file::call_back_ended(state_dir, &task.key);
        }
        if let Some(rem) = worker_tasks_file::open_tasks(state_dir, &task.key).filter(|o| o.ready() && o.noted_ms == open.noted_ms) {
            if worker_tasks_file::tries(state_dir, &task.key) >= worker_tasks_file::CALL_BACK_TRIES {
                if task.given_up_noted.swap(rem.noted_ms, Ordering::SeqCst) != rem.noted_ms {
                    let text = give_up_note(state_dir, &task.key, &rem);
                    task.feed.push(PartyEvent::Note { text });
                }
            } else if let Some(why) = runner.call_back_blocked(&rem.planner, &rem.asked) {
                worker_tasks_file::allow_again(state_dir, &task.key);
                task.collect_blocked.store(true, Ordering::SeqCst);
                *last_blocked = Some((rem.noted_ms, blocked_kind(&why)));
                task.feed.push(PartyEvent::Note { text: blocked_note(&why).into() });
            } else {
                let made = worker_tasks_file::tries(state_dir, &task.key).saturating_sub(1) as usize;
                let auto = status != TurnStatus::Cancelled && (Store { dir: state_dir.join("workers") }).leave(&task.key) == Leave::All;
                let again = TRY_AGAIN.get(made).zip(host.inner.try_again_after.get(made)).filter(|_| auto);
                *lock(&task.collect_again) = again.map(|(_, wait)| tokio::time::Instant::now() + *wait);
                let when = again.map_or("after your next message is answered", |((_, when), _)| when);
                let text = if rem.cut_off && worker_tasks_file::unmerged(state_dir, &task.key) == 0 {
                    format!("Nothing is left to merge, but Kael has not finished checking your workers' work. It goes on {when}.")
                } else {
                    format!("The workers' finished work is kept, but not merged yet. Kael tries again {when}.")
                };
                task.feed.push(PartyEvent::Note { text });
            }
        }
    }

    task.feed.push(PartyEvent::TurnEnded { turn: *turns, status: status_word(status).into(), text: said });
    refresh_workers_active(host, task);
    let next_status = match status {
        TurnStatus::Answered => "ready for review",
        TurnStatus::Failed | TurnStatus::NoRoute => "failed",
        TurnStatus::Cancelled => "stopped",
    };
    drop(done);
    host.finish_turn_status(task, next_status);
    status == TurnStatus::Answered
}

/// Puts the messages of task `key` that Kael was stopped in back in its saved conversation, unless
/// another Kael has a turn of it to run.
pub(crate) fn bring_back(state_dir: &Path, key: &str, runner: &mut dyn TurnRunner) -> Vec<String> {
    let elsewhere = || worker_tasks_file::turn_elsewhere(state_dir, key);
    if elsewhere() {
        return Vec::new();
    }
    let (ids, messages): (Vec<i64>, Vec<String>) = task_db::unfinished_messages(state_dir, key).unwrap_or_default().into_iter().unzip();
    if ids.is_empty() || elsewhere() {
        return Vec::new();
    }
    if !runner.stopped_in(state_dir, key, &messages) {
        return Vec::new();
    }
    for id in ids {
        let _ = task_db::message_done(state_dir, id);
    }
    messages
}

/// How the tasks that chat `told` started are going, a line for each. Kael writes it, and it is no part of
/// the saved conversation: what a task says starts nothing there.
fn take_reports(host: &PartyHost, told: &str) -> Vec<String> {
    let Some(state_dir) = host.inner.state_dir.as_deref() else { return Vec::new() };
    let due = task_db::take_due(state_dir, told).unwrap_or_default();
    due.into_iter()
        .map(|report| {
            let how = match report.status.as_str() {
                "waiting for you" => "needs you",
                "failed" => "failed",
                "stopped" => "was stopped with Kael",
                _ if is_channel(&report.key) => "answered",
                _ => "is ready",
            };
            let task = lock(&host.inner.tasks).get(&report.key).filter(|_| report.status == "waiting for you").cloned();
            let asks = task.and_then(|task| task.live_fields().question);
            let said = asks.map_or(report.said, |asks| if asks.summary.trim().is_empty() { asks.ask } else { asks.summary });
            let line = if said.is_empty() { format!("{} {how}", report.title) } else { format!("{} {how}: {said}", report.title) };
            control::clip(&kael_shared::domain::text::one_line(&line), REPORT_CHARS)
        })
        .collect()
}

async fn work(
    host: PartyHost,
    task: Arc<PartyTask>,
    mut runner: Box<dyn TurnRunner>,
    mut queue: mpsc::UnboundedReceiver<Queued>,
    mut rename_rx: mpsc::UnboundedReceiver<RenameOp>,
    initial_turns: u64,
) {
    let cleanup = WorkCleanup { host: &host, task: &task, queue: &mut queue };
    let answers = Arc::new(AtomicU64::new(initial_turns));
    let mut turns = initial_turns;
    let mut last_blocked: Option<(u64, &'static str)> = None;
    let mut naming: Option<(u64, tokio::task::JoinHandle<Box<dyn std::any::Any + Send>>)> = None;
    let mut asked_naming: Option<(u64, tokio::task::JoinHandle<AskedNameResult>)> = None;
    let mut try_naming = !hands_out(&task.key) && initial_turns > 0 && runner.wants_session_name();
    loop {
        if task.is_closed() {
            break;
        }
        let queue = &mut *cleanup.queue;
        runner.set_mode(task.mode());
        while let Ok(op) = rename_rx.try_recv() {
            match op {
                RenameOp::Explicit(name) => {
                    if let Some((_, h)) = naming.take() {
                        h.abort();
                    }
                    if let Some((_, h)) = asked_naming.take() {
                        h.abort();
                    }
                    try_naming = false;
                    runner.set_explicit_name(&name);
                }
                RenameOp::Generate(expected_gen) => {
                    if task.rename_gen.load(Ordering::SeqCst) == expected_gen {
                        if let Some((_, h)) = asked_naming.take() {
                            h.abort();
                        }
                        if let Some(fut) = runner.start_asked_naming() {
                            asked_naming = Some((expected_gen, tokio::spawn(fut)));
                        } else {
                            task.feed.push(PartyEvent::Note { text: "Could not rename: naming is unavailable.".into() });
                        }
                    }
                }
            }
        }
        if try_naming && naming.is_none() && !task.explicitly_named.load(Ordering::SeqCst) {
            try_naming = false;
            let rename_gen = task.rename_gen.load(Ordering::SeqCst);
            if let Some(fut) = runner.start_naming() {
                naming = Some((rename_gen, tokio::spawn(fut)));
            }
        }
        if task.look_again.swap(false, Ordering::SeqCst) {
            let back = {
                let _nothing_sent = lock(&task.queue);
                let idle = task.working.load(Ordering::SeqCst) == 0;
                host.inner.state_dir.as_deref().filter(|_| idle).map(|state| bring_back(state, &task.key, &mut *runner))
            };
            for message in back.unwrap_or_default() {
                turns += 1;
                task.feed.push(PartyEvent::User { text: message });
                task.feed.push(PartyEvent::TurnStarted { turn: turns });
                task.feed.push(PartyEvent::TurnEnded { turn: turns, status: status_word(TurnStatus::Cancelled).into(), text: STOPPED_NOTE.into() });
            }
        }
        if task.reports_due.swap(false, Ordering::SeqCst) && task.feed.terminals() > 0 {
            for text in take_reports(&host, &task.key) {
                task.feed.push(PartyEvent::Note { text });
            }
        }
        let next = match queue.try_recv() {
            Ok(q) => Some(q),
            Err(mpsc::error::TryRecvError::Disconnected) => break,
            Err(mpsc::error::TryRecvError::Empty) => {
                if task.working.load(Ordering::SeqCst) == 0
                    && task.feed.terminals() == 0
                    && lock(&task.meta).group == "resolved"
                {
                    let _gate = host.gate(&task.key).await;
                    host.evict_if_idle(&task.key);
                }
                if task.is_closed() {
                    break;
                }
                if let Some(open) = try_auto_collect(&host, &task, &*runner, &mut last_blocked) {
                    if run_collecting_turn(&host, &task, &mut *runner, &answers, &mut turns, open, &mut last_blocked).await {
                        try_naming = !hands_out(&task.key) && !task.explicitly_named.load(Ordering::SeqCst) && runner.wants_session_name();
                    }
                    continue;
                }
                tokio::select! {
                    biased;
                    queued = queue.recv() => match queued {
                        Some(q) => Some(q),
                        None => break,
                    },
                    op = rename_rx.recv() => {
                        if let Some(op) = op {
                            match op {
                                RenameOp::Explicit(name) => {
                                    if let Some((_, h)) = naming.take() {
                                        h.abort();
                                    }
                                    if let Some((_, h)) = asked_naming.take() {
                                        h.abort();
                                    }
                                    try_naming = false;
                                    runner.set_explicit_name(&name);
                                }
                                RenameOp::Generate(expected_gen) => {
                                    if task.rename_gen.load(Ordering::SeqCst) == expected_gen {
                                        if let Some((_, h)) = asked_naming.take() {
                                            h.abort();
                                        }
                                        if let Some(fut) = runner.start_asked_naming() {
                                            asked_naming = Some((expected_gen, tokio::spawn(fut)));
                                        } else {
                                            task.feed.push(PartyEvent::Note { text: "Could not rename: naming is unavailable.".into() });
                                        }
                                    }
                                }
                            }
                        }
                        None
                    }
                    _ = task.collect_wake.notified() => None,
                    done = async {
                        match asked_naming.as_mut() {
                            Some((_, handle)) => handle.await,
                            None => std::future::pending().await,
                        }
                    } => {
                        let expected_gen = asked_naming.take().map_or(u64::MAX, |(g, _)| g);
                        if !task.is_closed() && task.rename_gen.load(Ordering::SeqCst) == expected_gen {
                            match done {
                                Ok(Ok((copy, name))) => {
                                    if let Some(title) = runner.take_asked_naming(copy, &name) {
                                        if host.rename_task_if_current(&task, title.clone(), expected_gen, true) {
                                            task.feed.push(PartyEvent::Note { text: format!("renamed to: {title}") });
                                        }
                                    }
                                }
                                Ok(Err(why)) => {
                                    task.feed.push(PartyEvent::Note { text: format!("Could not rename: {why}") });
                                }
                                Err(_) => {}
                            }
                        }
                        None
                    }
                    done = async {
                        match naming.as_mut() {
                            Some((_, handle)) => handle.await,
                            None => std::future::pending().await,
                        }
                    } => {
                        let expected_gen = naming.take().map_or(u64::MAX, |(g, _)| g);
                        if !task.is_closed()
                            && !task.explicitly_named.load(Ordering::SeqCst)
                            && task.rename_gen.load(Ordering::SeqCst) == expected_gen
                        {
                            if let Ok(result) = done {
                                if let Some(title) = runner.take_naming(result) {
                                    host.rename_task_if_current(&task, title, expected_gen, false);
                                }
                            }
                        }
                        None
                    }
                }
            }
        };
        if let Some(queued) = next {
            if task.is_closed() {
                task.forget(queued.id);
                task.working.fetch_sub(1, Ordering::SeqCst);
                break;
            }
            if run_user_turn(&host, &task, &mut *runner, &answers, &mut turns, queued).await {
                try_naming = !hands_out(&task.key) && !task.explicitly_named.load(Ordering::SeqCst) && runner.wants_session_name();
            }
        }
    }
    if let Some((_, handle)) = naming {
        handle.abort();
    }
    if let Some((_, handle)) = asked_naming {
        handle.abort();
    }
}

/// Callback invoked when a task transitions to `"waiting for you"`, `"ready for review"` or
/// `"failed"` with no terminals connected, and when a question waits although one is. Arguments:
/// `(task_key, title, status)`.
pub type Notifier = Arc<dyn Fn(&str, &str, &str) + Send + Sync>;

fn noop_notifier() -> Notifier {
    Arc::new(|_, _, _| {})
}

fn valid_ntfy_url(url: &str) -> Option<String> {
    let trimmed = url.trim();
    if !(trimmed.starts_with("http://") || trimmed.starts_with("https://")) {
        return None;
    }
    if trimmed.chars().any(char::is_control) {
        return None;
    }
    Some(trimmed.to_string())
}

fn sanitize_header_value(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).collect()
}

fn real_notifier() -> Notifier {
    Arc::new(|task_key, title, status| {
        let summary = format!("kael party: {status}");
        let body = if title.is_empty() { task_key.to_string() } else { title.to_string() };
        let local_only = matches!(std::env::var("KAEL_LOCAL_ONLY").or_else(|_| std::env::var("JEV_LOCAL_ONLY")).ok().as_deref(), Some("1" | "true" | "yes"));
        let ntfy_url = if local_only {
            None
        } else {
            std::env::var("KAEL_NTFY_URL")
                .ok()
                .and_then(|v| valid_ntfy_url(&v))
                .or_else(|| std::env::var("JEV_NTFY_URL").ok().and_then(|v| valid_ntfy_url(&v)))
        };
        let task_key = sanitize_header_value(task_key);
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(async move {
                let _ = tokio::process::Command::new("notify-send")
                    .arg("--")
                    .arg(&summary)
                    .arg(&body)
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .status()
                    .await;
                if let Some(url) = ntfy_url {
                    let msg = format!("{summary}: {body}");
                    let title_hdr = format!("kael party ({task_key})");
                    let _ = tokio::process::Command::new("curl")
                        .args(["-fsSL", "--proto", "=http,https", "--proto-redir", "=http,https", "-m", "5", "-X", "POST", "-H"])
                        .arg(format!("Title: {title_hdr}"))
                        .arg("-d")
                        .arg(&msg)
                        .arg("--")
                        .arg(&url)
                        .stdin(std::process::Stdio::null())
                        .stdout(std::process::Stdio::null())
                        .stderr(std::process::Stdio::null())
                        .status()
                        .await;
                }
            });
        } else {
            std::thread::spawn(move || {
                let _ = std::process::Command::new("notify-send")
                    .arg("--")
                    .arg(&summary)
                    .arg(&body)
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .status();
                if let Some(url) = ntfy_url {
                    let msg = format!("{summary}: {body}");
                    let title_hdr = format!("kael party ({task_key})");
                    let _ = std::process::Command::new("curl")
                        .args(["-fsSL", "--proto", "=http,https", "--proto-redir", "=http,https", "-m", "5", "-X", "POST", "-H"])
                        .arg(format!("Title: {title_hdr}"))
                        .arg("-d")
                        .arg(&msg)
                        .arg("--")
                        .arg(&url)
                        .stdin(std::process::Stdio::null())
                        .stdout(std::process::Stdio::null())
                        .stderr(std::process::Stdio::null())
                        .status();
                }
            });
        }
    })
}

/// Clones share the tasks.
#[derive(Clone)]
pub struct PartyHost {
    inner: Arc<HostInner>,
}

struct HostInner {
    make: MakeRunner,
    clock: Clock,
    state_dir: Option<PathBuf>,
    notify: Notifier,
    tasks: Mutex<HashMap<String, Arc<PartyTask>>>,
    gates: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    /// Serializes `MAX_CONCURRENT_WORKING` admission checks and tracks in-flight `party_start` / `party_send` reservations.
    start_cap_lock: Mutex<()>,
    in_flight_starts: AtomicUsize,
    board_tx: broadcast::Sender<PartyLine>,
    next: AtomicU64,
    /// Shared ask counter across every turn in this daemon so concurrent turns keep the
    /// real process id without colliding on `<pid>-<n>.json`.
    board_next: Arc<AtomicU64>,
    /// Where `party-schedules.json` is; `None` watches nothing.
    config_dir: Option<PathBuf>,
    schedule_every: Duration,
    /// The waits of [`TRY_AGAIN`].
    try_again_after: [Duration; 2],
    /// Schedules in the file at the last look: while there are any, the daemon stays up.
    schedules: AtomicUsize,
    board_schedules: Mutex<Vec<BoardSchedule>>,
    board_sent: Mutex<Option<PartyLine>>,
    watching: AtomicBool,
    /// How long a question waits before the person is told although a terminal is open.
    tell_after: Duration,
    /// How long a report waits: a task reads `waiting for you` just before its question is there.
    report_after: Duration,
    /// Names this daemon run: event numbers start over in each.
    epoch: String,
    parked_watchers: Mutex<HashMap<String, Vec<tokio::sync::oneshot::Sender<Arc<PartyTask>>>>>,
    watchers: Mutex<watch::Watchers>,
    watchers_tx: tokio::sync::watch::Sender<usize>,
    web: Mutex<Option<web::WebServer>>,
}

impl PartyHost {
    pub fn new(make: MakeRunner, clock: Clock) -> Self {
        Self::with_state(make, clock, None)
    }

    pub fn with_state(make: MakeRunner, clock: Clock, state_dir: Option<PathBuf>) -> Self {
        let (board_tx, _) = broadcast::channel(64);
        let (watchers_tx, _) = tokio::sync::watch::channel(0);
        Self {
            inner: Arc::new(HostInner {
                make,
                clock,
                state_dir,
                notify: noop_notifier(),
                tasks: Mutex::default(),
                gates: Mutex::default(),
                start_cap_lock: Mutex::default(),
                in_flight_starts: AtomicUsize::new(0),
                board_tx,
                next: AtomicU64::new(1),
                board_next: Arc::new(AtomicU64::new(1)),
                config_dir: None,
                schedule_every: Duration::from_secs(30),
                try_again_after: TRY_AGAIN.map(|(wait, _)| wait),
                schedules: AtomicUsize::new(0),
                board_schedules: Mutex::default(),
                board_sent: Mutex::default(),
                watching: AtomicBool::new(false),
                tell_after: Duration::from_secs(60),
                report_after: Duration::from_secs(3),
                epoch: kael_shared::infrastructure::secret::new_token().chars().take(16).collect(),
                parked_watchers: Mutex::default(),
                watchers: Mutex::default(),
                watchers_tx,
                web: Mutex::default(),
            }),
        }
    }

    pub fn with_notifier(self, notify: Notifier) -> Self {
        let inner = Arc::try_unwrap(self.inner).ok().expect("with_notifier must be called before cloning PartyHost");
        Self {
            inner: Arc::new(HostInner { notify, ..inner }),
        }
    }

    /// Name this daemon run `epoch` (made up at random otherwise).
    pub fn with_epoch(self, epoch: &str) -> Self {
        let inner = Arc::try_unwrap(self.inner).ok().expect("with_epoch must be called before cloning PartyHost");
        Self {
            inner: Arc::new(HostInner { epoch: epoch.to_string(), ..inner }),
        }
    }

    /// Watch `<config_dir>/party-schedules.json` every `every` once the daemon starts.
    pub fn with_schedules(self, config_dir: PathBuf, every: Duration) -> Self {
        let initial: Vec<BoardSchedule> = party_schedules::read(&config_dir)
            .iter()
            .map(party_schedules::PartySchedule::to_board_schedule)
            .collect();
        let inner = Arc::try_unwrap(self.inner).ok().expect("with_schedules must be called before cloning PartyHost");
        inner.schedules.store(initial.len(), Ordering::SeqCst);
        *lock(&inner.board_schedules) = initial;
        Self {
            inner: Arc::new(HostInner { config_dir: Some(config_dir), schedule_every: every, ..inner }),
        }
    }

    pub fn real() -> Self {
        let clock: Clock = Arc::new(|| std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64));
        let host = Self::with_state(engine_runner(), clock, kael_shared::infrastructure::jsonl_log::state_dir()).with_notifier(real_notifier());
        match kael_approval::application::extensions::config_dir(|n| std::env::var(n).ok()) {
            Some(config) => host.with_schedules(config, Duration::from_secs(30)),
            None => host,
        }
    }

    fn look_at_schedules(&self) {
        let Some(config) = &self.inner.config_dir else { return };
        let schedules = party_schedules::read(config);
        self.inner.schedules.store(schedules.len(), Ordering::SeqCst);
        let board_schedules: Vec<BoardSchedule> = schedules.iter().map(party_schedules::PartySchedule::to_board_schedule).collect();
        let changed = {
            let mut slot = lock(&self.inner.board_schedules);
            if *slot == board_schedules {
                false
            } else {
                *slot = board_schedules.clone();
                true
            }
        };
        if changed {
            let _ = self.inner.board_tx.send(PartyLine::Schedules { schedules: board_schedules });
        }
        if let Some(state) = &self.inner.state_dir {
            if party_schedules::tick(state, &schedules, (self.inner.clock)()) {
                self.broadcast_board();
            }
        }
    }

    /// Tasks that say `working` or `waiting for you` of a Kael that is gone are `stopped`, and the messages
    /// it left go to those that are open here already. The board is sent again when another Kael changed it.
    fn settle_rows(&self) {
        let Some(state_dir) = self.inner.state_dir.as_deref() else { return };
        for row in task_db::list(state_dir).unwrap_or_default() {
            let over = matches!(row.status.as_str(), "working" | "waiting for you") && !at_work(state_dir, &row.key);
            let Some(task) = lock(&self.inner.tasks).get(&row.key).cloned().filter(|task| !task.is_closed()) else {
                if over {
                    let _ = task_db::mark_stopped(state_dir, &row.key, &row.status);
                }
                continue;
            };
            if over {
                self.settle_open(state_dir, &task, &row.status);
            }
            if task_db::unfinished_messages(state_dir, &task.key).is_ok_and(|left| !left.is_empty()) {
                task.look_again.store(true, Ordering::SeqCst);
                task.collect_wake.notify_one();
            }
        }
        self.tell_reports();
        if *lock(&self.inner.board_sent) != Some(self.board_line()) {
            self.broadcast_board();
        }
    }

    /// `task` is open and idle here, but another Kael that is gone left its row at `status`.
    fn settle_open(&self, state_dir: &Path, task: &PartyTask, status: &str) {
        let _serial = lock(&task.status_lock);
        let Some(row) = task_db::get(state_dir, &task.key).ok().flatten().filter(|row| row.status == status) else { return };
        let stopped = || "stopped".to_string();
        let before = {
            let mut meta = lock(&task.meta);
            if meta.status == status || task.working.load(Ordering::SeqCst) > 0 {
                return;
            }
            (meta.title, meta.last_ended) = (row.title, stopped());
            std::mem::replace(&mut meta.status, stopped())
        };
        let due = Some(stopped()).filter(|_| task.feed.terminals() == 0);
        let _ = task_db::set_due(state_dir, &task.key, due.as_deref(), "");
        self.persist_row(&task.row());
        if before != stopped() {
            task.feed.push(PartyEvent::Status { status: stopped() });
        }
    }

    fn suggested(&self, key: &str) -> bool {
        self.inner.state_dir.as_deref().is_some_and(|s| task_db::get(s, key).ok().flatten().is_some_and(|row| row.group == task_db::SUGGESTED))
    }

    /// Accept the suggestion `key`: one terminal wins the claim, its first message is queued
    /// before any other terminal can open the task, and the task keeps the suggestion's key.
    async fn accept(&self, key: &str, mode: Mode) -> Result<(Arc<PartyTask>, u64), String> {
        let Some(state_dir) = self.inner.state_dir.clone() else {
            return Err("suggestions need the state folder".into());
        };
        if let Ok(Some(row)) = task_db::get(&state_dir, key) {
            if row.group == task_db::SUGGESTED && !Path::new(&row.dir).is_dir() {
                return Err(format!("the folder {} is gone", row.dir));
            }
        }
        let _gate = self.gate(key).await;
        let row = match task_db::get(&state_dir, key) {
            Ok(Some(row)) if row.group == task_db::SUGGESTED => row,
            Ok(_) => {
                return Err(match task_db::claim(&state_dir, key, (self.inner.clock)()) {
                    Ok(Err(why)) => not_open_text(&why).into(),
                    _ => UNREADABLE.into(),
                });
            }
            Err(_) => return Err(UNREADABLE.into()),
        };
        let dir = PathBuf::from(&row.dir);
        let (mode, cap_note) = self.cap_mode(&dir, mode);
        let mut runner = (self.inner.make)(dir.clone(), mode).await;
        let claimed = match task_db::claim(&state_dir, key, (self.inner.clock)()) {
            Ok(Ok(claimed)) => claimed,
            Ok(Err(why)) => return Err(not_open_text(&why).into()),
            Err(_) => return Err(UNREADABLE.into()),
        };
        runner.adopt_conversation_key(Some(&state_dir), key);
        let meta = TaskMeta {
            title: claimed.title,
            status: "working".into(),
            group: "important".into(),
            last_ended: "ready for review".into(),
            updated_ms: (self.inner.clock)(),
        };
        let task = PartyTask::start(self.clone(), key.to_string(), dir, mode, meta, runner, Vec::new());
        if let Some(text) = cap_note {
            task.feed.push(PartyEvent::Note { text });
        }
        self.insert_task(key.to_string(), task.clone());
        let Some(n) = task.send(claimed.prompt) else {
            return Err("task stopped before starting".into());
        };
        self.persist_row(&task.row());
        self.save_mode(&task);
        self.broadcast_board();
        Ok((task, n))
    }

    fn dismiss(&self, key: &str) -> Result<(), String> {
        let Some(state_dir) = &self.inner.state_dir else {
            return Err("suggestions need the state folder".into());
        };
        match task_db::dismiss(state_dir, key) {
            Ok(Ok(())) => {
                self.broadcast_board();
                Ok(())
            }
            Ok(Err(why)) => Err(not_open_text(&why).into()),
            Err(_) => Err(UNREADABLE.into()),
        }
    }

    fn persist_row(&self, row: &TaskRow) {
        if let Some(state_dir) = &self.inner.state_dir {
            let _ = task_db::upsert(state_dir, row);
        }
    }

    fn save_mode(&self, task: &PartyTask) {
        if let Some(state_dir) = &self.inner.state_dir {
            let _ = task_db::set_mode(state_dir, &task.key, task.mode().name());
        }
    }

    /// Stops every live running worker delegated by `key`, if its server is still alive.
    pub(super) fn stop_workers(&self, key: &str) -> bool {
        let Some(state_dir) = self.inner.state_dir.as_deref() else {
            return false;
        };
        if !worker_tasks_file::open_tasks(state_dir, key)
            .is_some_and(|open| open.running > 0 && worker_tasks_file::server_alive(&open))
        {
            return false;
        }
        worker_tasks_file::stop(state_dir, key).is_ok()
    }

    fn cap_mode(&self, dir: &Path, mode: Mode) -> (Mode, Option<String>) {
        match crate::application::team_rules::Team::load_cap(dir) {
            Ok(cap) => {
                let allowed = kael_approval::domain::profile::Profile::of_mode(mode).capped_by(cap).mode();
                let note = (allowed != mode).then(|| format!("{mode} mode is above this repo's .kael/team.json limit; using {allowed}"));
                (allowed, note)
            }
            Err(e) => {
                let allowed = kael_approval::domain::profile::Profile::of_mode(mode)
                    .capped_by(Some(kael_approval::domain::profile::Profile::Locked))
                    .mode();
                let note = (allowed != mode).then(|| format!("{e}; holding to plan mode until .kael/team.json can be read"));
                (allowed, note)
            }
        }
    }

    fn sync_mode_file(&self, task: &PartyTask) {
        let file = self.inner.state_dir.as_ref().map(|state| mode_file(state, &task.key));
        if let Some(file) = file.filter(|file| file.exists()) {
            let _ = SystemHost.write_private(&file, task.mode().name());
        }
    }

    /// `task` goes on in the mode the person gave, if they gave one, and so do its workers, which run
    /// between turns too.
    fn follow_mode(&self, task: &PartyTask, given: Option<Mode>) {
        let Some(requested) = given else {
            return;
        };
        let (allowed, note) = self.cap_mode(&task.dir, requested);
        if task.change_mode(allowed) {
            self.save_mode(task);
            self.sync_mode_file(task);
        }
        if let Some(text) = note {
            task.feed.push(PartyEvent::Note { text });
        }
    }

    fn board_line(&self) -> PartyLine {
        let live_tasks: HashMap<String, Arc<PartyTask>> = lock(&self.inner.tasks).clone();
        let mut tasks = if let Some(state_dir) = &self.inner.state_dir {
            let mut prompts = task_db::open_prompts(state_dir).unwrap_or_default();
            task_db::list(state_dir)
                .map(|rows| {
                    rows.into_iter()
                        .map(|row| {
                            let prompt = prompts.remove(&row.key);
                            let mut task = if let Some(live) = live_tasks.get(&row.key) {
                                let LiveFields { summary, question, todos, workers, grill } = live.live_fields();
                                BoardTask { prompt, summary, question, todos, workers, grill, ..board_task_from_row(row) }
                            } else {
                                BoardTask { prompt, ..board_task_from_row(row) }
                            };
                            if task.group == task_db::SUGGESTED && task.summary.is_none() {
                                task.summary = task.prompt.as_deref().and_then(one_line_summary);
                            }
                            task
                        })
                        .collect()
                })
                .unwrap_or_else(|_| self.memory_board_tasks())
        } else {
            self.memory_board_tasks()
        };
        if tasks.is_empty() && self.inner.state_dir.is_none() {
            tasks = self.memory_board_tasks();
        }
        put_in_channels(&mut tasks);
        PartyLine::Board { tasks }
    }

    fn schedules_line(&self) -> PartyLine {
        PartyLine::Schedules {
            schedules: lock(&self.inner.board_schedules).clone(),
        }
    }

    fn memory_board_tasks(&self) -> Vec<BoardTask> {
        let mut tasks: Vec<BoardTask> = self
            .all()
            .into_iter()
            .map(|t| {
                let LiveFields { summary, question, todos, workers, grill } = t.live_fields();
                BoardTask { summary, question, todos, workers, grill, ..board_task_from_row(t.row()) }
            })
            .collect();
        tasks.sort_by(|a, b| b.updated_ms.cmp(&a.updated_ms).then_with(|| a.task.cmp(&b.task)));
        tasks
    }

    fn broadcast_board(&self) {
        let line = self.board_line();
        *lock(&self.inner.board_sent) = Some(line.clone());
        let _ = self.inner.board_tx.send(line);
    }

    fn update_meta(&self, task: &PartyTask, edit: impl FnOnce(&mut TaskMeta)) {
        let notify = {
            let _serial = lock(&task.status_lock);
            if task.is_closed() {
                return;
            }
            let change = {
                let mut meta = lock(&task.meta);
                let prev_group = meta.group.clone();
                let prev_status = meta.status.clone();
                let prev_title = meta.title.clone();
                edit(&mut meta);
                let next = if meta.group == "resolved" {
                    "resolved".to_string()
                } else if task.questions.open_count() > 0 {
                    "waiting for you".to_string()
                } else if task.working.load(Ordering::SeqCst) > 0 || task.workers_active.load(Ordering::SeqCst) {
                    "working".to_string()
                } else {
                    meta.last_ended.clone()
                };
                let status_changed = next != prev_status;
                let group_changed = meta.group != prev_group;
                let title_changed = meta.title != prev_title;
                if status_changed || group_changed || title_changed {
                    meta.status = next.clone();
                    meta.updated_ms = (self.inner.clock)();
                    let row = TaskRow {
                        key: task.key.clone(),
                        dir: task.dir.display().to_string(),
                        title: meta.title.clone(),
                        status: meta.status.clone(),
                        group: meta.group.clone(),
                        updated_ms: meta.updated_ms,
                    };
                    Some((row, status_changed.then_some((next, meta.title.clone()))))
                } else {
                    None
                }
            };
            if let Some((row, status)) = change {
                if let Some((status, _)) = &status {
                    self.report(task, status);
                }
                self.persist_row(&row);
                let notify = status.and_then(|(status, title)| {
                    task.feed.push(PartyEvent::Status { status: status.clone() });
                    let (waits, seen) = (status == "waiting for you", task.feed.terminals() > 0);
                    if waits {
                        let wait = task.waits.fetch_add(1, Ordering::SeqCst) + 1;
                        if seen {
                            self.tell_later(&task.key, wait);
                        }
                    }
                    (!seen && (waits || status == "ready for review" || status == "failed")).then_some((title, status))
                });
                self.broadcast_board();
                notify
            } else {
                None
            }
        };
        if let Some((title, status)) = notify {
            (self.inner.notify)(&task.key, &title, &status);
        }
    }

    /// Task `key` is at `status` now: that is told in the chat that started it, unless the person has the
    /// task open or ended it.
    fn report(&self, task: &PartyTask, status: &str) {
        let Some(state_dir) = self.inner.state_dir.as_deref().filter(|dir| task_db::watched(dir, &task.key).unwrap_or(false)) else { return };
        let (open, over) = (task.feed.terminals() > 0, matches!(status, "ready for review" | "failed"));
        if matches!(status, "stopped" | "resolved") {
            let _ = task_db::unwatch(state_dir, &task.key);
        } else if (over || status == "waiting for you") && !open {
            let said = if over { control::clip(&task.last_said(), REPORT_CHARS) } else { String::new() };
            let _ = task_db::set_due(state_dir, &task.key, Some(status), &said);
            if let Ok(runtime) = tokio::runtime::Handle::try_current() {
                let host = self.clone();
                runtime.spawn(async move {
                    tokio::time::sleep(host.inner.report_after).await;
                    host.tell_reports();
                });
            }
        } else {
            let _ = task_db::set_due(state_dir, &task.key, None, "");
        }
    }

    /// The person goes on in task `key` by themselves: what comes of it is not told elsewhere.
    fn theirs(&self, key: &str) {
        if let Some(state_dir) = self.inner.state_dir.as_deref() {
            let _ = task_db::unwatch(state_dir, key);
        }
    }

    /// Has the open chats that hand work out show what is due there, after the turn that runs in each.
    fn tell_reports(&self) {
        for task in lock(&self.inner.tasks).values().filter(|task| hands_out(&task.key) && task.feed.terminals() > 0) {
            task.reports_due.store(true, Ordering::SeqCst);
            task.collect_wake.notify_one();
        }
    }

    /// An open terminal is no sign that anybody looks at it: if question number `wait` of task `key`
    /// is still open after a while, tell the person anyway.
    fn tell_later(&self, key: &str, wait: u64) {
        let Ok(runtime) = tokio::runtime::Handle::try_current() else { return };
        let (host, key) = (self.clone(), key.to_string());
        runtime.spawn(async move {
            tokio::time::sleep(host.inner.tell_after).await;
            let Some(task) = lock(&host.inner.tasks).get(&key).cloned() else { return };
            let meta = lock(&task.meta).clone();
            if meta.status == "waiting for you" && task.waits.load(Ordering::SeqCst) == wait {
                (host.inner.notify)(&key, &meta.title, &meta.status);
            }
        });
    }

    fn recompute_status(&self, task: &PartyTask) {
        self.update_meta(task, |_| {});
    }

    fn rename_task_explicit(&self, task: &PartyTask, title: String) {
        self.update_meta(task, |meta| {
            task.explicitly_named.store(true, Ordering::SeqCst);
            task.rename_gen.fetch_add(1, Ordering::SeqCst);
            meta.title = title;
        });
    }

    fn rename_task_if_current(&self, task: &PartyTask, title: String, expected_gen: u64, allow_after_explicit: bool) -> bool {
        let mut applied = false;
        self.update_meta(task, |meta| {
            if task.rename_gen.load(Ordering::SeqCst) == expected_gen
                && (allow_after_explicit || !task.explicitly_named.load(Ordering::SeqCst))
            {
                meta.title = title;
                applied = true;
            }
        });
        applied
    }

    fn finish_turn_status(&self, task: &PartyTask, next_status: &str) {
        self.update_meta(task, |meta| {
            meta.last_ended = next_status.into();
        });
    }

    /// A question opened or closed: recompute the task's board status atomically.
    fn questions_changed(&self, task: &PartyTask, _open: usize) {
        self.recompute_status(task);
    }

    /// The `Ui` of one turn on `task`: a `PartyUi`, and when the state folder is known also
    /// wrapped in `RemoteAnswers`, so the desktop app can answer beside the terminals (F14).
    fn ui_for(&self, task: &PartyTask, answers: Arc<AtomicU64>) -> Box<dyn Ui> {
        let ui = PartyUi::with_steering(task.feed.clone(), answers, task.questions.clone(), Some(Arc::clone(&task.steering)));
        match &self.inner.state_dir {
            Some(state_dir) => {
                let board = Arc::new(AskFiles::new(state_dir));
                Box::new(RemoteAnswers::with_counter(
                    ui,
                    board,
                    self.inner.clock.clone(),
                    task.mode(),
                    std::process::id(),
                    Arc::clone(&self.inner.board_next),
                ))
            }
            None => Box::new(ui),
        }
    }

    /// The status a task shows on the board right now, for tests and the like.
    pub fn task_status(&self, key: &str) -> Option<String> {
        lock(&self.inner.tasks).get(key).map(|t| lock(&t.meta).status.clone())
    }

    async fn create_task(&self, dir: PathBuf, mode: Mode, text: &str) -> Arc<PartyTask> {
        let (mode, cap_note) = self.cap_mode(&dir, mode);
        let mut runner = (self.inner.make)(dir.clone(), mode).await;
        let mut key = runner.start_conversation();
        let taken = |candidate: &str| {
            lock(&self.inner.tasks).contains_key(candidate)
                || self.inner.state_dir.as_deref().is_some_and(|s| task_db::get(s, candidate).ok().flatten().is_some())
        };
        if key.is_empty() || taken(&key) {
            loop {
                let candidate = format!("party-{}-{}", std::process::id(), self.inner.next.fetch_add(1, Ordering::SeqCst));
                if !taken(&candidate) {
                    key = candidate;
                    break;
                }
            }
            runner.adopt_conversation_key(self.inner.state_dir.as_deref(), &key);
        }
        let title = runner.name_from_first_message(text).unwrap_or_else(|| task_db::title_from(text));
        let meta = TaskMeta {
            title,
            status: "working".into(),
            group: "important".into(),
            last_ended: "ready for review".into(),
            updated_ms: (self.inner.clock)(),
        };
        let task = PartyTask::start(self.clone(), key.clone(), dir, mode, meta, runner, Vec::new());
        if let Some(text) = cap_note {
            task.feed.push(PartyEvent::Note { text });
        }
        let row = task.row();
        self.insert_task(key, task.clone());
        self.persist_row(&row);
        self.save_mode(&task);
        self.broadcast_board();
        task
    }

    /// Held while a task of `key` is being built, so two terminals opening or accepting it at
    /// once build one task, not two that both run.
    async fn gate(&self, key: &str) -> tokio::sync::OwnedMutexGuard<()> {
        let gate = lock(&self.inner.gates).entry(key.to_string()).or_default().clone();
        gate.lock_owned().await
    }

    /// `given`: the mode the person opens it with, if they gave one; otherwise it keeps its own.
    async fn open_task(&self, key: &str, given: Option<Mode>) -> Result<Arc<PartyTask>, &'static str> {
        let _gate = self.gate(key).await;
        self.open_task_locked(key, given).await
    }

    /// Loads or returns the live task `key`. Caller MUST hold `self.gate(key)`.
    async fn open_task_locked(&self, key: &str, given: Option<Mode>) -> Result<Arc<PartyTask>, &'static str> {
        if let Some(existing) = lock(&self.inner.tasks).get(key).cloned().filter(|t| !t.is_closed()) {
            self.follow_mode(&existing, given);
            return Ok(existing);
        }
        let state_dir = self.inner.state_dir.as_ref().ok_or(TASK_NOT_FOUND)?;
        let row = task_db::get(state_dir, key).map_err(|_| UNREADABLE)?.ok_or(TASK_NOT_FOUND)?;
        if row.group == task_db::SUGGESTED {
            return Err(SUGGESTION_FIRST);
        }
        let saved = || task_db::mode(state_dir, key).ok().flatten()?.parse().ok();
        let dir = PathBuf::from(&row.dir);
        let (mode, cap_note) = self.cap_mode(&dir, given.or_else(saved).unwrap_or(Mode::Ask));
        let mut runner = (self.inner.make)(dir.clone(), mode).await;
        runner.resume(state_dir, key);
        bring_back(state_dir, key, &mut *runner);
        if hands_out(key) {
            runner.set_explicit_name(&row.title);
        }
        let saved = runner.saved_turns();
        let was_stale = matches!(row.status.as_str(), "working" | "waiting for you");
        let last_ended = match row.status.as_str() {
            "working" | "waiting for you" | "stopped" => "stopped".into(),
            "failed" => "failed".into(),
            _ => "ready for review".into(),
        };
        let meta = TaskMeta {
            title: row.title,
            status: row.status,
            group: row.group,
            last_ended,
            updated_ms: row.updated_ms,
        };
        let task = PartyTask::start(self.clone(), key.to_string(), dir, mode, meta, runner, saved);
        if let Some(text) = cap_note {
            task.feed.push(PartyEvent::Note { text });
        }
        self.insert_task(key.to_string(), task.clone());
        self.save_mode(&task);
        if was_stale {
            self.recompute_status(&task);
        }
        Ok(task)
    }

    /// Opens the pinned `Everything` coordinator chat, creating it idle in `dir` on first open.
    async fn open_or_create_everything(&self, dir: &Path, given: Option<Mode>, create_mode: Mode) -> Result<Arc<PartyTask>, &'static str> {
        self.open_or_create(EVERYTHING_KEY, "Everything".into(), dir, given, create_mode).await
    }

    /// Opens the channel of the repo that `dir` is in, or `Everything` outside a repo. The folder names the
    /// channel, so terminals that start at once open the same one. A deleted one leaves its conversation
    /// behind, which the next one must not take up.
    async fn open_here(&self, dir: &Path, given: Option<Mode>, create_mode: Mode) -> Result<Arc<PartyTask>, &'static str> {
        let Some(root) = channel_folder(dir) else {
            return self.open_or_create_everything(dir, given, create_mode).await;
        };
        let rows = self.inner.state_dir.as_deref().map_or(Ok(Vec::new()), task_db::list).map_err(|_| UNREADABLE)?;
        let channels: Vec<&TaskRow> = rows.iter().filter(|row| is_channel(&row.key)).collect();
        let first = format!("{CHANNEL_PREFIX}{}", project_hash(&root));
        let numbered = (2..).map(|n| format!("{first}-{n}"));
        let key = channels.iter().find(|row| row.key.starts_with(&first)).map_or_else(
            || std::iter::once(first.clone()).chain(numbered).find(|key| !self.has_conversation(&root, key)).expect("an unbounded range"),
            |row| row.key.clone(),
        );
        let name = |path: Option<&Path>| path.and_then(Path::file_name).unwrap_or_default().to_string_lossy().into_owned();
        let (title, around) = (name(Some(&root)), name(root.parent()));
        let title = if channels.iter().any(|row| row.title == title) { format!("{around}/{title}") } else { title };
        self.open_or_create(&key, title, &root, given, create_mode).await
    }

    fn has_conversation(&self, dir: &Path, key: &str) -> bool {
        let Some(state_dir) = self.inner.state_dir.as_deref() else { return false };
        let path = project_sessions_dir(state_dir, dir).join(format!("{key}.json"));
        session_db::open(state_dir).is_ok_and(|db| session_db::exists(&db, &path))
    }

    /// Opens the chat `key` that hands work out, creating it idle in `dir` on first open.
    async fn open_or_create(&self, key: &str, title: String, dir: &Path, given: Option<Mode>, create_mode: Mode) -> Result<Arc<PartyTask>, &'static str> {
        let _gate = self.gate(key).await;
        match self.open_task_locked(key, given).await {
            Ok(existing) => {
                self.update_meta(&existing, |meta| {
                    if meta.group == "resolved" {
                        meta.group = "important".into();
                    }
                });
                return Ok(existing);
            }
            Err(TASK_NOT_FOUND) => {}
            Err(why) => return Err(why),
        }
        let dir_buf = dir.to_path_buf();
        let (mode, cap_note) = self.cap_mode(&dir_buf, given.unwrap_or(create_mode));
        let mut runner = (self.inner.make)(dir_buf.clone(), mode).await;
        runner.adopt_conversation_key(self.inner.state_dir.as_deref(), key);
        runner.set_explicit_name(&title);
        let meta = TaskMeta {
            title,
            status: "ready for review".into(),
            group: "important".into(),
            last_ended: "ready for review".into(),
            updated_ms: (self.inner.clock)(),
        };
        let task = PartyTask::start(self.clone(), key.into(), dir_buf, mode, meta, runner, Vec::new());
        if let Some(text) = cap_note {
            task.feed.push(PartyEvent::Note { text });
        }
        let row = task.row();
        self.insert_task(key.into(), task.clone());
        self.persist_row(&row);
        self.save_mode(&task);
        self.broadcast_board();
        Ok(task)
    }

    fn insert_task(&self, key: String, task: Arc<PartyTask>) {
        let waiters = {
            let mut tasks = lock(&self.inner.tasks);
            tasks.insert(key.clone(), task.clone());
            lock(&self.inner.parked_watchers).remove(&key).unwrap_or_default()
        };
        for tx in waiters {
            let _ = tx.send(task.clone());
        }
    }

    fn all(&self) -> Vec<Arc<PartyTask>> {
        lock(&self.inner.tasks).values().cloned().collect()
    }

    /// Evicts a resolved task with zero terminals and zero running turns from RAM.
    /// Caller MUST hold `self.gate(key)`.
    pub(super) fn evict_if_idle(&self, key: &str) {
        if self.inner.state_dir.is_none() || key == EVERYTHING_KEY {
            return;
        }
        let Some(task) = lock(&self.inner.tasks).get(key).cloned() else {
            return;
        };
        let _serial = lock(&task.status_lock);
        let mut tasks = lock(&self.inner.tasks);
        if !tasks.get(key).is_some_and(|cur| Arc::ptr_eq(cur, &task)) {
            return;
        }
        if task.feed.terminals() == 0
            && task.working.load(Ordering::SeqCst) == 0
            && lock(&task.meta).group == "resolved"
        {
            task.close();
            tasks.remove(key);
        }
    }

    /// Prunes resolved tasks older than the configured TTL (`KAEL_PARTY_RESOLVED_DAYS`, default
    /// 14 days; `0` disables pruning), keeping `Everything` and tasks with open terminals.
    pub async fn prune_old_resolved(&self) -> Vec<String> {
        self.prune_old_resolved_with_ttl(resolved_ttl_ms()).await
    }

    async fn prune_old_resolved_with_ttl(&self, ttl_ms: Option<u64>) -> Vec<String> {
        let Some(ttl) = ttl_ms else {
            return Vec::new();
        };
        let Some(state_dir) = &self.inner.state_dir else {
            return Vec::new();
        };
        let cutoff = (self.inner.clock)().saturating_sub(ttl);
        let Ok(candidates) = task_db::stale_resolved_keys(state_dir, cutoff) else {
            return Vec::new();
        };
        let mut deleted = Vec::new();
        for key in candidates {
            if key == EVERYTHING_KEY {
                continue;
            }
            let _gate = self.gate(&key).await;
            let mem = lock(&self.inner.tasks).get(&key).cloned();
            if let Some(task) = mem {
                let _serial = lock(&task.status_lock);
                let idle_and_stale = {
                    let meta = lock(&task.meta);
                    task.feed.terminals() == 0
                        && task.working.load(Ordering::SeqCst) == 0
                        && meta.group == "resolved"
                        && meta.updated_ms < cutoff
                };
                if !idle_and_stale {
                    continue;
                }
                if !matches!(task_db::delete_if_resolved_before(state_dir, &key, cutoff), Ok(true)) {
                    continue;
                }
                task.close();
                lock(&self.inner.tasks).remove(&key);
                drop(_serial);
                self.stop_workers(&key);
                deleted.push(key);
            } else if matches!(task_db::delete_if_resolved_before(state_dir, &key, cutoff), Ok(true)) {
                self.stop_workers(&key);
                deleted.push(key);
            }
        }
        if !deleted.is_empty() {
            self.broadcast_board();
        }
        deleted
    }
}

/// The repo whose channel `dir` opens; `None` outside a repo. A home folder kept in git is no project.
fn channel_folder(dir: &Path) -> Option<PathBuf> {
    let root = project_folders::checkout(&project_folders::real(dir))?.to_path_buf();
    let home = std::env::var_os("HOME").map(|home| project_folders::real(Path::new(&home)));
    (root.parent().is_some() && Some(&root) != home.as_ref()).then_some(root)
}

/// Every task is in the channel of the nearest folder around its own, if that has one.
fn put_in_channels(tasks: &mut [BoardTask]) {
    let channels: Vec<(PathBuf, String)> = tasks.iter().filter(|task| is_channel(&task.task)).map(|task| (PathBuf::from(&task.dir), task.task.clone())).collect();
    for task in tasks.iter_mut().filter(|task| !hands_out(&task.task)) {
        let around = channels.iter().filter(|(dir, _)| Path::new(&task.dir).starts_with(dir));
        task.channel = around.max_by_key(|(dir, _)| dir.components().count()).map(|(_, key)| key.clone());
    }
}

fn board_task_from_row(row: TaskRow) -> BoardTask {
    BoardTask {
        task: row.key,
        title: row.title,
        dir: row.dir,
        status: row.status,
        group: row.group,
        updated_ms: row.updated_ms,
        prompt: None,
        summary: None,
        question: None,
        todos: Vec::new(),
        workers: Vec::new(),
        grill: None,
        channel: None,
    }
}

/// Most characters of a line that a chat shows of a task that it started.
const REPORT_CHARS: usize = 600;

fn not_open_text(why: &task_db::NotOpen) -> &'static str {
    match why {
        task_db::NotOpen::Accepted => "already accepted",
        task_db::NotOpen::Dismissed => "already dismissed",
        task_db::NotOpen::NotASuggestion => "not a suggestion",
        task_db::NotOpen::Missing => "task not found",
    }
}

const SUGGESTION_FIRST: &str = "accept or dismiss the suggestion first";
const TASK_NOT_FOUND: &str = "task not found";
const UNREADABLE: &str = "could not read the board";

impl PartyDoor for PartyHost {
    fn start(&self) {
        if (self.inner.config_dir.is_none() && self.inner.state_dir.is_none()) || self.inner.watching.swap(true, Ordering::SeqCst) {
            return;
        }
        self.settle_rows();
        self.look_at_schedules();
        let host = self.clone();
        tokio::spawn(async move {
            host.prune_old_resolved().await;
            let mut every = tokio::time::interval(host.inner.schedule_every);
            let mut last_prune = tokio::time::Instant::now();
            every.tick().await;
            loop {
                every.tick().await;
                host.settle_rows();
                host.look_at_schedules();
                if host.inner.state_dir.is_some() && last_prune.elapsed() >= Duration::from_secs(3600) {
                    last_prune = tokio::time::Instant::now();
                    host.prune_old_resolved().await;
                }
            }
        });
    }

    fn keeps_alive(&self) -> bool {
        self.inner.schedules.load(Ordering::SeqCst) > 0
    }

    fn serve(&self, dir: PathBuf, task: Option<String>, hello: PartyHello, read: PartyRead, write: PartyWrite) -> BoxFut<'static, ()> {
        let host = self.clone();
        Box::pin(async move { host.serve_terminal(dir, task, hello, read, write).await })
    }

    fn busy(&self) -> usize {
        self.all()
            .iter()
            .filter(|t| {
                let meta = lock(&t.meta);
                meta.status == "working" || t.working.load(Ordering::SeqCst) > 0 || (meta.group != "resolved" && t.workers_active.load(Ordering::SeqCst))
            })
            .count()
    }

    fn at_work(&self) -> usize {
        self.all().iter().filter(|t| t.workers_active.load(Ordering::SeqCst) || (t.working.load(Ordering::SeqCst) > 0 && t.questions.open_count() == 0)).count()
    }

    fn waiting(&self) -> usize {
        self.all()
            .iter()
            .filter(|t| {
                let meta = lock(&t.meta);
                meta.group != "resolved" && (meta.status == "waiting for you" || t.questions.open_count() > 0)
            })
            .count()
    }

    fn close_watchers(&self, why: &'static str) -> BoxFut<'static, ()> {
        let host = self.clone();
        Box::pin(async move { host.close_web_watchers(why).await })
    }

    fn control(&self, conversation: &str, dir: &Path) -> Option<Arc<dyn kael_orchestration::application::ports::PartyControl>> {
        if !control::owns_conversation(self, conversation, dir) {
            return None;
        }
        Some(Arc::new(control::PartyTaskControl::new(self.clone(), conversation.to_string(), dir.to_path_buf())))
    }
}

async fn recv_live(active: &mut Option<(Arc<PartyTask>, mpsc::UnboundedReceiver<Numbered>)>) -> Option<Numbered> {
    match active.as_mut() {
        Some((_, rx)) => rx.recv().await,
        None => std::future::pending().await,
    }
}

impl PartyHost {
    async fn detach(&self, active: &mut Option<(Arc<PartyTask>, mpsc::UnboundedReceiver<Numbered>)>) {
        self.detach_except(active, None).await;
    }

    async fn detach_except(&self, active: &mut Option<(Arc<PartyTask>, mpsc::UnboundedReceiver<Numbered>)>, keep_key: Option<&str>) {
        if active.as_ref().is_some_and(|(prev, _)| keep_key == Some(prev.key.as_str())) {
            return;
        }
        if let Some((prev, rx)) = active.take() {
            drop(rx);
            prev.feed.push(PartyEvent::Terminals { count: prev.feed.terminals() });
            let _gate = self.gate(&prev.key).await;
            self.evict_if_idle(&prev.key);
        }
    }

    async fn attach_task(
        &self,
        mut task: Arc<PartyTask>,
        after: u64,
        ack: Option<(String, Option<u64>)>,
        given: Option<Mode>,
        active: &mut Option<(Arc<PartyTask>, mpsc::UnboundedReceiver<Numbered>)>,
        write: &mut PartyWrite,
    ) -> Result<bool, &'static str> {
        self.detach_except(active, Some(&task.key)).await;
        let mut joined = {
            let _gate = self.gate(&task.key).await;
            let still_live = lock(&self.inner.tasks)
                .get(&task.key)
                .is_some_and(|cur| Arc::ptr_eq(cur, &task))
                && !task.is_closed();
            if !still_live {
                task = self.open_task_locked(&task.key, given).await?;
            }
            let joined = task.feed.join(after);
            if let Some((prev, rx)) = active.take() {
                drop(rx);
                if prev.key != task.key {
                    prev.feed.push(PartyEvent::Terminals { count: prev.feed.terminals() });
                }
            }
            joined
        };
        let send_failed = async {
            if let Some((id, ack_n)) = ack {
                let n = ack_n.unwrap_or(joined.last);
                if send(write, &PartyLine::Ack { id, n }).await.is_err() {
                    return true;
                }
            }
            if send(write, &task.joined_line(joined.first, joined.last)).await.is_err() {
                return true;
            }
            for missed in std::mem::take(&mut joined.missed) {
                if send(write, &PartyLine::Event(missed)).await.is_err() {
                    return true;
                }
            }
            false
        }
        .await;
        if send_failed {
            drop(joined.live);
            task.feed.push(PartyEvent::Terminals { count: task.feed.terminals() });
            let _gate = self.gate(&task.key).await;
            self.evict_if_idle(&task.key);
            return Ok(false);
        }
        task.feed.push(PartyEvent::Terminals { count: task.feed.terminals() });
        if hands_out(&task.key) {
            self.tell_reports();
        }
        if let Some(state_dir) = self.inner.state_dir.as_deref() {
            let _ = task_db::set_due(state_dir, &task.key, None, "");
        }
        *active = Some((task, joined.live));
        Ok(true)
    }

    async fn attach_or_refuse(
        &self,
        task: Arc<PartyTask>,
        ack: (String, Option<u64>),
        given: Option<Mode>,
        active: &mut Option<(Arc<PartyTask>, mpsc::UnboundedReceiver<Numbered>)>,
        write: &mut PartyWrite,
    ) -> bool {
        let ack_id = ack.0.clone();
        match self.attach_task(task, 0, Some(ack), given, active, write).await {
            Ok(ok) => ok,
            Err(why) => send(write, &PartyLine::Refused { id: ack_id, why: why.into() }).await.is_ok(),
        }
    }

    async fn serve_terminal(&self, dir: PathBuf, asked: Option<String>, hello: PartyHello, read: PartyRead, mut write: PartyWrite) {
        let mut explicit: Option<Mode> = hello.mode.parse().ok();
        let mut new_task_mode: Mode = explicit.or_else(|| hello.default_mode.parse().ok()).unwrap_or(Mode::Ask);
        let after = if hello.epoch.is_empty() || hello.epoch == self.inner.epoch { hello.after } else { 0 };
        let mut board_rx = self.inner.board_tx.subscribe();
        let mut active: Option<(Arc<PartyTask>, mpsc::UnboundedReceiver<Numbered>)> = None;

        let ok = if let Some(key) = asked {
            let opened = if key == HERE {
                self.open_here(&dir, explicit, new_task_mode).await
            } else if key == EVERYTHING_KEY {
                self.open_or_create_everything(&dir, explicit, new_task_mode).await
            } else {
                self.open_task(&key, explicit).await
            };
            let attached = match opened {
                Ok(task) => self.attach_task(task, after, None, explicit, &mut active, &mut write).await,
                Err(why) => Err(why),
            };
            match attached {
                Ok(ok) => ok,
                Err(why) => {
                    let empty = PartyLine::Joined {
                        task: String::new(),
                        dir: dir.display().to_string(),
                        mode: new_task_mode.name().into(),
                        first: 0,
                        last: 0,
                        terminals: 0,
                        epoch: self.inner.epoch.clone(),
                    };
                    let refused = PartyLine::Refused { id: String::new(), why: why.into() };
                    send(&mut write, &empty).await.is_ok() && (why == TASK_NOT_FOUND || send(&mut write, &refused).await.is_ok())
                }
            }
        } else {
            let empty = PartyLine::Joined {
                task: String::new(),
                dir: dir.display().to_string(),
                mode: new_task_mode.name().into(),
                first: 0,
                last: 0,
                terminals: 0,
                epoch: self.inner.epoch.clone(),
            };
            send(&mut write, &empty).await.is_ok()
        };

        if ok && send(&mut write, &self.board_line()).await.is_ok() && send(&mut write, &self.schedules_line()).await.is_ok() {
            let mut lines = read.lines();
            loop {
                tokio::select! {
                    event = recv_live(&mut active) => match event {
                        Some(event) => if send(&mut write, &PartyLine::Event(event)).await.is_err() { break },
                        None => break,
                    },
                    board = board_rx.recv() => match board {
                        Ok(line) => if send(&mut write, &line).await.is_err() { break },
                        Err(broadcast::error::RecvError::Lagged(_)) => {
                            if send(&mut write, &self.board_line()).await.is_err() { break }
                        }
                        Err(broadcast::error::RecvError::Closed) => break,
                    },
                    line = lines.next_line() => match line {
                        Ok(Some(line)) => {
                            let Some(cmd) = parse_command(&line) else {
                                if let Some((id, why)) = command_refusal(&line) {
                                    if send(&mut write, &PartyLine::Refused { id, why: why.into() }).await.is_err() {
                                        break;
                                    }
                                }
                                continue;
                            };
                            if !self.handle_command(&dir, &mut explicit, &mut new_task_mode, cmd, &mut active, &mut write).await {
                                break;
                            }
                        }
                        _ => break,
                    },
                }
            }
        }
        self.detach(&mut active).await;
    }

    async fn handle_command(
        &self,
        default_dir: &Path,
        explicit: &mut Option<Mode>,
        new_task_mode: &mut Mode,
        cmd: PartyCommand,
        active: &mut Option<(Arc<PartyTask>, mpsc::UnboundedReceiver<Numbered>)>,
        write: &mut PartyWrite,
    ) -> bool {
        let mode = *new_task_mode;
        match cmd {
            PartyCommand::Send { id, text } => {
                if text.trim().is_empty() {
                    return send(write, &PartyLine::Refused { id, why: "the message is empty".into() }).await.is_ok();
                }
                if let Some(task) = active.as_ref().map(|(task, _)| task.clone()) {
                    let answer = {
                        let _gate = self.gate(&task.key).await;
                        if task.is_closed() {
                            *active = None;
                            PartyLine::Refused { id, why: TASK_NOT_FOUND.into() }
                        } else if let Some(word) = skipped_command(&text) {
                            let queues_turn = !word.is_empty() && word != "clear";
                            match task.skipped(word) {
                                Ok(n) => {
                                    if queues_turn {
                                        self.theirs(&task.key);
                                        self.update_meta(&task, |meta| {
                                            if meta.group == "resolved" {
                                                meta.group = "important".into();
                                            }
                                        });
                                    }
                                    PartyLine::Ack { id, n }
                                }
                                Err(why) => PartyLine::Refused { id, why },
                            }
                        } else if let Some(n) = task.send(text) {
                            self.theirs(&task.key);
                            self.update_meta(&task, |meta| {
                                if meta.group == "resolved" {
                                    meta.group = "important".into();
                                }
                            });
                            PartyLine::Ack { id, n }
                        } else {
                            let why = if task.is_closed() {
                                *active = None;
                                TASK_NOT_FOUND
                            } else {
                                "task is no longer running"
                            };
                            PartyLine::Refused { id, why: why.into() }
                        }
                    };
                    send(write, &answer).await.is_ok()
                } else if skipped_command(&text).is_some() {
                    send(write, &PartyLine::Refused { id, why: "no task open".into() }).await.is_ok()
                } else {
                    let task = self.create_task(default_dir.to_path_buf(), mode, &text).await;
                    let Some(n) = task.send(text) else {
                        return send(write, &PartyLine::Refused { id, why: "task failed to start".into() }).await.is_ok();
                    };
                    self.attach_or_refuse(task, (id, Some(n)), *explicit, active, write).await
                }
            }
            PartyCommand::SendTask { id, task: key, text } => {
                if text.trim().is_empty() {
                    return send(write, &PartyLine::Refused { id, why: "the message is empty".into() }).await.is_ok();
                }
                let result = {
                    let _gate = self.gate(&key).await;
                    match self.open_task_locked(&key, *explicit).await {
                        Ok(task) => match task.send(text) {
                            Some(n) => {
                                self.theirs(&task.key);
                                self.update_meta(&task, |meta| {
                                    if meta.group == "resolved" {
                                        meta.group = "important".into();
                                    }
                                });
                                Ok(n)
                            }
                            None => Err("task is no longer running"),
                        },
                        Err(why) => Err(why),
                    }
                };
                match result {
                    Ok(n) => send(write, &PartyLine::Ack { id, n }).await.is_ok(),
                    Err(why) => send(write, &PartyLine::Refused { id, why: why.into() }).await.is_ok(),
                }
            }
            PartyCommand::Stop { id } => {
                if active.as_ref().is_some_and(|(task, _)| task.is_closed()) {
                    *active = None;
                    return send(write, &PartyLine::Refused { id, why: "nothing is running".into() }).await.is_ok();
                }
                let stopped = active.as_ref().is_some_and(|(task, _)| {
                    let turn_stopped = task.stop();
                    let workers_stopped = self.stop_workers(&task.key);
                    turn_stopped || workers_stopped
                });
                let answer = if stopped {
                    let n = active.as_ref().map_or(0, |(task, _)| task.feed.last());
                    PartyLine::Ack { id, n }
                } else {
                    PartyLine::Refused { id, why: "nothing is running".into() }
                };
                send(write, &answer).await.is_ok()
            }
            PartyCommand::NewTask { id, dir, text } => {
                if text.trim().is_empty() {
                    return send(write, &PartyLine::Refused { id, why: "the message is empty".into() }).await.is_ok();
                }
                let task_dir = if dir.trim().is_empty() { default_dir.to_path_buf() } else { PathBuf::from(dir) };
                let task = self.create_task(task_dir, mode, &text).await;
                let Some(n) = task.send(text) else {
                    return send(write, &PartyLine::Refused { id, why: "task failed to start".into() }).await.is_ok();
                };
                self.attach_or_refuse(task, (id, Some(n)), *explicit, active, write).await
            }
            PartyCommand::Open { id, task: key } if key == EVERYTHING_KEY => {
                match self.open_or_create_everything(default_dir, *explicit, mode).await {
                    Ok(task) => self.attach_or_refuse(task, (id, None), *explicit, active, write).await,
                    Err(why) => send(write, &PartyLine::Refused { id, why: why.into() }).await.is_ok(),
                }
            }
            PartyCommand::Open { id, task: key } => {
                match self.open_task(&key, *explicit).await {
                    Ok(task) => self.attach_or_refuse(task, (id, None), *explicit, active, write).await,
                    Err(why) => send(write, &PartyLine::Refused { id, why: why.into() }).await.is_ok(),
                }
            }
            PartyCommand::Resolve { id, task: key } => self.update_task_group(id, &key, "resolved", true, write).await,
            PartyCommand::Reopen { id, task: key } => self.update_task_group(id, &key, "important", false, write).await,
            PartyCommand::Delete { id, task: key } => self.delete_task(id, &key, active, write).await,
            PartyCommand::Accept { id, task: key } => match self.accept(&key, mode).await {
                Ok((task, n)) => self.attach_or_refuse(task, (id, Some(n)), *explicit, active, write).await,
                Err(why) => send(write, &PartyLine::Refused { id, why }).await.is_ok(),
            },
            PartyCommand::Dismiss { id, task: key } => {
                let answer = match self.dismiss(&key) {
                    Ok(()) => PartyLine::Ack { id, n: 0 },
                    Err(why) => PartyLine::Refused { id, why },
                };
                send(write, &answer).await.is_ok()
            }
            PartyCommand::WebLink { id } => self.issue_web_link(id, write).await,
            PartyCommand::SetMode { id, task: key, mode: name } => {
                if active.as_ref().is_some_and(|(task, _)| task.is_closed()) {
                    *active = None;
                    if !key.is_empty() {
                        return send(write, &PartyLine::Refused { id, why: TASK_NOT_FOUND.into() }).await.is_ok();
                    }
                }
                let open = active.as_ref().map(|(task, _)| task.clone()).filter(|task| task.key == key);
                let answer = match (name.parse::<Mode>(), open) {
                    (Err(why), _) => PartyLine::Refused { id, why: why.to_string() },
                    (Ok(picked), _) if key.is_empty() => {
                        let (allowed, _) = self.cap_mode(default_dir, picked);
                        *explicit = None;
                        *new_task_mode = allowed;
                        PartyLine::Ack { id, n: 0 }
                    }
                    (Ok(picked), Some(task)) => {
                        let _gate = self.gate(&task.key).await;
                        if task.is_closed() {
                            *active = None;
                            PartyLine::Refused { id, why: TASK_NOT_FOUND.into() }
                        } else {
                            let (allowed, note) = self.cap_mode(&task.dir, picked);
                            let n = task.set_mode(allowed);
                            self.save_mode(&task);
                            self.sync_mode_file(&task);
                            if let Some(text) = note {
                                task.feed.push(PartyEvent::Note { text });
                            }
                            PartyLine::Ack { id, n }
                        }
                    }
                    (Ok(_), None) => PartyLine::Refused { id, why: "that task is not open here".into() },
                };
                send(write, &answer).await.is_ok()
            }
            PartyCommand::Answer { id, question, choice } => {
                if active.as_ref().is_some_and(|(task, _)| task.is_closed()) {
                    *active = None;
                    return send(write, &PartyLine::Refused { id, why: TASK_NOT_FOUND.into() }).await.is_ok();
                }
                let answer = match active.as_ref() {
                    None => PartyLine::Refused { id, why: "no task open".into() },
                    Some((task, _)) => answer_question(task, id, question, choice),
                };
                send(write, &answer).await.is_ok()
            }
            PartyCommand::AnswerTask { id, task: key, question, choice } => {
                let loaded = lock(&self.inner.tasks).get(&key).cloned().filter(|t| !t.is_closed());
                let answer = match loaded {
                    Some(task) => answer_question(&task, id, question, choice),
                    None => {
                        let exists = self.inner.state_dir.as_deref().is_some_and(|s| task_db::get(s, &key).ok().flatten().is_some());
                        PartyLine::Refused { id, why: if exists { "already answered" } else { TASK_NOT_FOUND }.into() }
                    }
                };
                send(write, &answer).await.is_ok()
            }
            PartyCommand::Rename { id, task: key, title } => {
                let explicit_title = title.as_deref().map(str::trim).filter(|t| !t.is_empty()).map(task_db::title_from);
                if let Some(new_title) = explicit_title {
                    let answer = {
                        let _gate = self.gate(&key).await;
                        let loaded = lock(&self.inner.tasks).get(&key).cloned().filter(|t| !t.is_closed());
                        if let Some(task) = loaded {
                            self.rename_task_explicit(&task, new_title.clone());
                            let _ = task.rename_tx.send(RenameOp::Explicit(new_title.clone()));
                            let n = task.feed.push(PartyEvent::Note { text: format!("renamed to: {new_title}") });
                            PartyLine::Ack { id, n }
                        } else if let Some(state_dir) = &self.inner.state_dir {
                            match task_db::get(state_dir, &key) {
                                Ok(Some(row)) if row.group == task_db::SUGGESTED => {
                                    PartyLine::Refused { id, why: SUGGESTION_FIRST.into() }
                                }
                                Ok(Some(mut row)) => {
                                    row.title = new_title;
                                    self.persist_row(&row);
                                    self.broadcast_board();
                                    PartyLine::Ack { id, n: 0 }
                                }
                                _ => PartyLine::Refused { id, why: TASK_NOT_FOUND.into() },
                            }
                        } else {
                            PartyLine::Refused { id, why: TASK_NOT_FOUND.into() }
                        }
                    };
                    return send(write, &answer).await.is_ok();
                }
                let answer = {
                    let _gate = self.gate(&key).await;
                    match self.open_task_locked(&key, None).await {
                        Ok(task) => {
                            let expected_gen = task.rename_gen.load(Ordering::SeqCst);
                            let _ = task.rename_tx.send(RenameOp::Generate(expected_gen));
                            let n = task.feed.push(PartyEvent::Note { text: "Asking for a new name…".into() });
                            PartyLine::Ack { id, n }
                        }
                        Err(why) => PartyLine::Refused { id, why: why.into() },
                    }
                };
                send(write, &answer).await.is_ok()
            }
        }
    }

    async fn update_task_group(
        &self,
        id: String,
        key: &str,
        group: &str,
        resolve: bool,
        write: &mut PartyWrite,
    ) -> bool {
        let _gate = self.gate(key).await;
        if self.suggested(key) {
            let answer = if resolve {
                match self.dismiss(key) {
                    Ok(()) => PartyLine::Ack { id, n: 0 },
                    Err(why) => PartyLine::Refused { id, why },
                }
            } else {
                PartyLine::Refused { id, why: SUGGESTION_FIRST.into() }
            };
            return send(write, &answer).await.is_ok();
        }
        let mem = lock(&self.inner.tasks).get(key).cloned();
        if let Some(task) = mem {
            let next_group = if resolve { "resolved" } else { group };
            if resolve {
                task.stop();
                self.stop_workers(&task.key);
                for qid in task.questions.abandon_all() {
                    task.feed.push(PartyEvent::QuestionWithdrawn { id: qid });
                }
            }
            self.update_meta(&task, |meta| {
                meta.group = next_group.into();
            });
            let n = task.feed.last();
            if resolve && task.feed.terminals() == 0 {
                self.evict_if_idle(key);
            }
            return send(write, &PartyLine::Ack { id, n }).await.is_ok();
        }
        if let Some(state_dir) = &self.inner.state_dir {
            if let Ok(Some(mut row)) = task_db::get(state_dir, key) {
                if resolve {
                    self.theirs(key);
                    self.stop_workers(key);
                }
                row.status = if resolve { "resolved".into() } else { "ready for review".into() };
                row.group = group.into();
                row.updated_ms = (self.inner.clock)();
                self.persist_row(&row);
                self.broadcast_board();
                return send(write, &PartyLine::Ack { id, n: 0 }).await.is_ok();
            }
        }
        send(write, &PartyLine::Refused { id, why: "task not found".into() }).await.is_ok()
    }

    async fn delete_task(
        &self,
        id: String,
        key: &str,
        active: &mut Option<(Arc<PartyTask>, mpsc::UnboundedReceiver<Numbered>)>,
        write: &mut PartyWrite,
    ) -> bool {
        if key == EVERYTHING_KEY {
            return send(write, &PartyLine::Refused { id, why: "cannot delete Everything".into() }).await.is_ok();
        }
        let _gate = self.gate(key).await;
        if self.suggested(key) {
            return send(write, &PartyLine::Refused { id, why: SUGGESTION_FIRST.into() }).await.is_ok();
        }
        let mem = lock(&self.inner.tasks).get(key).cloned();
        let closed_task = if let Some(task) = mem {
            if lock(&task.meta).group != "resolved" {
                return send(write, &PartyLine::Refused { id, why: "resolve the task first before deleting it".into() }).await.is_ok();
            }
            Some(task)
        } else if let Some(state_dir) = &self.inner.state_dir {
            match task_db::get(state_dir, key) {
                Ok(Some(row)) if row.group == task_db::SUGGESTED => {
                    return send(write, &PartyLine::Refused { id, why: SUGGESTION_FIRST.into() }).await.is_ok();
                }
                Ok(Some(row)) if row.group != "resolved" => {
                    return send(write, &PartyLine::Refused { id, why: "resolve the task first before deleting it".into() }).await.is_ok();
                }
                Ok(Some(_)) => None,
                _ => {
                    return send(write, &PartyLine::Refused { id, why: TASK_NOT_FOUND.into() }).await.is_ok();
                }
            }
        } else {
            return send(write, &PartyLine::Refused { id, why: TASK_NOT_FOUND.into() }).await.is_ok();
        };
        if let Some(task) = closed_task {
            enum DeleteOutcome {
                Deleted,
                NotResolved,
                DbError,
            }
            let outcome = {
                let _serial = lock(&task.status_lock);
                if lock(&task.meta).group != "resolved" {
                    DeleteOutcome::NotResolved
                } else if self
                    .inner
                    .state_dir
                    .as_deref()
                    .is_none_or(|state_dir| task_db::delete(state_dir, key).is_ok())
                {
                    task.close();
                    lock(&self.inner.tasks).remove(key);
                    DeleteOutcome::Deleted
                } else {
                    DeleteOutcome::DbError
                }
            };
            match outcome {
                DeleteOutcome::NotResolved => {
                    return send(write, &PartyLine::Refused { id, why: "resolve the task first before deleting it".into() }).await.is_ok();
                }
                DeleteOutcome::DbError => {
                    return send(write, &PartyLine::Refused { id, why: UNREADABLE.into() }).await.is_ok();
                }
                DeleteOutcome::Deleted => {}
            }
            self.stop_workers(key);
            task.stop();
            for qid in task.questions.abandon_all() {
                task.feed.push(PartyEvent::QuestionWithdrawn { id: qid });
            }
            if active.as_ref().is_some_and(|(t, _)| t.key == key) {
                if let Some((prev, rx)) = active.take() {
                    drop(rx);
                    prev.feed.push(PartyEvent::Terminals { count: prev.feed.terminals() });
                }
            }
        } else {
            if let Some(state_dir) = &self.inner.state_dir {
                if task_db::delete(state_dir, key).is_err() {
                    return send(write, &PartyLine::Refused { id, why: UNREADABLE.into() }).await.is_ok();
                }
            }
            self.stop_workers(key);
            if active.as_ref().is_some_and(|(t, _)| t.key == key) {
                if let Some((prev, rx)) = active.take() {
                    drop(rx);
                    prev.feed.push(PartyEvent::Terminals { count: prev.feed.terminals() });
                }
            }
        }
        self.broadcast_board();
        send(write, &PartyLine::Ack { id, n: 0 }).await.is_ok()
    }
}

fn answer_question(task: &PartyTask, id: String, question: String, choice: String) -> PartyLine {
    if lock(&task.meta).group == "resolved" {
        return PartyLine::Refused { id, why: "task is resolved".into() };
    }
    match task.questions.answer_quiet(&question, &choice) {
        Err(AnswerError::InvalidChoice) => PartyLine::Refused { id, why: "invalid choice".into() },
        Err(AnswerError::AlreadyAnswered) => PartyLine::Refused { id, why: "already answered".into() },
        Ok(sender) => {
            if sender.send(choice.clone()).is_err() {
                task.questions.notify_change();
                PartyLine::Refused { id, why: "already answered".into() }
            } else {
                let n = task.feed.push(PartyEvent::Answered {
                    id: question,
                    choice,
                    by: "terminal".into(),
                });
                task.questions.notify_change();
                PartyLine::Ack { id, n }
            }
        }
    }
}

async fn send(write: &mut PartyWrite, line: &PartyLine) -> std::io::Result<()> {
    let mut text = write_line(line);
    text.push('\n');
    write.write_all(text.as_bytes()).await?;
    write.flush().await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    use kael_approval::domain::always_plan::{Always, Offer};
    use kael_backend::{Decision, Event, PermissionRequest};
    use serde_json::Value;
    use tokio::io::BufReader;
    use tokio::net::{TcpListener, TcpStream};

    use crate::domain::party_event::Numbered;
    use crate::infrastructure::party_wire::{parse_line, write_command};

    struct Pieces {
        gap: Duration,
        runs: Arc<AtomicUsize>,
    }

    impl TurnRunner for Pieces {
        fn run<'a>(&'a mut self, prompt: &'a str, ui: &'a mut dyn Ui, cancel: &'a Cancel) -> BoxFut<'a, (TurnStatus, String)> {
            Box::pin(async move {
                self.runs.fetch_add(1, Ordering::SeqCst);
                if prompt == "boom" {
                    panic!("the provider died");
                }
                let answer = format!("You said: {prompt}.");
                let pieces: Vec<String> = answer.split_inclusive(' ').map(String::from).collect();
                for piece in pieces {
                    tokio::select! {
                        _ = tokio::time::sleep(self.gap) => {}
                        _ = cancel.cancelled() => return (TurnStatus::Cancelled, "Stopped.".into()),
                    }
                    ui.event(&Event::TextDelta(piece));
                }
                ui.event(&Event::Text(answer.clone()));
                (TurnStatus::Answered, answer)
            })
        }
    }

    struct Daemon {
        host: PartyHost,
        port: u16,
        runs: Arc<AtomicUsize>,
    }

    async fn serve_host(host: PartyHost) -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let (read, write) = stream.into_split();
                tokio::spawn(host.serve(PathBuf::from("/repo"), None, PartyHello { after: 0, mode: "auto".into(), ..Default::default() }, BufReader::new(read), write));
            }
        });
        port
    }

    fn made_runner(gap: Duration, runs: Arc<AtomicUsize>) -> MakeRunner {
        Arc::new(move |_, _| {
            let runs = runs.clone();
            Box::pin(async move { Box::new(Pieces { gap, runs }) as Box<dyn TurnRunner> })
        })
    }

    async fn daemon(gap: Duration) -> Daemon {
        let runs = Arc::new(AtomicUsize::new(0));
        let make = made_runner(gap, runs.clone());
        let clock = Arc::new(AtomicU64::new(1_000));
        let host = PartyHost::new(make, Arc::new(move || clock.fetch_add(1, Ordering::SeqCst)));
        let port = serve_host(host.clone()).await;
        Daemon { host, port, runs }
    }

    /// A runner whose turn asks for one tool approval and says what it got.
    struct Asker {
        runs: Arc<AtomicUsize>,
    }

    impl TurnRunner for Asker {
        fn run<'a>(&'a mut self, prompt: &'a str, ui: &'a mut dyn Ui, _cancel: &'a Cancel) -> BoxFut<'a, (TurnStatus, String)> {
            let runs = self.runs.clone();
            Box::pin(async move {
                runs.fetch_add(1, Ordering::SeqCst);
                if prompt != "ask" {
                    let answer = format!("You said: {prompt}.");
                    ui.event(&Event::Text(answer.clone()));
                    return (TurnStatus::Answered, answer);
                }
                let req = PermissionRequest { id: "cli-1".into(), tool: "Bash".into(), summary: "rm -rf x".into(), input: Default::default(), blocked_path: None };
                let offer: Offer = Ok(Always { rules: vec!["Bash(rm:*)".into()], folder: None });
                let said = match ui.ask_permission(&req, &offer).await {
                    Some(Decision::Allow) => "allowed".to_string(),
                    Some(Decision::AllowAlways) => "allowed always".to_string(),
                    Some(Decision::Deny { reason }) => format!("denied: {reason}"),
                    None => "stopped".to_string(),
                };
                ui.event(&Event::Text(said.clone()));
                (TurnStatus::Answered, said)
            })
        }
    }

    async fn daemon_asking() -> Daemon {
        let runs = Arc::new(AtomicUsize::new(0));
        let made = runs.clone();
        let make: MakeRunner = Arc::new(move |_, _| {
            let runs = made.clone();
            Box::pin(async move { Box::new(Asker { runs }) as Box<dyn TurnRunner> })
        });
        let clock = Arc::new(AtomicU64::new(1_000));
        let host = PartyHost::new(make, Arc::new(move || clock.fetch_add(1, Ordering::SeqCst)));
        let port = serve_host(host.clone()).await;
        Daemon { host, port, runs }
    }

    struct Terminal {
        write: tokio::net::tcp::OwnedWriteHalf,
        lines: tokio::io::Lines<BufReader<tokio::net::tcp::OwnedReadHalf>>,
        seen: Vec<PartyLine>,
    }

    impl Terminal {
        async fn open(port: u16) -> Self {
            let (read, write) = TcpStream::connect(("127.0.0.1", port)).await.unwrap().into_split();
            let mut terminal = Self { write, lines: BufReader::new(read).lines(), seen: Vec::new() };
            terminal.next().await;
            terminal.next().await;
            terminal
        }

        async fn send(&mut self, command: &PartyCommand) {
            self.write.write_all(format!("{}\n", write_command(command)).as_bytes()).await.unwrap();
        }

        async fn next(&mut self) -> PartyLine {
            let text = tokio::time::timeout(Duration::from_secs(5), self.lines.next_line()).await.expect("a line in time").unwrap().expect("the daemon stays");
            let line = parse_line(&text).unwrap_or_else(|| panic!("not a party line: {text}"));
            self.seen.push(line.clone());
            line
        }

        async fn wait_joined(&mut self) -> String {
            loop {
                if let PartyLine::Joined { task, .. } = self.next().await {
                    if !task.is_empty() {
                        return task;
                    }
                }
            }
        }

        async fn until_turn_ended(&mut self, turn: u64) {
            let ended = |line: &PartyLine| matches!(line, PartyLine::Event(Numbered { event: PartyEvent::TurnEnded { turn: t, .. }, .. }) if *t == turn);
            if self.seen.iter().any(ended) {
                return;
            }
            loop {
                let line = self.next().await;
                if ended(&line) {
                    return;
                }
            }
        }

        async fn until_board(&mut self, check: impl Fn(&[BoardTask]) -> bool) -> Vec<BoardTask> {
            for line in self.seen.iter().rev() {
                if let PartyLine::Board { tasks } = line {
                    if check(tasks) {
                        return tasks.clone();
                    }
                }
            }
            loop {
                if let PartyLine::Board { tasks } = self.next().await {
                    if check(&tasks) {
                        return tasks;
                    }
                }
            }
        }

        /// Waits until the terminal has seen the question `id`, from its history or live.
        async fn until_question(&mut self, id: &str) {
            let asked = |line: &PartyLine| matches!(line, PartyLine::Event(e) if matches!(&e.event, PartyEvent::Question { id: q, .. } if q.as_str() == id));
            if self.seen.iter().any(asked) {
                return;
            }
            loop {
                let line = self.next().await;
                if asked(&line) {
                    return;
                }
            }
        }

        async fn until_refused(&mut self, id: &str) -> String {
            loop {
                if let PartyLine::Refused { id: got, why } = self.next().await {
                    if got == id {
                        return why;
                    }
                }
            }
        }

        /// Without terminal counts: they differ by when each joined.
        fn events(&self) -> Vec<Numbered> {
            self.seen.iter().filter_map(|l| match l { PartyLine::Event(e) if !matches!(e.event, PartyEvent::Terminals { .. }) => Some(e.clone()), _ => None }).collect()
        }

        fn drawn(&self) -> String {
            let mut answers: Vec<(u64, String)> = Vec::new();
            for e in self.events() {
                match e.event {
                    PartyEvent::TextDelta { answer, text } => match answers.iter_mut().find(|(a, _)| *a == answer) {
                        Some((_, drawn)) => drawn.push_str(&text),
                        None => answers.push((answer, text)),
                    },
                    PartyEvent::Text { answer, text } => match answers.iter_mut().find(|(a, _)| *a == answer) {
                        Some((_, drawn)) => *drawn = text,
                        None => answers.push((answer, text)),
                    },
                    _ => {}
                }
            }
            answers.into_iter().map(|(_, t)| t).collect::<Vec<_>>().join("\n")
        }
    }

    #[tokio::test]
    async fn two_terminals_get_one_turn_with_the_same_events_and_the_same_numbers() {
        let d = daemon(Duration::from_millis(20)).await;
        let (mut a, mut b) = (Terminal::open(d.port).await, Terminal::open(d.port).await);
        a.send(&PartyCommand::Send { id: "c1".into(), text: "hello there".into() }).await;
        let key = a.wait_joined().await;
        b.send(&PartyCommand::Open { id: "o1".into(), task: key }).await;
        b.wait_joined().await;
        a.until_turn_ended(1).await;
        b.until_turn_ended(1).await;
        assert!(a.seen.iter().any(|l| matches!(l, PartyLine::Ack { id, .. } if id == "c1")), "the sender got its ack");
        assert!(!b.seen.iter().any(|l| matches!(l, PartyLine::Ack { id, .. } if id == "c1")), "an ack goes to the sender only");
        assert_eq!(a.events(), b.events(), "the same events, numbers and times");
        let numbers: Vec<u64> = a.events().iter().map(|e| e.n).collect();
        assert!(numbers.windows(2).all(|w| w[0] < w[1]), "in number order: {numbers:?}");
        assert!(a.events().iter().filter(|e| matches!(e.event, PartyEvent::TextDelta { .. })).count() >= 3, "it streamed in pieces");
        assert_eq!(a.drawn(), "You said: hello there.");
        assert_eq!(b.drawn(), a.drawn());
    }

    #[tokio::test]
    async fn a_terminal_that_joins_halfway_ends_with_the_same_text_nothing_missing_nothing_twice() {
        let d = daemon(Duration::from_millis(30)).await;
        let mut a = Terminal::open(d.port).await;
        a.send(&PartyCommand::Send { id: "c1".into(), text: "one two three four five six".into() }).await;
        let key = a.wait_joined().await;
        loop {
            if let PartyLine::Event(Numbered { event: PartyEvent::TextDelta { .. }, .. }) = a.next().await {
                break;
            }
        }
        let mut late = Terminal::open(d.port).await;
        late.send(&PartyCommand::Open { id: "o1".into(), task: key }).await;
        late.wait_joined().await;
        a.until_turn_ended(1).await;
        late.until_turn_ended(1).await;
        let numbers: Vec<u64> = late.events().iter().map(|e| e.n).collect();
        let mut unique = numbers.clone();
        unique.dedup();
        assert_eq!(numbers, unique, "no event twice");
        assert!(numbers.windows(2).all(|w| w[0] < w[1]), "in order: {numbers:?}");
        assert_eq!(late.drawn(), a.drawn(), "the late terminal ends with the same text");
        assert_eq!(late.drawn(), "You said: one two three four five six.");
    }

    #[tokio::test]
    async fn closing_a_terminal_mid_answer_stops_nothing_and_the_other_gets_to_the_end() {
        let d = daemon(Duration::from_millis(30)).await;
        let (mut a, mut b) = (Terminal::open(d.port).await, Terminal::open(d.port).await);
        a.send(&PartyCommand::Send { id: "c1".into(), text: "keep going without me".into() }).await;
        let key = a.wait_joined().await;
        b.send(&PartyCommand::Open { id: "o1".into(), task: key }).await;
        b.wait_joined().await;
        loop {
            if let PartyLine::Event(Numbered { event: PartyEvent::TextDelta { .. }, .. }) = a.next().await {
                break;
            }
        }
        drop(a);
        b.until_turn_ended(1).await;
        assert_eq!(b.drawn(), "You said: keep going without me.");
        assert!(b.events().iter().any(|e| matches!(&e.event, PartyEvent::TurnEnded { status, .. } if status == "answered")));
    }

    #[tokio::test]
    async fn messages_from_two_terminals_run_one_turn_at_a_time_in_the_order_they_arrived() {
        let d = daemon(Duration::from_millis(5)).await;
        let (mut a, mut b) = (Terminal::open(d.port).await, Terminal::open(d.port).await);
        a.send(&PartyCommand::Send { id: "a1".into(), text: "first".into() }).await;
        let key = a.wait_joined().await;
        b.send(&PartyCommand::Open { id: "o1".into(), task: key }).await;
        b.wait_joined().await;
        b.send(&PartyCommand::Send { id: "b1".into(), text: "second".into() }).await;
        a.until_turn_ended(2).await;
        let order: Vec<String> = a.events().into_iter().filter_map(|e| match e.event {
            PartyEvent::User { text } => Some(format!("user:{text}")),
            PartyEvent::TurnStarted { turn } => Some(format!("start:{turn}")),
            PartyEvent::TurnEnded { turn, .. } => Some(format!("end:{turn}")),
            _ => None,
        }).collect();
        let at = |what: &str| order.iter().position(|o| o == what).unwrap_or_else(|| panic!("no {what} in {order:?}"));
        assert!(at("user:first") < at("user:second"), "messages in the order they arrived: {order:?}");
        assert!(at("user:first") < at("start:1") && at("start:1") < at("end:1") && at("end:1") < at("start:2") && at("start:2") < at("end:2"), "one turn at a time: {order:?}");
        assert_eq!(a.drawn(), "You said: first.\nYou said: second.");
        assert_eq!(d.runs.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn stop_ends_the_running_turn_and_the_queued_one_and_nothing_running_is_refused() {
        let d = daemon(Duration::from_millis(50)).await;
        let mut a = Terminal::open(d.port).await;
        a.send(&PartyCommand::Send { id: "c1".into(), text: "a long one with many many words".into() }).await;
        a.wait_joined().await;
        a.send(&PartyCommand::Send { id: "c2".into(), text: "queued".into() }).await;
        loop {
            if let PartyLine::Event(Numbered { event: PartyEvent::TextDelta { .. }, .. }) = a.next().await {
                break;
            }
        }
        a.send(&PartyCommand::Stop { id: "s1".into() }).await;
        a.until_turn_ended(1).await;
        let ended = a.events().into_iter().find_map(|e| match e.event { PartyEvent::TurnEnded { status, .. } => Some(status), _ => None });
        assert_eq!(ended.as_deref(), Some("cancelled"));
        loop {
            if let PartyLine::Event(Numbered { event: PartyEvent::Note { text }, .. }) = a.next().await {
                assert_eq!(text, "Stopped before it started.");
                break;
            }
        }
        assert_eq!(d.runs.load(Ordering::SeqCst), 1, "the queued message never ran");
        for _ in 0..100 {
            if PartyDoor::busy(&d.host) == 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(PartyDoor::busy(&d.host), 0, "nothing keeps the daemon up any more");
        a.send(&PartyCommand::Stop { id: "s2".into() }).await;
        loop {
            if let PartyLine::Refused { id, why } = a.next().await {
                assert_eq!((id.as_str(), why.as_str()), ("s2", "nothing is running"));
                break;
            }
        }
    }

    #[tokio::test]
    async fn a_panicking_turn_is_counted_back_and_does_not_wedge_the_task() {
        let d = daemon(Duration::from_millis(5)).await;
        let mut a = Terminal::open(d.port).await;
        a.send(&PartyCommand::Send { id: "c1".into(), text: "boom".into() }).await;
        loop {
            if let PartyLine::Event(Numbered { event: PartyEvent::TurnStarted { .. }, .. }) = a.next().await {
                break;
            }
        }
        for _ in 0..100 {
            if PartyDoor::busy(&d.host) == 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(PartyDoor::busy(&d.host), 0, "the panicked turn no longer keeps the daemon up");
        a.send(&PartyCommand::Stop { id: "s1".into() }).await;
        loop {
            if let PartyLine::Refused { id, why } = a.next().await {
                assert_eq!((id.as_str(), why.as_str()), ("s1", "nothing is running"));
                break;
            }
        }
    }

    #[tokio::test]
    async fn the_host_is_busy_while_a_turn_runs_and_an_empty_message_is_refused() {
        let d = daemon(Duration::from_millis(40)).await;
        let mut a = Terminal::open(d.port).await;
        a.send(&PartyCommand::Send { id: "e".into(), text: "   ".into() }).await;
        loop {
            match a.next().await {
                PartyLine::Refused { id, why } => {
                    assert_eq!((id.as_str(), why.as_str()), ("e", "the message is empty"));
                    break;
                }
                PartyLine::Ack { .. } => panic!("an empty message was accepted"),
                _ => {}
            }
        }
        a.send(&PartyCommand::Send { id: "c1".into(), text: "work".into() }).await;
        while !matches!(a.next().await, PartyLine::Ack { .. }) {}
        assert_eq!(PartyDoor::busy(&d.host), 1);
        a.until_turn_ended(1).await;
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert_eq!(PartyDoor::busy(&d.host), 0);
    }

    #[tokio::test]
    async fn a_mode_set_on_a_task_reaches_its_running_turn_every_terminal_and_whoever_joins_later() {
        /// Says the mode it runs in when it hears of a new one.
        struct Follower(Mode, Option<latest::Receiver<Mode>>);
        impl TurnRunner for Follower {
            fn run<'a>(&'a mut self, _: &'a str, ui: &'a mut dyn Ui, _: &'a Cancel) -> BoxFut<'a, (TurnStatus, String)> {
                Box::pin(async move {
                    let mut news = self.1.take().unwrap();
                    ui.note("running");
                    news.changed().await.unwrap();
                    let said = format!("{} then {}", self.0, *news.borrow());
                    ui.event(&Event::Text(said.clone()));
                    (TurnStatus::Answered, said)
                })
            }
            fn set_mode(&mut self, mode: Mode) {
                self.0 = mode;
            }
            fn follow_mode(&mut self, news: Option<latest::Receiver<Mode>>) {
                self.1 = news;
            }
        }
        let make: MakeRunner = Arc::new(|_, mode| Box::pin(async move { Box::new(Follower(mode, None)) as Box<dyn TurnRunner> }));
        let port = serve_host(PartyHost::new(make, Arc::new(|| 1))).await;
        let mut a = Terminal::open(port).await;
        a.send(&PartyCommand::SetMode { id: "m0".into(), task: String::new(), mode: "ask".into() }).await;
        while !matches!(a.next().await, PartyLine::Ack { id, .. } if id == "m0") {}
        a.send(&PartyCommand::NewTask { id: "n1".into(), dir: "/repo".into(), text: "go".into() }).await;
        let key = loop {
            if let PartyLine::Joined { task, mode, .. } = a.next().await {
                assert_eq!(mode, "ask", "a new task starts in the mode set with no task named");
                break task;
            }
        };
        while !matches!(a.next().await, PartyLine::Event(Numbered { event: PartyEvent::Note { .. }, .. })) {}
        a.send(&PartyCommand::SetMode { id: "bad".into(), task: key.clone(), mode: "yolo".into() }).await;
        while !matches!(a.next().await, PartyLine::Refused { id, .. } if id == "bad") {}
        a.send(&PartyCommand::SetMode { id: "far".into(), task: "another".into(), mode: "auto".into() }).await;
        while !matches!(a.next().await, PartyLine::Refused { id, .. } if id == "far") {}
        a.send(&PartyCommand::SetMode { id: "m1".into(), task: key.clone(), mode: "auto".into() }).await;
        a.until_turn_ended(1).await;
        assert!(a.events().iter().any(|e| e.event == PartyEvent::Mode { mode: "auto".into() }), "the change is told to the task's terminals");
        assert!(a.events().iter().any(|e| matches!(&e.event, PartyEvent::Text { text, .. } if text == "ask then auto")), "the running turn hears of it");
        let mut b = Terminal::open(port).await;
        b.send(&PartyCommand::Open { id: "o1".into(), task: key.clone() }).await;
        loop {
            if let PartyLine::Joined { task, mode, .. } = b.next().await {
                if task == key {
                    assert_eq!(mode, "auto", "whoever joins later is told the mode it is in now");
                    break;
                }
            }
        }
    }

    #[tokio::test]
    async fn the_joined_line_names_the_task_folder_and_mode_and_a_line_that_is_no_command_is_skipped() {
        let d = daemon(Duration::from_millis(1)).await;
        let (read, mut write) = TcpStream::connect(("127.0.0.1", d.port)).await.unwrap().into_split();
        let mut lines = BufReader::new(read).lines();
        let first: Value = serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
        assert_eq!((first["type"].as_str(), first["dir"].as_str(), first["mode"].as_str()), (Some("joined"), Some("/repo"), Some("auto")));
        assert_eq!(first["task"].as_str(), Some(""));
        let second: Value = serde_json::from_str(&lines.next_line().await.unwrap().unwrap()).unwrap();
        assert_eq!(second["type"].as_str(), Some("board"));
        write.write_all(b"not json\n{\"v\":1,\"type\":\"later\"}\n").await.unwrap();
        write.write_all(format!("{}\n", write_command(&PartyCommand::Stop { id: "s".into() })).as_bytes()).await.unwrap();
        loop {
            let line = parse_line(&lines.next_line().await.unwrap().unwrap()).unwrap();
            if let PartyLine::Refused { id, .. } = line {
                assert_eq!(id, "s", "the junk lines were skipped, the stop after them answered");
                break;
            }
        }
    }

    #[tokio::test]
    async fn new_task_open_resolve_reopen_and_board_updates_are_pushed_to_connected_terminals() {
        let d = daemon(Duration::from_millis(5)).await;
        let (mut a, mut b) = (Terminal::open(d.port).await, Terminal::open(d.port).await);

        a.send(&PartyCommand::NewTask {
            id: "nt1".into(),
            dir: "/repo-a".into(),
            text: "Fix the bug\nmore details".into(),
        }).await;
        let t1 = a.wait_joined().await;
        assert!(t1.starts_with("party-"));
        assert!(a.seen.iter().any(|l| matches!(l, PartyLine::Ack { id, .. } if id == "nt1")));

        let board = b.until_board(|tasks| tasks.iter().any(|t| t.task == t1 && t.status == "working")).await;
        let row = board.iter().find(|t| t.task == t1).unwrap();
        assert_eq!(row.title, "Fix the bug");
        assert_eq!(row.dir, "/repo-a");
        assert_eq!(row.group, "important");

        a.until_turn_ended(1).await;
        b.until_board(|tasks| tasks.iter().any(|t| t.task == t1 && t.status == "ready for review")).await;

        b.send(&PartyCommand::Open { id: "op1".into(), task: t1.clone() }).await;
        assert_eq!(b.wait_joined().await, t1);
        b.until_turn_ended(1).await;
        assert_eq!(b.drawn(), "You said: Fix the bug\nmore details.");

        b.send(&PartyCommand::Open { id: "op_missing".into(), task: "nope".into() }).await;
        loop {
            if let PartyLine::Refused { id, why } = b.next().await {
                assert_eq!((id.as_str(), why.as_str()), ("op_missing", "task not found"));
                break;
            }
        }

        a.send(&PartyCommand::Resolve { id: "res1".into(), task: t1.clone() }).await;
        b.until_board(|tasks| tasks.iter().any(|t| t.task == t1 && t.status == "resolved" && t.group == "resolved")).await;
        a.until_board(|tasks| tasks.iter().any(|t| t.task == t1 && t.status == "resolved" && t.group == "resolved")).await;

        a.send(&PartyCommand::Reopen { id: "reo1".into(), task: t1.clone() }).await;
        b.until_board(|tasks| tasks.iter().any(|t| t.task == t1 && t.status == "ready for review" && t.group == "important")).await;
        a.until_board(|tasks| tasks.iter().any(|t| t.task == t1 && t.status == "ready for review" && t.group == "important")).await;

        a.send(&PartyCommand::Resolve { id: "res_missing".into(), task: "nope".into() }).await;
        loop {
            if let PartyLine::Refused { id, why } = a.next().await {
                assert_eq!((id.as_str(), why.as_str()), ("res_missing", "task not found"));
                break;
            }
        }
    }

    #[tokio::test]
    async fn reloading_a_task_after_daemon_restart_resumes_and_replays_saved_turns() {
        type SavedTurnsStore = Arc<Mutex<HashMap<String, Vec<(String, String)>>>>;
        let state = kael_testkit::temp_folder::Dir::new();
        let persisted_turns: SavedTurnsStore = Arc::default();

        struct ResumableRunner {
            key: String,
            turns: Vec<(String, String)>,
            store: SavedTurnsStore,
        }

        impl TurnRunner for ResumableRunner {
            fn run<'a>(&'a mut self, prompt: &'a str, ui: &'a mut dyn Ui, _cancel: &'a Cancel) -> BoxFut<'a, (TurnStatus, String)> {
                let prompt = prompt.to_string();
                Box::pin(async move {
                    let answer = format!("You said: {prompt}.");
                    ui.event(&Event::Text(answer.clone()));
                    self.turns.push((prompt, answer.clone()));
                    lock(&self.store).insert(self.key.clone(), self.turns.clone());
                    (TurnStatus::Answered, answer)
                })
            }

            fn conversation_key(&self) -> Option<String> {
                Some(self.key.clone())
            }

            fn start_conversation(&mut self) -> String {
                self.key.clone()
            }

            fn resume(&mut self, _state: &Path, key: &str) {
                self.key = key.to_string();
                self.turns = lock(&self.store).get(key).cloned().unwrap_or_default();
            }

            fn saved_turns(&self) -> Vec<(String, String)> {
                self.turns.clone()
            }
        }

        let make_for = |store: SavedTurnsStore| -> MakeRunner {
            Arc::new(move |_, _| {
                let store = store.clone();
                Box::pin(async move {
                    Box::new(ResumableRunner {
                        key: "1000-1".into(),
                        turns: Vec::new(),
                        store,
                    }) as Box<dyn TurnRunner>
                })
            })
        };

        let clock = Arc::new(AtomicU64::new(5_000));
        let host1 = PartyHost::with_state(make_for(persisted_turns.clone()), {
            let clock = clock.clone();
            Arc::new(move || clock.fetch_add(1, Ordering::SeqCst))
        }, Some(state.path().to_path_buf()));
        let port1 = serve_host(host1).await;

        let mut a = Terminal::open(port1).await;
        a.send(&PartyCommand::NewTask { id: "nt1".into(), dir: "/repo".into(), text: "hello".into() }).await;
        assert_eq!(a.wait_joined().await, "1000-1");
        a.until_turn_ended(1).await;
        a.until_board(|tasks| tasks.iter().any(|t| t.task == "1000-1" && t.status == "ready for review")).await;
        drop(a);

        let host2 = PartyHost::with_state(make_for(persisted_turns.clone()), Arc::new(move || clock.fetch_add(1, Ordering::SeqCst)), Some(state.path().to_path_buf()));
        let port2 = serve_host(host2).await;

        let mut c = Terminal::open(port2).await;
        c.until_board(|tasks| tasks.iter().any(|t| t.task == "1000-1" && t.title == "hello" && t.status == "ready for review")).await;
        c.send(&PartyCommand::Open { id: "op1".into(), task: "1000-1".into() }).await;
        assert_eq!(c.wait_joined().await, "1000-1");

        loop {
            if c.drawn() == "You said: hello." && c.events().iter().any(|e| matches!(&e.event, PartyEvent::User { text } if text == "hello")) {
                break;
            }
            c.next().await;
        }

        c.send(&PartyCommand::Send { id: "s2".into(), text: "follow up".into() }).await;
        c.until_turn_ended(2).await;
        assert_eq!(c.drawn(), "You said: hello.\nYou said: follow up.");
    }

    #[tokio::test]
    async fn an_approval_question_shows_in_both_terminals_and_one_answer_closes_it_in_both() {
        let d = daemon_asking().await;
        let (mut a, mut b) = (Terminal::open(d.port).await, Terminal::open(d.port).await);
        a.send(&PartyCommand::Send { id: "c1".into(), text: "ask".into() }).await;
        let key = a.wait_joined().await;
        b.send(&PartyCommand::Open { id: "o1".into(), task: key }).await;
        b.wait_joined().await;
        a.until_question("q1").await;
        b.until_question("q1").await;
        let question = |seen: &[PartyLine]| seen.iter().find_map(|l| match l {
            PartyLine::Event(Numbered { event: PartyEvent::Question { id, ask, summary, choices }, .. }) if id == "q1" => Some((ask.clone(), summary.clone(), choices.clone())),
            _ => None,
        });
        assert_eq!(question(&a.seen), Some(("Bash".into(), "rm -rf x".into(), vec!["allow".into(), "always".into(), "deny".into()])));
        assert_eq!(question(&b.seen), question(&a.seen), "both terminals see the same question");
        a.send(&PartyCommand::Answer { id: "c9".into(), question: "q1".into(), choice: "allow".into() }).await;
        let (mut a_ack, mut a_answered) = (false, false);
        while !(a_ack && a_answered) {
            match a.next().await {
                PartyLine::Ack { id, .. } if id == "c9" => a_ack = true,
                PartyLine::Event(Numbered { event: PartyEvent::Answered { id, choice, by }, .. }) if id == "q1" => {
                    assert_eq!((choice.as_str(), by.as_str()), ("allow", "terminal"));
                    a_answered = true;
                }
                _ => {}
            }
        }
        loop {
            if let PartyLine::Event(Numbered { event: PartyEvent::Answered { id, choice, by }, .. }) = b.next().await {
                assert_eq!((id.as_str(), choice.as_str(), by.as_str()), ("q1", "allow", "terminal"));
                break;
            }
        }
        b.send(&PartyCommand::Answer { id: "c10".into(), question: "q1".into(), choice: "deny".into() }).await;
        assert_eq!(b.until_refused("c10").await, "already answered", "a second answer is refused (R5)");
        a.until_turn_ended(1).await;
        b.until_turn_ended(1).await;
        assert_eq!(a.drawn(), "allowed");
        assert_eq!(b.drawn(), a.drawn(), "the answer reached the turn");
        assert_eq!(d.runs.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn with_no_terminal_the_task_waits_for_you_and_a_later_terminal_still_sees_and_answers() {
        let d = daemon_asking().await;
        let mut a = Terminal::open(d.port).await;
        a.send(&PartyCommand::Send { id: "c1".into(), text: "ask".into() }).await;
        let key = a.wait_joined().await;
        a.until_question("q1").await;
        assert_eq!(d.host.task_status(&key).as_deref(), Some("waiting for you"));
        drop(a);
        for _ in 0..100 {
            tokio::time::sleep(Duration::from_millis(10)).await;
            if d.host.task_status(&key).as_deref() != Some("waiting for you") {
                break;
            }
        }
        assert_eq!(d.host.task_status(&key).as_deref(), Some("waiting for you"), "the question stays open with nobody there (R10)");
        assert_eq!(PartyDoor::busy(&d.host), 1, "an open question keeps the daemon up");
        assert_eq!(PartyDoor::at_work(&d.host), 0, "but not once a newer one took over: nobody can answer it there");
        assert_eq!(d.runs.load(Ordering::SeqCst), 1, "the turn is still waiting, not finished");
        let mut late = Terminal::open(d.port).await;
        late.send(&PartyCommand::Open { id: "o1".into(), task: key.clone() }).await;
        late.wait_joined().await;
        late.until_question("q1").await;
        late.send(&PartyCommand::Answer { id: "c9".into(), question: "q1".into(), choice: "allow".into() }).await;
        late.until_turn_ended(1).await;
        assert_eq!(late.drawn(), "allowed");
        late.until_board(|tasks| tasks.iter().any(|t| t.task == key && t.status == "ready for review")).await;
    }

    #[tokio::test]
    async fn a_grilling_question_from_desk_files_reaches_party_terminals_and_answers_back() {
        let state = kael_testkit::temp_folder::Dir::new();
        let runs = Arc::new(AtomicUsize::new(0));
        let make = made_runner(Duration::ZERO, runs);
        let clock = Arc::new(AtomicU64::new(1_000));
        let host = PartyHost::with_state(make, Arc::new(move || clock.fetch_add(1, Ordering::SeqCst)), Some(state.path().to_path_buf()));
        let port = serve_host(host.clone()).await;

        let mut a = Terminal::open(port).await;
        a.send(&PartyCommand::Send { id: "c1".into(), text: "hi".into() }).await;
        let key = a.wait_joined().await;
        a.until_turn_ended(1).await;

        let desk = DeskFiles::new(state.path());
        desk.ask(&key, "w1", "g1");
        a.until_question("q1").await;
        assert_eq!(host.task_status(&key).as_deref(), Some("waiting for you"));
        a.send(&PartyCommand::Answer { id: "a1".into(), question: "q1".into(), choice: "grill".into() }).await;
        for _ in 0..50 {
            if desk.decision(&key, "g1") == Some(true) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(desk.decision(&key, "g1"), Some(true));
        assert_eq!(host.task_status(&key).as_deref(), Some("ready for review"));

        let stuck = kael_orchestration::domain::grilling::Stuck {
            worker_id: "w2".into(),
            builder: "codex".into(),
            part: "parser".into(),
            reviewer: "claude".into(),
            rounds: 3,
            wrong: vec!["missing test".into()],
        };
        desk.put(&key, &stuck);
        a.until_question("q2").await;
        a.send(&PartyCommand::Answer { id: "a2".into(), question: "q2".into(), choice: "keep fixing".into() }).await;
        for _ in 0..50 {
            if desk.take_answer(&key, "w2") == Some(StuckAnswer::KeepFixing) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(desk.waiting(&key), Vec::new());

        let stuck_again = kael_orchestration::domain::grilling::Stuck { rounds: 6, ..stuck };
        desk.put(&key, &stuck_again);
        a.until_question("q3").await;
        a.send(&PartyCommand::Answer { id: "a3".into(), question: "q3".into(), choice: "drop".into() }).await;
        for _ in 0..50 {
            if desk.take_answer(&key, "w2") == Some(StuckAnswer::Drop) {
                return;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        panic!("re-opened stuck grilling answer was not written back to DeskFiles");
    }

    #[tokio::test]
    async fn auto_mode_takes_the_workers_questions_back_and_says_what_it_skipped() {
        use kael_approval::domain::auto_skip::{Skipped, Why};
        let state = kael_testkit::temp_folder::Dir::new();
        let clock = Arc::new(AtomicU64::new(1_000));
        let host = PartyHost::with_state(made_runner(Duration::ZERO, Arc::new(AtomicUsize::new(0))), Arc::new(move || clock.fetch_add(1, Ordering::SeqCst)), Some(state.path().to_path_buf()));
        let port = serve_host(host.clone()).await;
        let mut a = Terminal::open(port).await;
        a.send(&PartyCommand::Send { id: "c1".into(), text: "hi".into() }).await;
        let key = a.wait_joined().await;
        a.until_turn_ended(1).await;

        let desk = DeskFiles::new(state.path());
        desk.ask(&key, "w1", "g1");
        a.until_question("q1").await;
        let mode = kael_orchestration::domain::leave::mode_file(state.path(), &key);
        std::fs::create_dir_all(mode.parent().unwrap()).unwrap();
        std::fs::write(&mode, "auto").unwrap();
        loop {
            if matches!(a.next().await, PartyLine::Event(Numbered { event: PartyEvent::QuestionWithdrawn { id }, .. }) if id == "q1") {
                break;
            }
        }
        assert_eq!(desk.decision(&key, "g1"), None, "nobody answered for the person");
        let mut skipped = Skipped::request("Bash", "npm publish").by_worker("Release");
        (skipped.why, skipped.what) = (Why::CannotUndo, "publishes a package".into());
        desk.ask(&key, "w2", "g2");
        desk.skipped(&key, &skipped);
        loop {
            match a.next().await {
                PartyLine::Event(Numbered { event: PartyEvent::Note { text }, .. }) => {
                    assert!(text.starts_with("Release: ") && text.contains("npm publish") && text.contains("it publishes a package"), "{text}");
                    break;
                }
                PartyLine::Event(Numbered { event: PartyEvent::Question { .. }, .. }) => panic!("asked in auto mode"),
                _ => {}
            }
        }
    }

    #[tokio::test]
    async fn invalid_choice_keeps_question_open_and_board_answer_says_no_task_open() {
        let d = daemon_asking().await;
        let mut a = Terminal::open(d.port).await;

        a.send(&PartyCommand::Answer { id: "no-task".into(), question: "q1".into(), choice: "allow".into() }).await;
        assert_eq!(a.until_refused("no-task").await, "no task open");

        a.send(&PartyCommand::Send { id: "c1".into(), text: "ask".into() }).await;
        let key = a.wait_joined().await;
        a.until_question("q1").await;

        a.send(&PartyCommand::Answer { id: "bad".into(), question: "q1".into(), choice: "bogus".into() }).await;
        assert_eq!(a.until_refused("bad").await, "invalid choice");
        assert_eq!(d.host.task_status(&key).as_deref(), Some("waiting for you"));

        a.send(&PartyCommand::Answer { id: "ok".into(), question: "q1".into(), choice: "allow".into() }).await;
        let mut ack_n = None;
        let mut answered_n = None;
        let mut working_after_answered = None;
        while ack_n.is_none() || answered_n.is_none() {
            match a.next().await {
                PartyLine::Ack { id, n } if id == "ok" => ack_n = Some(n),
                PartyLine::Event(Numbered { n, event: PartyEvent::Answered { id, .. }, .. }) if id == "q1" => {
                    answered_n = Some(n);
                }
                PartyLine::Event(Numbered { n, event: PartyEvent::Status { status }, .. }) if status == "working" && answered_n.is_some() => {
                    working_after_answered = Some(n);
                }
                _ => {}
            }
        }
        assert_eq!(ack_n, answered_n, "Ack.n matches the Answered event");
        a.until_turn_ended(1).await;
        assert_eq!(a.drawn(), "allowed");
        if let Some(w) = working_after_answered {
            assert!(answered_n.unwrap() < w, "Answered precedes Status(working)");
        }
    }

    #[tokio::test]
    async fn grill_questions_group_by_base_key_and_waiting_for_you_survives_turn_end() {
        let state = kael_testkit::temp_folder::Dir::new();
        let release = Arc::new(tokio::sync::Notify::new());
        let gate = Arc::clone(&release);

        struct GatedRunner(Arc<tokio::sync::Notify>);
        impl TurnRunner for GatedRunner {
            fn run<'a>(&'a mut self, prompt: &'a str, ui: &'a mut dyn Ui, _cancel: &'a Cancel) -> BoxFut<'a, (TurnStatus, String)> {
                let gate = Arc::clone(&self.0);
                let prompt = prompt.to_string();
                Box::pin(async move {
                    gate.notified().await;
                    let text = format!("done:{prompt}");
                    ui.event(&Event::Text(text.clone()));
                    (TurnStatus::Answered, text)
                })
            }
        }

        let make: MakeRunner = Arc::new(move |_, _| {
            let gate = Arc::clone(&gate);
            Box::pin(async move { Box::new(GatedRunner(gate)) as Box<dyn TurnRunner> })
        });
        let clock = Arc::new(AtomicU64::new(1_000));
        let host = PartyHost::with_state(make, Arc::new(move || clock.fetch_add(1, Ordering::SeqCst)), Some(state.path().to_path_buf()));
        let port = serve_host(host.clone()).await;

        let mut a = Terminal::open(port).await;
        a.send(&PartyCommand::Send { id: "c1".into(), text: "work".into() }).await;
        let key = a.wait_joined().await;

        let desk = DeskFiles::new(state.path());
        desk.ask(&key, "w1", "g1000");
        desk.ask(&key, "w2", "g1000-low");
        a.until_question("q1").await;

        for _ in 0..50 {
            if desk.asking(&key, "g1000") && desk.asking(&key, "g1000-low") {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(desk.asking(&key, "g1000"));
        assert!(desk.asking(&key, "g1000-low"));
        let opened_questions = a.events().into_iter().filter(|e| matches!(e.event, PartyEvent::Question { .. })).count();
        assert_eq!(opened_questions, 1, "g1000 and g1000-low open one grouped question");

        release.notify_one();
        a.until_turn_ended(1).await;
        tokio::time::sleep(Duration::from_millis(30)).await;
        assert_eq!(host.task_status(&key).as_deref(), Some("waiting for you"), "open grill question keeps waiting for you after turn ends");

        a.send(&PartyCommand::Answer { id: "a1".into(), question: "q1".into(), choice: "grill".into() }).await;
        for _ in 0..50 {
            if desk.decision(&key, "g1000") == Some(true) && desk.decision(&key, "g1000-low") == Some(true) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(desk.decision(&key, "g1000"), Some(true));
        assert_eq!(desk.decision(&key, "g1000-low"), Some(true));
        assert_eq!(host.task_status(&key).as_deref(), Some("ready for review"));

        a.send(&PartyCommand::Resolve { id: "r1".into(), task: key.clone() }).await;
        a.until_board(|tasks| tasks.iter().any(|t| t.task == key && t.group == "resolved" && t.status == "resolved")).await;
        a.send(&PartyCommand::Send { id: "c2".into(), text: "again".into() }).await;
        a.until_board(|tasks| tasks.iter().any(|t| t.task == key && t.group == "important" && t.status == "working")).await;
        release.notify_one();
        a.until_turn_ended(2).await;
        a.until_board(|tasks| tasks.iter().any(|t| t.task == key && t.group == "important" && t.status == "ready for review")).await;
    }

    #[tokio::test]
    async fn open_workers_keep_task_working_with_zero_terminals_and_auto_collect_when_finished() {
        let state = kael_testkit::temp_folder::Dir::new();
        let tasks_dir = state.path().join("workers").join("tasks");
        std::fs::create_dir_all(&tasks_dir).unwrap();
        let seen_prompts: Arc<Mutex<Vec<String>>> = Arc::default();
        let prepared = Arc::new(AtomicUsize::new(0));
        let finished = Arc::new(AtomicUsize::new(0));
        let notifications: Arc<Mutex<Vec<(String, String)>>> = Arc::default();

        struct WorkerAwareRunner {
            key: String,
            tasks_dir: PathBuf,
            prompts: Arc<Mutex<Vec<String>>>,
            prepared: Arc<AtomicUsize>,
            finished: Arc<AtomicUsize>,
        }

        impl TurnRunner for WorkerAwareRunner {
            fn run<'a>(&'a mut self, prompt: &'a str, ui: &'a mut dyn Ui, _cancel: &'a Cancel) -> BoxFut<'a, (TurnStatus, String)> {
                let prompt = prompt.to_string();
                let tasks_file = self.tasks_dir.join(format!("{}.json", self.key));
                let prompts = Arc::clone(&self.prompts);
                Box::pin(async move {
                    lock(&prompts).push(prompt.clone());
                    if prompt.starts_with(kael_session::domain::turn_record::CALL_BACK_MARK) {
                        let _ = std::fs::remove_file(&tasks_file);
                        let text = "Collected worker results.".to_string();
                        ui.event(&Event::Text(text.clone()));
                        return (TurnStatus::Answered, text);
                    }
                    let wire = serde_json::json!({
                        "running": 1,
                        "ended": 0,
                        "planner": "claude:claude-opus-5-5",
                        "asked": [],
                        "grill": "off",
                        "noted_ms": 100,
                        "pid": std::process::id(),
                        "start": serde_json::Value::Null,
                        "cut_off": false,
                    });
                    std::fs::write(&tasks_file, wire.to_string()).unwrap();
                    let text = "Spawned worker.".to_string();
                    ui.event(&Event::Text(text.clone()));
                    (TurnStatus::Answered, text)
                })
            }

            fn start_conversation(&mut self) -> String {
                self.key.clone()
            }

            fn prepare_call_back(&mut self, _planner: &str, _asked: &[String], _grill: GrillMode) {
                self.prepared.fetch_add(1, Ordering::SeqCst);
            }

            fn finish_call_back(&mut self) {
                self.finished.fetch_add(1, Ordering::SeqCst);
            }
        }

        let make: MakeRunner = {
            let tasks_dir = tasks_dir.clone();
            let prompts = Arc::clone(&seen_prompts);
            let prepared = Arc::clone(&prepared);
            let finished = Arc::clone(&finished);
            Arc::new(move |_, _| {
                let tasks_dir = tasks_dir.clone();
                let prompts = Arc::clone(&prompts);
                let prepared = Arc::clone(&prepared);
                let finished = Arc::clone(&finished);
                Box::pin(async move {
                    Box::new(WorkerAwareRunner { key: "wconv-1".into(), tasks_dir, prompts, prepared, finished }) as Box<dyn TurnRunner>
                })
            })
        };
        let clock = Arc::new(AtomicU64::new(1_000));
        let notify: Notifier = {
            let notifications = Arc::clone(&notifications);
            Arc::new(move |key, _title, status| {
                lock(&notifications).push((key.to_string(), status.to_string()));
            })
        };
        let host = PartyHost::with_state(make, Arc::new(move || clock.fetch_add(1, Ordering::SeqCst)), Some(state.path().to_path_buf()))
            .with_notifier(notify);
        let port = serve_host(host.clone()).await;

        let mut a = Terminal::open(port).await;
        a.send(&PartyCommand::Send { id: "c1".into(), text: "delegate work".into() }).await;
        let key = a.wait_joined().await;
        a.until_turn_ended(1).await;
        assert_eq!(host.task_status(&key).as_deref(), Some("working"), "no flash to ready for review after spawning workers");
        drop(a);

        tokio::time::sleep(Duration::from_millis(80)).await;
        assert_eq!(host.task_status(&key).as_deref(), Some("working"));
        assert_eq!(PartyDoor::busy(&host), 1);
        assert!(lock(&notifications).is_empty(), "no false notification while workers still run");

        let wire = serde_json::json!({
            "running": 0,
            "ended": 1,
            "planner": "claude:claude-opus-5-5",
            "asked": [],
            "grill": "off",
            "noted_ms": 100,
            "pid": std::process::id(),
            "start": serde_json::Value::Null,
            "cut_off": false,
        });
        std::fs::write(tasks_dir.join(format!("{key}.json")), wire.to_string()).unwrap();

        for _ in 0..100 {
            if host.task_status(&key).as_deref() == Some("ready for review") && PartyDoor::busy(&host) == 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(host.task_status(&key).as_deref(), Some("ready for review"));
        assert_eq!(PartyDoor::busy(&host), 0);
        assert_eq!(prepared.load(Ordering::SeqCst), 1);
        assert_eq!(finished.load(Ordering::SeqCst), 1);
        assert_eq!(lock(&seen_prompts).as_slice(), ["delegate work", COLLECT_PROMPT]);
        assert_eq!(lock(&notifications).as_slice(), [(key.clone(), "ready for review".to_string())]);

        let mut b = Terminal::open(port).await;
        b.send(&PartyCommand::Open { id: "o1".into(), task: key }).await;
        b.wait_joined().await;
        b.until_turn_ended(2).await;
        let events = b.events();
        assert!(events.iter().any(|e| matches!(&e.event, PartyEvent::Note { text } if text == "Collecting workers' finished work...")));
        assert!(!events.iter().any(|e| matches!(&e.event, PartyEvent::User { text } if text == COLLECT_PROMPT)));
    }

    /// A host on `state` whose turns say what they were sent, but end only when stopped for a message that starts with "hang".
    fn hanging_host(state: &Path, told: &Arc<Mutex<Vec<String>>>) -> PartyHost {
        #[derive(Default)]
        struct Hanging {
            stopped_in: Vec<String>,
        }
        impl TurnRunner for Hanging {
            fn stopped_in(&mut self, _state: &Path, _key: &str, messages: &[String]) -> bool {
                self.stopped_in.extend_from_slice(messages);
                true
            }
            fn saved_turns(&self) -> Vec<(String, String)> {
                self.stopped_in.iter().map(|message| (message.clone(), "stopped".into())).collect()
            }
            fn run<'a>(&'a mut self, prompt: &'a str, ui: &'a mut dyn Ui, cancel: &'a Cancel) -> BoxFut<'a, (TurnStatus, String)> {
                Box::pin(async move {
                    match prompt {
                        "ask" => {
                            let req = PermissionRequest { id: "cli-1".into(), tool: "Bash".into(), summary: "ls".into(), input: Default::default(), blocked_path: None };
                            let _ = ui.ask_permission(&req, &Ok(Always { rules: vec!["Bash(ls:*)".into()], folder: None })).await;
                            (TurnStatus::Answered, "fine".into())
                        }
                        "fail" => {
                            tokio::time::sleep(Duration::from_millis(100)).await;
                            (TurnStatus::Failed, "broke".into())
                        }
                        p if p.starts_with("hang") => {
                            cancel.cancelled().await;
                            (TurnStatus::Cancelled, String::new())
                        }
                        _ => (TurnStatus::Answered, prompt.into()),
                    }
                })
            }
        }
        let make: MakeRunner = Arc::new(|_, _| Box::pin(async { Box::<Hanging>::default() as Box<dyn TurnRunner> }));
        let told = Arc::clone(told);
        let host = PartyHost::with_state(make, Arc::new(|| 5_000), Some(state.to_path_buf()))
            .with_notifier(Arc::new(move |_, _, status| lock(&told).push(status.to_string())));
        let inner = Arc::try_unwrap(host.inner).ok().expect("nobody else has it yet");
        PartyHost { inner: Arc::new(HostInner { tell_after: Duration::from_millis(200), report_after: Duration::from_millis(200), ..inner }) }
    }

    #[tokio::test]
    async fn everything_is_told_once_how_the_tasks_that_it_started_go() {
        use kael_orchestration::application::ports::PartyControl as _;
        let state = kael_testkit::temp_folder::Dir::new();
        let host = hanging_host(state.path(), &Arc::default());
        let everything = host.open_or_create_everything(state.path(), None, Mode::Ask).await.unwrap();
        let control = control::PartyTaskControl::new(host.clone(), EVERYTHING_KEY.into(), state.path().to_path_buf());
        let terminal = everything.feed.join(0);
        let told = || {
            let events = everything.feed.snapshot().into_iter();
            events.filter_map(|e| match e.event { PartyEvent::Note { text } => Some(text), _ => None }).collect::<Vec<_>>()
        };
        let key_of = |started: String| started.split_once('[').unwrap().1.split_once(']').unwrap().0.to_string();
        let wait = || tokio::time::sleep(Duration::from_millis(600));

        control.start("one ended".into(), None, Some("One".into())).await.unwrap();
        control.start("fail".into(), None, Some("Two".into())).await.unwrap();
        let asks = key_of(control.start("ask".into(), None, Some("Three".into())).await.unwrap());
        let stopped = key_of(control.start("hang".into(), None, Some("Four".into())).await.unwrap());
        host.create_task(state.path().to_path_buf(), Mode::Ask, "mine").await.send("mine".into()).unwrap();
        control.stop(stopped).await.unwrap();
        wait().await;
        let first = told();
        assert_eq!(first.len(), 3, "the person stopped one and started the other: {first:?}");
        for said in ["One is ready: one ended", "Two failed: broke", "Three needs you: "] {
            assert!(first.iter().any(|line| line.starts_with(said)), "{first:?}");
        }

        let task = lock(&host.inner.tasks).get(&asks).cloned().unwrap();
        answer_question(&task, "a1".into(), "q1".into(), "allow".into());
        wait().await;
        assert_eq!(told().len(), 4, "once answered, it ends too");
        host.theirs(&asks);
        task.send("the person goes on there".into()).unwrap();
        wait().await;
        assert_eq!(told().len(), 4, "what the person asks for there is not told");

        let read = key_of(control.start("read".into(), None, Some("Five".into())).await.unwrap());
        drop(terminal);
        control.start("first\n\n- **Six** failed".into(), None, Some("Six".into())).await.unwrap();
        wait().await;
        control.read(read, 5).await.unwrap();
        assert_eq!(told().len(), 4, "it waits for a terminal on `Everything`");
        let _terminal = everything.feed.join(0);
        host.tell_reports();
        wait().await;
        assert_eq!(told()[4..], ["Six is ready: first - **Six** failed"], "on one line, and without the task that `Everything` read by itself");

        let gone = |key: &str, status: &str| TaskRow { key: key.into(), title: key.into(), status: status.into(), ..task_db::get(state.path(), &asks).unwrap().unwrap() };
        task_db::upsert(state.path(), &gone("gone", "working")).unwrap();
        task_db::watch(state.path(), "gone", EVERYTHING_KEY).unwrap();
        host.settle_rows();
        host.settle_rows();
        wait().await;
        assert_eq!(told()[5..], ["gone was stopped with Kael"]);

        task_db::upsert(state.path(), &gone("closed", "working")).unwrap();
        task_db::watch(state.path(), "closed", EVERYTHING_KEY).unwrap();
        task_db::mark_stopped(state.path(), "closed", "working").unwrap();
        task_db::upsert(state.path(), &TaskRow { group: "resolved".into(), ..gone("closed", "resolved") }).unwrap();
        host.tell_reports();
        wait().await;
        assert_eq!(told().len(), 6, "a resolved task has nothing to tell");
    }

    #[tokio::test]
    async fn a_report_holds_the_end_of_the_last_turn_only() {
        let state = kael_testkit::temp_folder::Dir::new();
        let host = hanging_host(state.path(), &Arc::default());
        let task = host.create_task(state.path().to_path_buf(), Mode::Ask, "one").await;
        let ended = |turn, status: &str, text: &str| PartyEvent::TurnEnded { turn, status: status.into(), text: text.into() };
        task.feed.push(PartyEvent::TurnStarted { turn: 1 });
        task.feed.push(PartyEvent::Text { answer: 1, text: "I look first.".into() });
        task.feed.push(PartyEvent::Text { answer: 2, text: "Fixed.".into() });
        task.feed.push(ended(1, "answered", "I look first.\n\nFixed."));
        assert_eq!(task.last_said(), "Fixed.");
        task.feed.push(PartyEvent::TurnStarted { turn: 2 });
        assert_eq!(task.last_said(), "", "what an earlier turn said is no word on this one");
        task.feed.push(ended(2, "failed", "no route"));
        assert_eq!(task.last_said(), "no route");
    }

    #[tokio::test]
    async fn what_kael_was_stopped_in_is_shown_again_and_its_task_reads_stopped() {
        let state = kael_testkit::temp_folder::Dir::new();
        let told = Arc::default();
        let first = hanging_host(state.path(), &told);
        let mut a = Terminal::open(serve_host(first.clone()).await).await;
        a.send(&PartyCommand::Send { id: "c1".into(), text: "done before".into() }).await;
        let key = a.wait_joined().await;
        a.until_turn_ended(1).await;
        a.send(&PartyCommand::Send { id: "c2".into(), text: "hang on this".into() }).await;
        a.send(&PartyCommand::Send { id: "c3".into(), text: "and this after".into() }).await;
        while !matches!(a.next().await, PartyLine::Ack { id, .. } if id == "c3") {}

        let second = hanging_host(state.path(), &told);
        PartyDoor::start(&second);
        let status = |key: &str| task_db::get(state.path(), key).unwrap().unwrap().status;
        assert_eq!(status(&key), "stopped", "the board no longer says that it works");
        let mut b = Terminal::open(serve_host(second.clone()).await).await;
        b.send(&PartyCommand::Open { id: "o1".into(), task: key.clone() }).await;
        b.wait_joined().await;
        while !matches!(b.next().await, PartyLine::Event(Numbered { event: PartyEvent::Text { answer: 2, .. }, .. })) {}
        let sent: Vec<String> = b.events().into_iter().filter_map(|e| match e.event { PartyEvent::User { text } => Some(text), _ => None }).collect();
        assert_eq!(sent, ["hang on this", "and this after"], "a message whose turn ended is not among them");
        let left = || task_db::unfinished_messages(state.path(), &key).unwrap().into_iter().map(|(_, text)| text).collect::<Vec<_>>();
        assert!(left().is_empty(), "the conversation has them now");

        for title in ["Renamed there", "Renamed there"] {
            first.persist_row(&TaskRow { status: "working".into(), title: title.into(), ..task_db::get(state.path(), &key).unwrap().unwrap() });
            second.settle_rows();
            assert_eq!(status(&key), "stopped", "the last word of a Kael that ends does not stay on a task open here");
            assert_eq!(task_db::get(state.path(), &key).unwrap().unwrap().title, title);
        }

        b.send(&PartyCommand::Send { id: "c7".into(), text: "hang".into() }).await;
        b.send(&PartyCommand::Send { id: "c8".into(), text: "never runs".into() }).await;
        while !matches!(b.next().await, PartyLine::Ack { id, .. } if id == "c8") {}
        assert_eq!(left(), ["hang", "never runs"]);
        let mark = state.path().join(format!("workers/tasks/{key}.turn-{}", std::process::id()));
        assert!(mark.exists(), "no other Kael takes them while they have a turn to run");
        b.send(&PartyCommand::Stop { id: "s1".into() }).await;
        while !matches!(b.next().await, PartyLine::Event(Numbered { event: PartyEvent::Note { text }, .. }) if text == "Stopped before it started.") {}
        assert!(left().is_empty(), "what the person stopped is not brought back");
        for _ in 0..200 {
            if !mark.exists() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(!mark.exists());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_task_that_another_kael_works_on_is_left_to_it_until_it_ends() {
        let state = kael_testkit::temp_folder::Dir::new();
        let host = hanging_host(state.path(), &Arc::default());
        let mut other = std::process::Command::new("sleep").arg("60").spawn().unwrap();
        std::fs::create_dir_all(state.path().join("workers/tasks")).unwrap();
        let add = |key: &str, status: &str, runs: bool| {
            let row = TaskRow { key: key.into(), dir: "/".into(), title: key.into(), status: status.into(), group: "important".into(), updated_ms: 1 };
            task_db::upsert(state.path(), &row).unwrap();
            task_db::keep_message(state.path(), key, "hello").unwrap();
            if runs {
                std::fs::write(state.path().join(format!("workers/tasks/{key}.turn-{}", other.id())), "").unwrap();
            }
        };
        add("works", "working", true);
        add(EVERYTHING_KEY, "working", true);
        add("asks", "waiting for you", true);
        add("crashed", "working", false);
        let now = || ["works", EVERYTHING_KEY, "asks", "crashed"].map(|key| task_db::get(state.path(), key).unwrap().unwrap().status);
        host.settle_rows();
        assert_eq!(now(), ["working", "working", "waiting for you", "stopped"]);
        let asks = host.open_task("asks", None).await.ok().unwrap();
        assert!(task_db::unfinished_messages(state.path(), "asks").unwrap().len() == 1, "its turn is not over");
        other.kill().unwrap();
        other.wait().unwrap();
        host.settle_rows();
        assert_eq!(now(), ["stopped"; 4]);
        for _ in 0..200 {
            if task_db::unfinished_messages(state.path(), "asks").unwrap().is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(task_db::unfinished_messages(state.path(), "asks").unwrap().is_empty(), "now its message comes back");
        drop(asks);
    }

    /// A terminal that starts in `dir`: the chat it lands in.
    async fn landed(host: &PartyHost, dir: &Path) -> (Terminal, String) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let (host, dir) = (host.clone(), dir.to_path_buf());
        tokio::spawn(async move {
            let (read, write) = listener.accept().await.unwrap().0.into_split();
            host.serve(dir, Some(HERE.into()), PartyHello { default_mode: "edit".into(), ..Default::default() }, BufReader::new(read), write).await;
        });
        let (read, write) = TcpStream::connect(("127.0.0.1", port)).await.unwrap().into_split();
        let mut terminal = Terminal { write, lines: BufReader::new(read).lines(), seen: Vec::new() };
        let key = terminal.wait_joined().await;
        (terminal, key)
    }

    fn repo_named(around: &Path, name: &str) -> PathBuf {
        let repo = around.join(name);
        std::fs::create_dir_all(repo.join("src")).unwrap();
        std::fs::create_dir(repo.join(".git")).unwrap();
        project_folders::real(&repo)
    }

    #[tokio::test]
    async fn every_terminal_of_a_repo_lands_in_its_one_channel_and_outside_a_repo_in_everything() {
        let (state, work) = (kael_testkit::temp_folder::Dir::new(), kael_testkit::temp_folder::Dir::new());
        let repo = repo_named(&work.path().join("mine"), "app");
        let host = hanging_host(state.path(), &Arc::default());

        let inside = repo.join("src");
        let ((mut a, one), (mut b, two), (_c, three)) = tokio::join!(landed(&host, &repo), landed(&host, &repo), landed(&host, &inside));
        assert!(is_channel(&one) && one == two && two == three, "{one} {two} {three}");
        let rows = task_db::list(state.path()).unwrap();
        assert_eq!(rows.iter().map(|row| (row.title.as_str(), Path::new(&row.dir))).collect::<Vec<_>>(), [("app", repo.as_path())]);

        a.send(&PartyCommand::Send { id: "s1".into(), text: "hello".into() }).await;
        b.until_turn_ended(1).await;
        a.send(&PartyCommand::NewTask { id: "n1".into(), dir: inside.display().to_string(), text: "hang".into() }).await;
        a.wait_joined().await;
        let board = b.until_board(|tasks| tasks.len() == 2).await;
        let task = board.iter().find(|task| task.task != one).unwrap();
        assert_eq!(task.channel.as_deref(), Some(one.as_str()), "a task in a folder of the repo is in its channel");

        drop((a, b));
        let (_d, other) = landed(&host, &repo_named(&work.path().join("theirs"), "app")).await;
        assert_ne!(other, one, "another repo of the same name has a channel of its own");
        assert_eq!(task_db::get(state.path(), &other).unwrap().unwrap().title, "theirs/app");

        let (_e, outside) = landed(&host, work.path()).await;
        assert_eq!(outside, EVERYTHING_KEY);

        let again = hanging_host(state.path(), &Arc::default());
        assert_eq!(landed(&again, &repo).await.1, one, "the channel is there after Kael starts again");
    }

    #[tokio::test]
    async fn a_channel_made_after_its_repos_first_was_deleted_takes_up_no_old_conversation() {
        let (state, work) = (kael_testkit::temp_folder::Dir::new(), kael_testkit::temp_folder::Dir::new());
        let repo = repo_named(work.path(), "app");
        let host = hanging_host(state.path(), &Arc::default());
        let (mut a, first) = landed(&host, &repo).await;
        let path = project_sessions_dir(state.path(), &repo).join(format!("{first}.json"));
        let mut sessions = kael_session::domain::session::Sessions::default();
        sessions.record_stopped("old");
        let saved = kael_session::domain::saved_session::SavedSession { project: repo.display().to_string(), saved_ms: 1, sessions, current: None, mode: None };
        kael_session::infrastructure::session_file::save(state.path(), &path, &saved, None).unwrap();

        a.send(&PartyCommand::Resolve { id: "r1".into(), task: first.clone() }).await;
        assert_eq!(landed(&host, &repo).await.1, first, "a resolved one is opened again");
        assert_eq!(task_db::get(state.path(), &first).unwrap().unwrap().group, "important");
        a.send(&PartyCommand::Resolve { id: "r2".into(), task: first.clone() }).await;
        a.send(&PartyCommand::Delete { id: "d1".into(), task: first.clone() }).await;
        assert_eq!(answer_to(&mut a, "d1").await, Ok(()));
        let (_b, second) = landed(&host, &repo).await;
        assert!(is_channel(&second) && second != first, "{second}");
        assert_eq!(landed(&host, &repo).await.1, second);
    }

    #[tokio::test]
    async fn what_everything_passes_on_to_a_channel_comes_back_to_both() {
        use kael_orchestration::application::ports::PartyControl as _;
        let (state, work) = (kael_testkit::temp_folder::Dir::new(), kael_testkit::temp_folder::Dir::new());
        let repo = repo_named(work.path(), "app");
        let host = hanging_host(state.path(), &Arc::default());
        let everything = host.open_or_create_everything(work.path(), None, Mode::Edit).await.unwrap();
        let channel = host.open_here(&repo, None, Mode::Edit).await.unwrap();
        let control_of = |key: &str, dir: &Path| control::PartyTaskControl::new(host.clone(), key.into(), dir.to_path_buf());
        let (top, mid) = (control_of(EVERYTHING_KEY, work.path()), control_of(&channel.key, &repo));
        let (_at_top, _at_mid) = (everything.feed.join(0), channel.feed.join(0));
        let told = |task: &PartyTask| {
            let events = task.feed.snapshot().into_iter();
            events.filter_map(|e| match e.event { PartyEvent::Note { text } => Some(text), _ => None }).collect::<Vec<_>>()
        };

        top.start("elsewhere".into(), None, Some("Loose".into())).await.unwrap();
        assert!(top.list().await.unwrap().contains(&format!("[{}] channel \"app\"", channel.key)));
        top.send(channel.key.clone(), "hang: fix the login".into()).await.unwrap();
        let started = mid.start("login".into(), None, Some("Fix login".into())).await.unwrap();
        assert!(started.contains("edit mode"), "{started}");
        let task = started.split_once('[').unwrap().1.split_once(']').unwrap().0.to_string();
        let listed = mid.list().await.unwrap();
        assert!(listed.contains("Fix login") && !listed.contains("Loose"), "a channel sees its own tasks: {listed}");

        let below = control_of(&task, &repo);
        assert!(below.send(channel.key.clone(), "do more".into()).await.is_err(), "a task writes to no channel");
        assert!(below.stop(channel.key.clone()).await.is_err());
        assert!(top.resolve(channel.key.clone()).await.is_err(), "a channel stays until the person resolves it");

        tokio::time::sleep(Duration::from_millis(600)).await;
        assert!(told(&channel).is_empty(), "a channel is told between its turns");
        channel.stop();
        tokio::time::sleep(Duration::from_millis(600)).await;
        assert_eq!(told(&channel), ["Fix login is ready: login"]);
        assert!(told(&everything).iter().any(|text| text == "Fix login is ready: login"), "{:?}", told(&everything));

        mid.start("later".into(), None, Some("Own".into())).await.unwrap();
        tokio::time::sleep(Duration::from_millis(600)).await;
        assert_eq!(told(&channel).len(), 2);
        assert!(!told(&everything).iter().any(|text| text.contains("Own")), "the person asked the channel for it: {:?}", told(&everything));
    }

    #[tokio::test]
    async fn a_question_nobody_answers_is_told_though_a_terminal_is_open_and_so_is_a_failure_with_none() {
        let state = kael_testkit::temp_folder::Dir::new();
        let told: Arc<Mutex<Vec<String>>> = Arc::default();
        let host = hanging_host(state.path(), &told);
        let port = serve_host(host.clone()).await;
        let mut a = Terminal::open(port).await;
        a.send(&PartyCommand::Send { id: "c1".into(), text: "ask".into() }).await;
        a.wait_joined().await;
        a.until_question("q1").await;
        a.send(&PartyCommand::Answer { id: "a1".into(), question: "q1".into(), choice: "allow".into() }).await;
        a.until_turn_ended(1).await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(lock(&told).is_empty(), "it was answered in time");
        a.send(&PartyCommand::Send { id: "c2".into(), text: "ask".into() }).await;
        a.until_question("q2").await;
        assert!(lock(&told).is_empty(), "not at once");
        tokio::time::sleep(Duration::from_millis(400)).await;
        assert_eq!(*lock(&told), ["waiting for you"]);
        a.send(&PartyCommand::Answer { id: "a2".into(), question: "q2".into(), choice: "allow".into() }).await;
        a.until_turn_ended(2).await;
        a.send(&PartyCommand::Send { id: "c3".into(), text: "fail".into() }).await;
        while !matches!(a.next().await, PartyLine::Ack { id, .. } if id == "c3") {}
        drop(a);
        tokio::time::sleep(Duration::from_millis(400)).await;
        assert_eq!(*lock(&told), ["waiting for you", "failed"]);
    }

    #[tokio::test]
    async fn notifier_fires_only_when_no_terminal_is_connected() {
        let notifications: Arc<Mutex<Vec<(String, String, String)>>> = Arc::default();
        let notify: Notifier = {
            let notifications = Arc::clone(&notifications);
            Arc::new(move |key, title, status| {
                lock(&notifications).push((key.to_string(), title.to_string(), status.to_string()));
            })
        };

        let gate_ask = Arc::new(tokio::sync::Notify::new());
        let gate_end = Arc::new(tokio::sync::Notify::new());
        struct GatedAsker {
            gate_ask: Arc<tokio::sync::Notify>,
            gate_end: Arc<tokio::sync::Notify>,
        }

        impl TurnRunner for GatedAsker {
            fn run<'a>(&'a mut self, prompt: &'a str, ui: &'a mut dyn Ui, _cancel: &'a Cancel) -> BoxFut<'a, (TurnStatus, String)> {
                let prompt = prompt.to_string();
                let gate_ask = Arc::clone(&self.gate_ask);
                let gate_end = Arc::clone(&self.gate_end);
                Box::pin(async move {
                    if prompt == "gated" {
                        gate_ask.notified().await;
                    }
                    let req = PermissionRequest { id: "cli-1".into(), tool: "Bash".into(), summary: "echo hi".into(), input: Default::default(), blocked_path: None };
                    let offer: Offer = Ok(Always { rules: vec!["Bash(echo:*)".into()], folder: None });
                    let _ = ui.ask_permission(&req, &offer).await;
                    if prompt == "gated" {
                        gate_end.notified().await;
                    }
                    ui.event(&Event::Text("done".into()));
                    (TurnStatus::Answered, "done".into())
                })
            }
        }

        let make: MakeRunner = {
            let gate_ask = Arc::clone(&gate_ask);
            let gate_end = Arc::clone(&gate_end);
            Arc::new(move |_, _| {
                let gate_ask = Arc::clone(&gate_ask);
                let gate_end = Arc::clone(&gate_end);
                Box::pin(async move { Box::new(GatedAsker { gate_ask, gate_end }) as Box<dyn TurnRunner> })
            })
        };
        let clock = Arc::new(AtomicU64::new(1_000));
        let host = PartyHost::new(make, Arc::new(move || clock.fetch_add(1, Ordering::SeqCst))).with_notifier(notify);
        let port = serve_host(host.clone()).await;

        let mut a = Terminal::open(port).await;
        a.send(&PartyCommand::Send { id: "c1".into(), text: "connected".into() }).await;
        let key = a.wait_joined().await;
        a.until_question("q1").await;
        assert!(lock(&notifications).is_empty(), "terminal connected: no notification for waiting for you");
        a.send(&PartyCommand::Answer { id: "a1".into(), question: "q1".into(), choice: "allow".into() }).await;
        a.until_turn_ended(1).await;
        assert!(lock(&notifications).is_empty(), "terminal connected: no notification for ready for review");

        a.send(&PartyCommand::Send { id: "c2".into(), text: "gated".into() }).await;
        loop {
            if let PartyLine::Event(Numbered { event: PartyEvent::TurnStarted { turn: 2 }, .. }) = a.next().await {
                break;
            }
        }
        drop(a);
        for _ in 0..50 {
            if lock(&host.inner.tasks).get(&key).is_some_and(|t| t.feed.terminals() == 0) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        gate_ask.notify_one();
        for _ in 0..50 {
            if !lock(&notifications).is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(lock(&notifications).as_slice(), [(key.clone(), "connected".to_string(), "waiting for you".to_string())]);

        let mut b = Terminal::open(port).await;
        b.send(&PartyCommand::Open { id: "o1".into(), task: key.clone() }).await;
        b.wait_joined().await;
        b.until_question("q2").await;
        b.send(&PartyCommand::Answer { id: "a2".into(), question: "q2".into(), choice: "allow".into() }).await;
        while !matches!(b.next().await, PartyLine::Ack { id, .. } if id == "a2") {}
        drop(b);
        for _ in 0..50 {
            if lock(&host.inner.tasks).get(&key).is_some_and(|t| t.feed.terminals() == 0) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        gate_end.notify_one();
        for _ in 0..50 {
            if lock(&notifications).len() >= 2 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert_eq!(
            lock(&notifications).as_slice(),
            [
                (key.clone(), "connected".to_string(), "waiting for you".to_string()),
                (key, "connected".to_string(), "ready for review".to_string()),
            ]
        );
    }

    #[tokio::test]
    async fn blocked_callback_burns_zero_tries_notes_once_and_auto_collects_when_unblocked() {
        let state = kael_testkit::temp_folder::Dir::new();
        let tasks_dir = state.path().join("workers").join("tasks");
        std::fs::create_dir_all(&tasks_dir).unwrap();
        let blocked = Arc::new(AtomicBool::new(true));
        let seen_prompts: Arc<Mutex<Vec<String>>> = Arc::default();

        struct BlockableRunner {
            key: String,
            tasks_dir: PathBuf,
            blocked: Arc<AtomicBool>,
            prompts: Arc<Mutex<Vec<String>>>,
        }

        impl TurnRunner for BlockableRunner {
            fn run<'a>(&'a mut self, prompt: &'a str, ui: &'a mut dyn Ui, _cancel: &'a Cancel) -> BoxFut<'a, (TurnStatus, String)> {
                let prompt = prompt.to_string();
                let tasks_file = self.tasks_dir.join(format!("{}.json", self.key));
                let prompts = Arc::clone(&self.prompts);
                Box::pin(async move {
                    lock(&prompts).push(prompt.clone());
                    if prompt.starts_with(kael_session::domain::turn_record::CALL_BACK_MARK) {
                        let _ = std::fs::remove_file(&tasks_file);
                    }
                    ui.event(&Event::Text("ok".into()));
                    (TurnStatus::Answered, "ok".into())
                })
            }

            fn start_conversation(&mut self) -> String {
                self.key.clone()
            }

            fn call_back_blocked(&self, _planner: &str, _asked: &[String]) -> Option<CallBackBlocked> {
                self.blocked.load(Ordering::SeqCst).then_some(CallBackBlocked::PlanMode)
            }
        }

        let make: MakeRunner = {
            let tasks_dir = tasks_dir.clone();
            let blocked = Arc::clone(&blocked);
            let prompts = Arc::clone(&seen_prompts);
            Arc::new(move |_, _| {
                let tasks_dir = tasks_dir.clone();
                let blocked = Arc::clone(&blocked);
                let prompts = Arc::clone(&prompts);
                Box::pin(async move {
                    Box::new(BlockableRunner { key: "blk-1".into(), tasks_dir, blocked, prompts }) as Box<dyn TurnRunner>
                })
            })
        };
        let clock = Arc::new(AtomicU64::new(1_000));
        let host = PartyHost::with_state(make, Arc::new(move || clock.fetch_add(1, Ordering::SeqCst)), Some(state.path().to_path_buf()));
        let port = serve_host(host.clone()).await;

        let mut a = Terminal::open(port).await;
        a.send(&PartyCommand::Send { id: "c1".into(), text: "hi".into() }).await;
        let key = a.wait_joined().await;
        a.until_turn_ended(1).await;

        let wire = serde_json::json!({
            "running": 0, "ended": 1, "planner": "claude:claude-opus-5-5",
            "asked": [], "grill": "off", "noted_ms": 200, "pid": std::process::id(), "start": serde_json::Value::Null, "cut_off": false,
        });
        std::fs::write(tasks_dir.join(format!("{key}.json")), wire.to_string()).unwrap();

        loop {
            if let PartyLine::Event(Numbered { event: PartyEvent::Note { text }, .. }) = a.next().await {
                if text.contains("plan mode") {
                    break;
                }
            }
        }
        tokio::time::sleep(Duration::from_millis(160)).await;
        assert_eq!(worker_tasks_file::tries(state.path(), &key), 0, "blocked callback burns zero tries");
        assert_eq!(host.task_status(&key).as_deref(), Some("ready for review"));
        assert_eq!(PartyDoor::busy(&host), 0);

        blocked.store(false, Ordering::SeqCst);
        a.until_turn_ended(2).await;
        assert_eq!(lock(&seen_prompts).as_slice(), ["hi", COLLECT_PROMPT]);
        let blocked_notes = a.events().into_iter().filter(|e| matches!(&e.event, PartyEvent::Note { text } if text.contains("plan mode"))).count();
        assert_eq!(blocked_notes, 1, "blocked note emitted once");
    }

    #[tokio::test]
    async fn uncollected_callback_retries_only_after_user_answer_and_forgets_cut_off_after_giving_up() {
        let state = kael_testkit::temp_folder::Dir::new();
        let tasks_dir = state.path().join("workers").join("tasks");
        std::fs::create_dir_all(&tasks_dir).unwrap();
        let collect_outcome = Arc::new(AtomicUsize::new(0));
        let seen_prompts: Arc<Mutex<Vec<String>>> = Arc::default();

        struct FlakyCollector {
            key: String,
            tasks_dir: PathBuf,
            outcome: Arc<AtomicUsize>,
            prompts: Arc<Mutex<Vec<String>>>,
        }

        impl TurnRunner for FlakyCollector {
            fn run<'a>(&'a mut self, prompt: &'a str, ui: &'a mut dyn Ui, _cancel: &'a Cancel) -> BoxFut<'a, (TurnStatus, String)> {
                let prompt = prompt.to_string();
                let tasks_file = self.tasks_dir.join(format!("{}.json", self.key));
                let outcome = Arc::clone(&self.outcome);
                let prompts = Arc::clone(&self.prompts);
                Box::pin(async move {
                    lock(&prompts).push(prompt.clone());
                    if prompt.starts_with(kael_session::domain::turn_record::CALL_BACK_MARK) {
                        let attempt = outcome.fetch_add(1, Ordering::SeqCst);
                        if attempt == 0 {
                            return (TurnStatus::Cancelled, "Stopped.".into());
                        }
                        let _ = std::fs::remove_file(&tasks_file);
                        return (TurnStatus::Failed, "limit".into());
                    }
                    ui.event(&Event::Text("answered".into()));
                    (TurnStatus::Answered, "answered".into())
                })
            }

            fn start_conversation(&mut self) -> String {
                self.key.clone()
            }
        }

        let make: MakeRunner = {
            let tasks_dir = tasks_dir.clone();
            let outcome = Arc::clone(&collect_outcome);
            let prompts = Arc::clone(&seen_prompts);
            Arc::new(move |_, _| {
                let tasks_dir = tasks_dir.clone();
                let outcome = Arc::clone(&outcome);
                let prompts = Arc::clone(&prompts);
                Box::pin(async move {
                    Box::new(FlakyCollector { key: "flaky-1".into(), tasks_dir, outcome, prompts }) as Box<dyn TurnRunner>
                })
            })
        };
        let clock = Arc::new(AtomicU64::new(1_000));
        let host = PartyHost::with_state(make, Arc::new(move || clock.fetch_add(1, Ordering::SeqCst)), Some(state.path().to_path_buf()));
        let port = serve_host(host.clone()).await;

        let mut a = Terminal::open(port).await;
        a.send(&PartyCommand::Send { id: "c1".into(), text: "start".into() }).await;
        let key = a.wait_joined().await;
        a.until_turn_ended(1).await;

        let wire = serde_json::json!({
            "running": 0, "ended": 1, "planner": "claude:claude-opus-5-5",
            "asked": [], "grill": "off", "noted_ms": 300, "pid": std::process::id(), "start": serde_json::Value::Null, "cut_off": false,
        });
        std::fs::write(tasks_dir.join(format!("{key}.json")), wire.to_string()).unwrap();

        a.until_turn_ended(2).await;
        tokio::time::sleep(Duration::from_millis(120)).await;
        assert_eq!(collect_outcome.load(Ordering::SeqCst), 1, "cancelled collecting turn does not loop");
        assert!(!worker_tasks_file::open_tasks(state.path(), &key).unwrap().cut_off, "cancelled collecting turn is not marked cut_off");

        a.send(&PartyCommand::Send { id: "c2".into(), text: "continue 1".into() }).await;
        a.until_turn_ended(4).await;
        assert_eq!(collect_outcome.load(Ordering::SeqCst), 2, "failed collecting turn ran after user answer");
        assert!(worker_tasks_file::open_tasks(state.path(), &key).unwrap().cut_off, "failed collecting turn marks cut_off");

        a.send(&PartyCommand::Send { id: "c3".into(), text: "continue 2".into() }).await;
        a.until_turn_ended(6).await;
        assert_eq!(collect_outcome.load(Ordering::SeqCst), 3, "third collecting turn ran with CUT_OFF");
        assert_eq!(lock(&seen_prompts).last().map(String::as_str), Some(format!("{COLLECT_PROMPT}{CUT_OFF}").as_str()));
        assert_eq!(worker_tasks_file::open_tasks(state.path(), &key), None, "cut_off open tasks forgotten after giving up");
    }

    /// Every collecting turn fails; the modes it was run in, and what auto mode skipped.
    struct FailsToCollect {
        key: String,
        tasks: PathBuf,
        collected: Arc<AtomicUsize>,
        skips: Skips,
        mode: Mode,
    }

    impl TurnRunner for FailsToCollect {
        fn run<'a>(&'a mut self, prompt: &'a str, ui: &'a mut dyn Ui, _cancel: &'a Cancel) -> BoxFut<'a, (TurnStatus, String)> {
            Box::pin(async move {
                if prompt.starts_with(kael_session::domain::turn_record::CALL_BACK_MARK) {
                    self.collected.fetch_add(1, Ordering::SeqCst);
                    return (TurnStatus::Failed, "limit".into());
                }
                let said = format!("{} in {}", prompt.lines().next().unwrap_or_default(), self.mode.name());
                ui.event(&Event::Text(said.clone()));
                (TurnStatus::Answered, said)
            })
        }

        fn start_conversation(&mut self) -> String {
            let _ = std::fs::create_dir_all(&self.tasks);
            self.key.clone()
        }

        fn set_mode(&mut self, mode: Mode) {
            self.mode = mode;
        }

        fn skips(&self) -> Skips {
            self.skips.clone()
        }
    }

    fn failing_host(state: &Path) -> (PartyHost, Arc<AtomicUsize>, Skips) {
        let (collected, skips) = (Arc::new(AtomicUsize::new(0)), Skips::default());
        let (count, list, tasks) = (collected.clone(), skips.clone(), state.join("workers").join("tasks"));
        let make: MakeRunner = Arc::new(move |_, mode| {
            let runner = FailsToCollect { key: "again-1".into(), tasks: tasks.clone(), collected: count.clone(), skips: list.clone(), mode };
            Box::pin(async move { Box::new(runner) as Box<dyn TurnRunner> })
        });
        let clock = Arc::new(AtomicU64::new(1_000));
        let host = PartyHost::with_state(make, Arc::new(move || clock.fetch_add(1, Ordering::SeqCst)), Some(state.to_path_buf()));
        let inner = Arc::try_unwrap(host.inner).ok().unwrap();
        (PartyHost { inner: Arc::new(HostInner { try_again_after: [Duration::from_millis(300); 2], ..inner }) }, collected, skips)
    }

    #[tokio::test]
    async fn auto_mode_tries_again_by_itself_to_collect_what_a_turn_failed_to() {
        for (mode, tries) in [("auto", 3), ("ask", 1)] {
            let state = kael_testkit::temp_folder::Dir::new();
            let (host, collected, _) = failing_host(state.path());
            let port = serve_host(host).await;
            let mut a = Terminal::open(port).await;
            a.send(&PartyCommand::Send { id: "c1".into(), text: "start".into() }).await;
            let key = a.wait_joined().await;
            a.until_turn_ended(1).await;
            let mode_file = kael_orchestration::domain::leave::mode_file(state.path(), &key);
            std::fs::create_dir_all(mode_file.parent().unwrap()).unwrap();
            std::fs::write(&mode_file, mode).unwrap();
            let wire = serde_json::json!({ "running": 0, "ended": 1, "planner": "claude:claude-opus-5-5", "asked": [], "grill": "off", "noted_ms": 300, "pid": std::process::id(), "start": Value::Null, "cut_off": false });
            std::fs::write(state.path().join("workers/tasks").join(format!("{key}.json")), wire.to_string()).unwrap();
            a.until_turn_ended(1 + tries as u64).await;
            tokio::time::sleep(Duration::from_millis(900)).await;
            assert_eq!(collected.load(Ordering::SeqCst), tries, "{mode}");
        }
    }

    #[tokio::test]
    async fn a_mode_given_between_turns_reaches_the_workers_and_auto_settles_what_they_ask() {
        let state = kael_testkit::temp_folder::Dir::new();
        let (host, ..) = failing_host(state.path());
        let port = serve_host(host.clone()).await;
        let mut a = Terminal::open(port).await;
        a.send(&PartyCommand::Send { id: "c1".into(), text: "start".into() }).await;
        let key = a.wait_joined().await;
        a.until_turn_ended(1).await;
        let file = mode_file(state.path(), &key);
        host.open_task(&key, Some(Mode::Edit)).await.unwrap();
        assert!(!file.exists(), "no turn of it handed out work yet");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, "edit").unwrap();
        let desk = DeskFiles::new(state.path());
        desk.ask(&key, "w1", "g1");
        a.until_question("q1").await;
        let task = host.open_task(&key, Some(Mode::Auto)).await.unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "auto");
        for _ in 0..50 {
            if !task.questions.is_open("q1") {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert!(!task.questions.is_open("q1"), "auto mode waits for nobody");
        host.open_task(&key, Some(Mode::Ask)).await.unwrap();
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "ask");
    }

    #[tokio::test]
    async fn a_task_goes_on_in_the_mode_a_terminal_gives_and_keeps_it_over_a_restart() {
        let state = kael_testkit::temp_folder::Dir::new();
        let (host, ..) = failing_host(state.path());
        let task = host.create_task("/repo".into(), Mode::Ask, "start").await;
        assert_eq!(host.open_task(&task.key, None).await.unwrap().mode(), Mode::Ask, "no --mode: its own");
        let given = host.open_task(&task.key, Some(Mode::Auto)).await.unwrap();
        assert_eq!((given.mode(), Arc::ptr_eq(&given, &task)), (Mode::Auto, true));
        let (again, ..) = failing_host(state.path());
        assert_eq!(again.open_task(&task.key, None).await.unwrap().mode(), Mode::Auto);
        let (once_more, ..) = failing_host(state.path());
        assert_eq!(once_more.open_task(&task.key, Some(Mode::Plan)).await.unwrap().mode(), Mode::Plan);
    }

    #[tokio::test]
    async fn skipped_lists_and_runs_a_call_and_is_no_message_to_the_model() {
        use kael_approval::domain::auto_skip::{Refusal, Why};
        use kael_approval::domain::tool_input::{InputValue, ToolInput};
        let state = kael_testkit::temp_folder::Dir::new();
        let (host, _, skips) = failing_host(state.path());
        let task = host.create_task("/repo".into(), Mode::Auto, "start").await;
        let said = |n: u64| task.feed.join(0).missed.into_iter().find(|e| e.n == n).map(|e| e.event);
        assert!(matches!(said(task.skipped("").unwrap()), Some(PartyEvent::Note { text }) if text.starts_with("Nothing was skipped")));
        let input = ToolInput::from_fields(vec![("command".into(), InputValue::Text("git push --force".into()))]);
        let request = PermissionRequest { id: "1".into(), tool: "Bash".into(), summary: "git push --force".into(), input, blocked_path: None };
        skips.add(Skipped::of(&request, &Refusal::new(Why::CannotUndo, "overwrites commits")));
        DeskFiles::new(state.path()).skipped(&task.key, &Skipped::request("Bash", "npm publish").by_worker("Release"));
        for _ in 0..50 {
            if skips.rows().len() == 2 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        let Some(PartyEvent::Note { text }) = said(task.skipped("").unwrap()) else { panic!() };
        assert!(text.contains("1. Bash: git push --force\n   it overwrites commits") && text.contains("2. Bash (worker Release)"), "{text}");
        assert!(task.skipped("2").is_err() && task.skipped("7").is_err() && task.skipped("x").is_err());
        assert!(matches!(said(task.skipped("1").unwrap()), Some(PartyEvent::User { text }) if text == "/skipped 1"));
        assert_eq!([skipped_command("/skipped"), skipped_command(" /skipped 2 "), skipped_command("/skippedx"), skipped_command("see /skipped")], [Some(""), Some("2"), None, None]);
    }

    #[tokio::test]
    async fn resolved_task_suppresses_auto_collect_and_waiting_until_reopened() {
        let state = kael_testkit::temp_folder::Dir::new();
        let tasks_dir = state.path().join("workers").join("tasks");
        std::fs::create_dir_all(&tasks_dir).unwrap();
        let runs = Arc::new(AtomicUsize::new(0));

        struct SimpleCollector {
            key: String,
            tasks_dir: PathBuf,
            runs: Arc<AtomicUsize>,
        }

        impl TurnRunner for SimpleCollector {
            fn run<'a>(&'a mut self, prompt: &'a str, ui: &'a mut dyn Ui, _cancel: &'a Cancel) -> BoxFut<'a, (TurnStatus, String)> {
                let prompt = prompt.to_string();
                let tasks_file = self.tasks_dir.join(format!("{}.json", self.key));
                let runs = Arc::clone(&self.runs);
                Box::pin(async move {
                    runs.fetch_add(1, Ordering::SeqCst);
                    if prompt.starts_with(kael_session::domain::turn_record::CALL_BACK_MARK) {
                        let _ = std::fs::remove_file(&tasks_file);
                    }
                    ui.event(&Event::Text("ok".into()));
                    (TurnStatus::Answered, "ok".into())
                })
            }

            fn start_conversation(&mut self) -> String {
                self.key.clone()
            }
        }

        let make: MakeRunner = {
            let tasks_dir = tasks_dir.clone();
            let runs = Arc::clone(&runs);
            Arc::new(move |_, _| {
                let tasks_dir = tasks_dir.clone();
                let runs = Arc::clone(&runs);
                Box::pin(async move {
                    Box::new(SimpleCollector { key: "res-1".into(), tasks_dir, runs }) as Box<dyn TurnRunner>
                })
            })
        };
        let clock = Arc::new(AtomicU64::new(1_000));
        let host = PartyHost::with_state(make, Arc::new(move || clock.fetch_add(1, Ordering::SeqCst)), Some(state.path().to_path_buf()));
        let port = serve_host(host.clone()).await;

        let mut a = Terminal::open(port).await;
        a.send(&PartyCommand::Send { id: "c1".into(), text: "hi".into() }).await;
        let key = a.wait_joined().await;
        a.until_turn_ended(1).await;

        a.send(&PartyCommand::Resolve { id: "r1".into(), task: key.clone() }).await;
        a.until_board(|tasks| tasks.iter().any(|t| t.task == key && t.group == "resolved")).await;

        let desk = DeskFiles::new(state.path());
        desk.ask(&key, "w1", "g1");
        let wire = serde_json::json!({
            "running": 0, "ended": 1, "planner": "claude:claude-opus-5-5",
            "asked": [], "grill": "off", "noted_ms": 400, "pid": std::process::id(), "start": serde_json::Value::Null, "cut_off": false,
        });
        std::fs::write(tasks_dir.join(format!("{key}.json")), wire.to_string()).unwrap();

        tokio::time::sleep(Duration::from_millis(160)).await;
        assert_eq!(runs.load(Ordering::SeqCst), 1, "resolved task does not auto-collect");
        assert_eq!(PartyDoor::waiting(&host), 0, "resolved task does not count as waiting");
        assert_eq!(PartyDoor::busy(&host), 0, "resolved task does not count as busy");

        a.send(&PartyCommand::Reopen { id: "ro1".into(), task: key.clone() }).await;
        a.until_turn_ended(2).await;
        assert_eq!(runs.load(Ordering::SeqCst), 2, "reopening triggers auto-collect");
    }

    #[tokio::test]
    async fn dead_worker_server_reports_loss_collects_kept_work_and_notifier_can_query_host() {
        let state = kael_testkit::temp_folder::Dir::new();
        let tasks_dir = state.path().join("workers").join("tasks");
        std::fs::create_dir_all(&tasks_dir).unwrap();
        let host_slot: Arc<Mutex<Option<PartyHost>>> = Arc::default();
        let queried_status: Arc<Mutex<Vec<Option<String>>>> = Arc::default();

        struct CleanupCollector {
            key: String,
            tasks_dir: PathBuf,
        }

        impl TurnRunner for CleanupCollector {
            fn run<'a>(&'a mut self, prompt: &'a str, ui: &'a mut dyn Ui, _cancel: &'a Cancel) -> BoxFut<'a, (TurnStatus, String)> {
                let prompt = prompt.to_string();
                let tasks_file = self.tasks_dir.join(format!("{}.json", self.key));
                Box::pin(async move {
                    if prompt.starts_with(kael_session::domain::turn_record::CALL_BACK_MARK) {
                        let _ = std::fs::remove_file(&tasks_file);
                    }
                    ui.event(&Event::Text("done".into()));
                    (TurnStatus::Answered, "done".into())
                })
            }

            fn start_conversation(&mut self) -> String {
                self.key.clone()
            }
        }

        let make: MakeRunner = {
            let tasks_dir = tasks_dir.clone();
            Arc::new(move |_, _| {
                let tasks_dir = tasks_dir.clone();
                Box::pin(async move {
                    Box::new(CleanupCollector { key: "gone-1".into(), tasks_dir }) as Box<dyn TurnRunner>
                })
            })
        };
        let clock = Arc::new(AtomicU64::new(1_000));
        let notify: Notifier = {
            let host_slot = Arc::clone(&host_slot);
            let queried_status = Arc::clone(&queried_status);
            Arc::new(move |key, _title, _status| {
                let status = lock(&host_slot).as_ref().and_then(|h| h.task_status(key));
                lock(&queried_status).push(status);
            })
        };
        let host = PartyHost::with_state(make, Arc::new(move || clock.fetch_add(1, Ordering::SeqCst)), Some(state.path().to_path_buf()))
            .with_notifier(notify);
        *lock(&host_slot) = Some(host.clone());
        let port = serve_host(host.clone()).await;

        let mut a = Terminal::open(port).await;
        a.send(&PartyCommand::Send { id: "c1".into(), text: "hi".into() }).await;
        let key = a.wait_joined().await;
        a.until_turn_ended(1).await;
        drop(a);
        for _ in 0..50 {
            if lock(&host.inner.tasks).get(&key).is_some_and(|t| t.feed.terminals() == 0) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }

        let dead_wire = serde_json::json!({
            "running": 1, "ended": 1, "planner": "claude:claude-opus-5-5",
            "asked": [], "grill": "off", "noted_ms": 500, "pid": u32::MAX - 7, "start": 1, "cut_off": false,
        });
        std::fs::write(tasks_dir.join(format!("{key}.json")), dead_wire.to_string()).unwrap();

        for _ in 0..100 {
            if !lock(&queried_status).is_empty() && host.task_status(&key).as_deref() == Some("ready for review") {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(lock(&queried_status).as_slice(), [Some("ready for review".to_string())], "notifier queried host without deadlock");
        let mut b = Terminal::open(port).await;
        b.send(&PartyCommand::Open { id: "o1".into(), task: key }).await;
        b.wait_joined().await;
        b.until_turn_ended(2).await;
        assert!(b.events().iter().any(|e| matches!(&e.event, PartyEvent::Note { text } if text.contains("Worker server stopped"))));
    }

    #[tokio::test]
    async fn same_ms_task_creation_does_not_collide_and_adopts_unique_key() {
        let adopted: Arc<Mutex<Vec<String>>> = Arc::default();

        struct CollidingRunner {
            key: String,
            adopted: Arc<Mutex<Vec<String>>>,
        }

        impl TurnRunner for CollidingRunner {
            fn run<'a>(&'a mut self, _prompt: &'a str, ui: &'a mut dyn Ui, _cancel: &'a Cancel) -> BoxFut<'a, (TurnStatus, String)> {
                Box::pin(async move {
                    ui.event(&Event::Text("ok".into()));
                    (TurnStatus::Answered, "ok".into())
                })
            }

            fn start_conversation(&mut self) -> String {
                self.key.clone()
            }

            fn adopt_conversation_key(&mut self, _state: Option<&Path>, key: &str) {
                self.key = key.to_string();
                lock(&self.adopted).push(key.to_string());
            }
        }

        let make: MakeRunner = {
            let adopted = Arc::clone(&adopted);
            Arc::new(move |_, _| {
                let adopted = Arc::clone(&adopted);
                Box::pin(async move {
                    Box::new(CollidingRunner { key: "same-ms-1".into(), adopted }) as Box<dyn TurnRunner>
                })
            })
        };
        let clock = Arc::new(AtomicU64::new(1_000));
        let host = PartyHost::new(make, Arc::new(move || clock.fetch_add(1, Ordering::SeqCst)));
        let port = serve_host(host).await;

        let mut a = Terminal::open(port).await;
        a.send(&PartyCommand::NewTask { id: "n1".into(), dir: "/repo".into(), text: "first".into() }).await;
        let k1 = a.wait_joined().await;
        a.send(&PartyCommand::NewTask { id: "n2".into(), dir: "/repo".into(), text: "second".into() }).await;
        let k2 = a.wait_joined().await;
        assert_eq!(k1, "same-ms-1");
        assert_ne!(k1, k2);
        assert_eq!(lock(&adopted).as_slice(), [k2]);
    }

    struct Scheduled {
        host: PartyHost,
        port: u16,
        runs: Arc<AtomicUsize>,
        now: Arc<AtomicU64>,
        _state: kael_testkit::temp_folder::Dir,
        _config: kael_testkit::temp_folder::Dir,
        _project: kael_testkit::temp_folder::Dir,
    }

    async fn scheduled(file: Option<&str>) -> Scheduled {
        let (state, config, project) = (kael_testkit::temp_folder::Dir::new(), kael_testkit::temp_folder::Dir::new(), kael_testkit::temp_folder::Dir::new());
        if let Some(prompt) = file {
            let entry = serde_json::json!([{ "id": "deps", "dir": project.path(), "every": "1m", "prompt": prompt }]);
            std::fs::write(config.path().join(party_schedules::FILE), entry.to_string()).unwrap();
        }
        let runs = Arc::new(AtomicUsize::new(0));
        let now = Arc::new(AtomicU64::new(1_000_000));
        let clock = now.clone();
        let host = PartyHost::with_state(made_runner(Duration::from_millis(1), runs.clone()), Arc::new(move || clock.load(Ordering::SeqCst)), Some(state.path().to_path_buf()))
            .with_schedules(config.path().to_path_buf(), Duration::from_millis(20));
        PartyDoor::start(&host);
        let port = serve_host(host.clone()).await;
        Scheduled { host, port, runs, now, _state: state, _config: config, _project: project }
    }

    fn suggestion_of(tasks: &[BoardTask]) -> Option<BoardTask> {
        tasks.iter().find(|t| t.group == "suggested").cloned()
    }

    async fn answer_to(t: &mut Terminal, id: &str) -> Result<(), String> {
        loop {
            match t.next().await {
                PartyLine::Ack { id: got, .. } if got == id => return Ok(()),
                PartyLine::Refused { id: got, why } if got == id => return Err(why),
                _ => {}
            }
        }
    }

    #[tokio::test]
    async fn a_due_schedule_suggests_a_task_that_runs_nothing_until_one_terminal_accepts_it() {
        let d = scheduled(Some("Update the dependencies.")).await;
        assert!(PartyDoor::keeps_alive(&d.host), "a schedule keeps the daemon up");
        let (mut a, mut b) = (Terminal::open(d.port).await, Terminal::open(d.port).await);
        d.now.store(1_065_000, Ordering::SeqCst);
        let row = suggestion_of(&a.until_board(|t| suggestion_of(t).is_some()).await).unwrap();
        b.until_board(|t| suggestion_of(t).is_some()).await;
        assert_eq!((row.status.as_str(), row.prompt.as_deref()), ("suggested", Some("Update the dependencies.")));

        b.send(&PartyCommand::Open { id: "o1".into(), task: row.task.clone() }).await;
        assert_eq!(b.until_refused("o1").await, SUGGESTION_FIRST);
        b.send(&PartyCommand::Reopen { id: "r1".into(), task: row.task.clone() }).await;
        assert_eq!(b.until_refused("r1").await, SUGGESTION_FIRST);
        assert_eq!(d.runs.load(Ordering::SeqCst), 0, "nothing ran before accepting");

        a.send(&PartyCommand::Accept { id: "a1".into(), task: row.task.clone() }).await;
        b.send(&PartyCommand::Accept { id: "b1".into(), task: row.task.clone() }).await;
        let (won_a, won_b) = (answer_to(&mut a, "a1").await, answer_to(&mut b, "b1").await);
        assert!(won_a.is_ok() != won_b.is_ok(), "exactly one accept wins: {won_a:?} {won_b:?}");
        let loser = won_a.clone().err().or(won_b.clone().err()).unwrap();
        assert_eq!(loser, "already accepted");
        let winner = if won_a.is_ok() { &mut a } else { &mut b };
        assert_eq!(winner.wait_joined().await, row.task, "the task keeps the suggestion's key");
        winner.until_turn_ended(1).await;
        let users: Vec<String> = winner.events().into_iter().filter_map(|e| match e.event { PartyEvent::User { text } => Some(text), _ => None }).collect();
        assert_eq!(users, ["Update the dependencies."], "its text is the first and only message");
        assert_eq!(d.runs.load(Ordering::SeqCst), 1);
        let after = winner.until_board(|t| t.iter().any(|x| x.task == row.task && x.group == "important")).await;
        assert!(suggestion_of(&after).is_none());
    }

    #[tokio::test]
    async fn a_dismissed_suggestion_leaves_every_board_and_resolve_from_an_old_terminal_dismisses() {
        let d = scheduled(Some("Look at the logs.")).await;
        let (mut a, mut b) = (Terminal::open(d.port).await, Terminal::open(d.port).await);
        d.now.store(1_065_000, Ordering::SeqCst);
        let row = suggestion_of(&a.until_board(|t| suggestion_of(t).is_some()).await).unwrap();
        a.send(&PartyCommand::Resolve { id: "x1".into(), task: row.task.clone() }).await;
        assert_eq!(answer_to(&mut a, "x1").await, Ok(()));
        b.until_board(|t| t.iter().all(|x| x.task != row.task)).await;
        b.send(&PartyCommand::Accept { id: "a1".into(), task: row.task.clone() }).await;
        assert_eq!(b.until_refused("a1").await, "already dismissed");
        b.send(&PartyCommand::Dismiss { id: "d1".into(), task: "nope".into() }).await;
        assert_eq!(b.until_refused("d1").await, "task not found");
        assert_eq!(d.runs.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn without_a_schedules_file_nothing_is_suggested_and_the_daemon_may_rest() {
        let d = scheduled(None).await;
        let mut a = Terminal::open(d.port).await;
        d.now.store(9_000_000, Ordering::SeqCst);
        tokio::time::sleep(Duration::from_millis(80)).await;
        assert!(!PartyDoor::keeps_alive(&d.host));
        a.send(&PartyCommand::Accept { id: "a1".into(), task: "suggest-deps-1".into() }).await;
        assert_eq!(a.until_refused("a1").await, "task not found");
    }

    /// A runner maker that counts its calls and builds nothing until the test adds a permit,
    /// so a test can hold a terminal inside the slow part of opening or accepting a task.
    fn held_maker(made: Arc<AtomicUsize>, permits: Arc<tokio::sync::Semaphore>, runs: Arc<AtomicUsize>) -> MakeRunner {
        Arc::new(move |_, _| {
            let (made, permits, runs) = (made.clone(), permits.clone(), runs.clone());
            Box::pin(async move {
                made.fetch_add(1, Ordering::SeqCst);
                permits.acquire().await.expect("the test keeps the semaphore open").forget();
                Box::new(Pieces { gap: Duration::from_millis(1), runs }) as Box<dyn TurnRunner>
            })
        })
    }

    async fn until_made(made: &AtomicUsize, at_least: usize) {
        for _ in 0..500 {
            if made.load(Ordering::SeqCst) >= at_least {
                return;
            }
            tokio::time::sleep(Duration::from_millis(2)).await;
        }
        panic!("the runner was never asked for");
    }

    #[tokio::test]
    async fn two_terminals_opening_one_saved_task_at_once_build_one_task_not_two() {
        let state = kael_testkit::temp_folder::Dir::new();
        let row = TaskRow { key: "saved-1".into(), dir: "/repo".into(), title: "saved".into(), status: "ready for review".into(), group: "important".into(), updated_ms: 1 };
        task_db::upsert(state.path(), &row).unwrap();
        let (made, permits, runs) = (Arc::new(AtomicUsize::new(0)), Arc::new(tokio::sync::Semaphore::new(0)), Arc::new(AtomicUsize::new(0)));
        let host = PartyHost::with_state(held_maker(made.clone(), permits.clone(), runs), Arc::new(|| 5_000), Some(state.path().to_path_buf()));
        let port = serve_host(host.clone()).await;
        let (mut a, mut b) = (Terminal::open(port).await, Terminal::open(port).await);

        a.send(&PartyCommand::Open { id: "oa".into(), task: "saved-1".into() }).await;
        until_made(&made, 1).await;
        b.send(&PartyCommand::Open { id: "ob".into(), task: "saved-1".into() }).await;
        tokio::time::sleep(Duration::from_millis(50)).await;
        permits.add_permits(2);

        assert_eq!(a.wait_joined().await, "saved-1");
        assert_eq!(b.wait_joined().await, "saved-1");
        assert_eq!(made.load(Ordering::SeqCst), 1, "the second open waited for the first and took its task");
        assert_eq!(host.all().len(), 1);
    }

    #[tokio::test]
    async fn opening_a_suggestion_while_it_is_being_accepted_is_refused_and_one_task_runs() {
        let state = kael_testkit::temp_folder::Dir::new();
        let project = kael_testkit::temp_folder::Dir::new();
        let suggestion = task_db::NewSuggestion {
            key: "suggest-x-1".into(),
            dir: project.path().display().to_string(),
            title: "Weekly".into(),
            dedup: "schedule:x:1".into(),
            source: "schedule:x".into(),
            prompt: "Do the weekly thing.".into(),
            now_ms: 1,
        };
        assert!(task_db::suggest(state.path(), &suggestion).unwrap());
        let (made, permits, runs) = (Arc::new(AtomicUsize::new(0)), Arc::new(tokio::sync::Semaphore::new(0)), Arc::new(AtomicUsize::new(0)));
        let host = PartyHost::with_state(held_maker(made.clone(), permits.clone(), runs.clone()), Arc::new(|| 5_000), Some(state.path().to_path_buf()));
        let port = serve_host(host.clone()).await;
        let (mut a, mut b) = (Terminal::open(port).await, Terminal::open(port).await);

        a.send(&PartyCommand::Accept { id: "a1".into(), task: "suggest-x-1".into() }).await;
        until_made(&made, 1).await;
        b.send(&PartyCommand::Open { id: "o1".into(), task: "suggest-x-1".into() }).await;
        b.send(&PartyCommand::Accept { id: "b1".into(), task: "suggest-x-1".into() }).await;
        tokio::time::sleep(Duration::from_millis(50)).await;
        permits.add_permits(4);

        assert_eq!(answer_to(&mut a, "a1").await, Ok(()));
        assert_eq!(a.wait_joined().await, "suggest-x-1");
        a.until_turn_ended(1).await;
        let open = answer_to(&mut b, "o1").await;
        assert!(open == Err(SUGGESTION_FIRST.into()) || open.is_ok(), "an open during the accept waits, or sees the suggestion: {open:?}");
        assert_eq!(answer_to(&mut b, "b1").await, Err("already accepted".into()));
        assert_eq!(made.load(Ordering::SeqCst), 1, "one runner, one task");
        assert_eq!(runs.load(Ordering::SeqCst), 1, "the suggestion's text ran once");
        assert_eq!(host.all().len(), 1);
    }

    #[tokio::test]
    async fn a_terminal_that_joins_straight_into_a_suggestion_is_refused_and_nothing_is_built() {
        let d = scheduled(Some("Look at the logs.")).await;
        let mut a = Terminal::open(d.port).await;
        d.now.store(1_065_000, Ordering::SeqCst);
        let row = suggestion_of(&a.until_board(|t| suggestion_of(t).is_some()).await).unwrap();

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let host = d.host.clone();
        let key = row.task.clone();
        tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let (read, write) = stream.into_split();
            host.serve(PathBuf::from("/repo"), Some(key), PartyHello { after: 0, mode: "auto".into(), ..Default::default() }, BufReader::new(read), write).await;
        });
        let (read, _write) = TcpStream::connect(("127.0.0.1", port)).await.unwrap().into_split();
        let mut lines = BufReader::new(read).lines();
        let mut got = Vec::new();
        for _ in 0..3 {
            got.push(parse_line(&lines.next_line().await.unwrap().unwrap()).unwrap());
        }
        assert!(matches!(&got[0], PartyLine::Joined { task, .. } if task.is_empty()), "{got:?}");
        assert!(matches!(&got[1], PartyLine::Refused { id, why } if id.is_empty() && why == SUGGESTION_FIRST), "{got:?}");
        assert!(matches!(&got[2], PartyLine::Board { .. }), "{got:?}");
        assert!(d.host.task_status(&row.task).is_none(), "the suggestion was not opened");
        assert_eq!(d.runs.load(Ordering::SeqCst), 0);
    }

    /// Joins `key` on `host` with `hello` and returns the numbers of the events it missed: they
    /// come before the board.
    async fn numbers_sent(host: &PartyHost, key: &str, hello: PartyHello) -> Vec<u64> {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let (host, key) = (host.clone(), key.to_string());
        tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let (read, write) = stream.into_split();
            host.serve(PathBuf::from("/repo"), Some(key), hello, BufReader::new(read), write).await;
        });
        let (read, _write) = TcpStream::connect(("127.0.0.1", port)).await.unwrap().into_split();
        let mut lines = BufReader::new(read).lines();
        let mut sent = Vec::new();
        loop {
            let text = tokio::time::timeout(Duration::from_secs(5), lines.next_line()).await.expect("a line in time").unwrap().unwrap();
            match parse_line(&text).unwrap() {
                PartyLine::Event(e) if !matches!(e.event, PartyEvent::Terminals { .. }) => sent.push(e.n),
                PartyLine::Board { .. } => return sent,
                _ => {}
            }
        }
    }

    #[tokio::test]
    async fn a_terminal_back_from_another_daemon_run_gets_every_event_since_the_numbers_started_over() {
        let runs = Arc::new(AtomicUsize::new(0));
        let host = PartyHost::new(made_runner(Duration::from_millis(1), runs), Arc::new(|| 5_000)).with_epoch("run-2");
        let port = serve_host(host.clone()).await;
        let mut a = Terminal::open(port).await;
        a.send(&PartyCommand::NewTask { id: "n1".into(), dir: "/repo".into(), text: "hello".into() }).await;
        let key = a.wait_joined().await;
        a.until_turn_ended(1).await;
        let joined_epoch = a.seen.iter().find_map(|l| match l { PartyLine::Joined { task, epoch, .. } if *task == key => Some(epoch.clone()), _ => None });
        assert_eq!(joined_epoch.as_deref(), Some("run-2"), "joined names the daemon run");
        a.until_board(|t| t.iter().any(|x| x.task == key && x.status == "ready for review")).await;

        let hello = |epoch: &str| PartyHello { after: 3, mode: "auto".into(), epoch: epoch.into(), ..Default::default() };
        let all = numbers_sent(&host, &key, PartyHello { after: 0, mode: "auto".into(), epoch: "run-2".into(), ..Default::default() }).await;
        assert!(all.iter().filter(|n| **n > 3).count() >= 2, "{all:?}");
        let from_old_run = numbers_sent(&host, &key, hello("run-1")).await;
        assert_eq!(from_old_run, all, "another run's numbers mean nothing here: everything again, once");
        let same_run = numbers_sent(&host, &key, hello("run-2")).await;
        assert_eq!(same_run, all.iter().copied().filter(|n| *n > 3).collect::<Vec<_>>());
        let older_terminal = numbers_sent(&host, &key, hello("")).await;
        assert_eq!(older_terminal, same_run, "a terminal that sends no epoch is served as before");
    }

    #[tokio::test]
    async fn a_command_that_cannot_be_read_is_refused_when_it_has_an_id_and_skipped_when_not() {
        let d = daemon(Duration::from_millis(1)).await;
        let mut a = Terminal::open(d.port).await;
        let junk = [
            r#"{"v":1,"type":"zap"}"#,
            r#"{"v":2,"type":"zap","id":"v2"}"#,
            r#"{"v":1,"type":"zap","id":"z1"}"#,
            r#"{"v":1,"type":"answer","id":"m1","question":"","choice":"x"}"#,
        ];
        a.write.write_all(format!("{}\n", junk.join("\n")).as_bytes()).await.unwrap();
        assert_eq!(answer_to(&mut a, "z1").await, Err("unknown command".into()));
        assert_eq!(answer_to(&mut a, "m1").await, Err("malformed command".into()));
        let ids: Vec<&str> = a.seen.iter().filter_map(|l| match l { PartyLine::Refused { id, .. } => Some(id.as_str()), _ => None }).collect();
        assert_eq!(ids, ["z1", "m1"], "a line without an id, or of another version, is skipped");
    }

    struct NamingRunner {
        key: String,
        wants: Arc<AtomicBool>,
        naming_calls: Arc<AtomicUsize>,
        gate: Option<Arc<tokio::sync::Notify>>,
        fail_first: bool,
        generated: &'static str,
    }

    impl TurnRunner for NamingRunner {
        fn run<'a>(&'a mut self, prompt: &'a str, ui: &'a mut dyn Ui, _cancel: &'a Cancel) -> BoxFut<'a, (TurnStatus, String)> {
            Box::pin(async move {
                let answer = format!("done: {prompt}");
                ui.event(&Event::Text(answer.clone()));
                (TurnStatus::Answered, answer)
            })
        }

        fn start_conversation(&mut self) -> String {
            self.key.clone()
        }

        fn name_from_first_message(&mut self, message: &str) -> Option<String> {
            kael_session::domain::session_name::provisional_name(message)
        }

        fn wants_session_name(&self) -> bool {
            self.wants.load(Ordering::SeqCst)
        }

        fn start_naming(&self) -> Option<BoxFut<'static, Box<dyn std::any::Any + Send>>> {
            if !self.wants_session_name() {
                return None;
            }
            let n = self.naming_calls.fetch_add(1, Ordering::SeqCst) + 1;
            let gate = self.gate.clone();
            let result = if self.fail_first && n == 1 { None } else { Some(self.generated.to_string()) };
            Some(Box::pin(async move {
                if let Some(gate) = gate {
                    gate.notified().await;
                }
                Box::new(result) as Box<dyn std::any::Any + Send>
            }))
        }

        fn take_naming(&mut self, done: Box<dyn std::any::Any + Send>) -> Option<String> {
            let result = done.downcast::<Option<String>>().ok()?;
            if result.is_some() {
                self.wants.store(false, Ordering::SeqCst);
            }
            *result
        }
    }

    #[tokio::test]
    async fn task_auto_renames_from_first_message_and_after_first_answered_turn() {
        let state = kael_testkit::temp_folder::Dir::new();
        let project = kael_testkit::temp_folder::Dir::new();
        let wants = Arc::new(AtomicBool::new(true));
        let naming_calls = Arc::new(AtomicUsize::new(0));
        let gate = Arc::new(tokio::sync::Notify::new());
        let notifications = Arc::new(Mutex::new(Vec::<(String, String, String)>::new()));
        let make: MakeRunner = {
            let (wants, naming_calls, gate) = (wants.clone(), naming_calls.clone(), gate.clone());
            Arc::new(move |_, _| {
                let (wants, naming_calls, gate) = (wants.clone(), naming_calls.clone(), gate.clone());
                Box::pin(async move {
                    Box::new(NamingRunner {
                        key: "task-rename-1".into(),
                        wants,
                        naming_calls,
                        gate: Some(gate),
                        fail_first: false,
                        generated: "Parser fix",
                    }) as Box<dyn TurnRunner>
                })
            })
        };
        let notifier: Notifier = {
            let notifications = notifications.clone();
            Arc::new(move |key, title, status| {
                lock(&notifications).push((key.to_string(), title.to_string(), status.to_string()));
            })
        };
        let host = PartyHost::with_state(make, Arc::new(|| 5_000), Some(state.path().to_path_buf())).with_notifier(notifier);
        let port = serve_host(host.clone()).await;
        let mut watcher = Terminal::open(port).await;

        let task = host.create_task(project.path().to_path_buf(), Mode::Auto, "please fix the parser").await;
        task.send("please fix the parser".into());
        watcher.until_board(|tasks| tasks.iter().any(|t| t.task == "task-rename-1" && t.title == "Fix the parser")).await;

        watcher.until_board(|tasks| tasks.iter().any(|t| t.task == "task-rename-1" && t.status == "ready for review")).await;
        assert_eq!(task_db::get(state.path(), "task-rename-1").unwrap().unwrap().title, "Fix the parser");

        gate.notify_one();
        watcher.until_board(|tasks| tasks.iter().any(|t| t.task == "task-rename-1" && t.title == "Parser fix")).await;
        assert_eq!(task_db::get(state.path(), "task-rename-1").unwrap().unwrap().title, "Parser fix");
        assert_eq!(naming_calls.load(Ordering::SeqCst), 1);
        assert_eq!(
            lock(&notifications).as_slice(),
            &[("task-rename-1".into(), "Fix the parser".into(), "ready for review".into())],
            "renaming must not re-fire desktop notifications",
        );

        task.send("thanks".into());
        watcher.until_board(|tasks| tasks.iter().any(|t| t.task == "task-rename-1" && t.status == "ready for review")).await;
        tokio::time::sleep(Duration::from_millis(30)).await;
        assert_eq!(naming_calls.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn naming_failure_does_not_spin_and_retries_after_next_answered_turn() {
        let project = kael_testkit::temp_folder::Dir::new();
        let wants = Arc::new(AtomicBool::new(true));
        let naming_calls = Arc::new(AtomicUsize::new(0));
        let make: MakeRunner = {
            let (wants, naming_calls) = (wants.clone(), naming_calls.clone());
            Arc::new(move |_, _| {
                let (wants, naming_calls) = (wants.clone(), naming_calls.clone());
                Box::pin(async move {
                    Box::new(NamingRunner {
                        key: "task-retry-1".into(),
                        wants,
                        naming_calls,
                        gate: None,
                        fail_first: true,
                        generated: "Retry naming",
                    }) as Box<dyn TurnRunner>
                })
            })
        };
        let host = PartyHost::new(make, Arc::new(|| 5_000));
        let port = serve_host(host.clone()).await;
        let mut a = Terminal::open(port).await;

        let task = host.create_task(project.path().to_path_buf(), Mode::Auto, "hello").await;
        task.send("hello".into());
        a.until_board(|tasks| tasks.iter().any(|t| t.task == "task-retry-1" && t.title == "hello" && t.status == "ready for review")).await;
        tokio::time::sleep(Duration::from_millis(40)).await;
        assert_eq!(naming_calls.load(Ordering::SeqCst), 1, "a failed naming attempt must not spin");

        task.send("second turn".into());
        a.until_board(|tasks| tasks.iter().any(|t| t.task == "task-retry-1" && t.title == "Retry naming")).await;
        assert_eq!(naming_calls.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn live_summary_question_todos_and_board_commands_work_without_extra_notifications() {
        let state = kael_testkit::temp_folder::Dir::new();
        let config = kael_testkit::temp_folder::Dir::new();
        let project = kael_testkit::temp_folder::Dir::new();
        let sched_json = serde_json::json!([{
            "id": "deps",
            "title": "Deps check",
            "dir": project.path(),
            "every": "1d",
            "prompt": "Check outdated crates."
        }]);
        std::fs::write(config.path().join(party_schedules::FILE), sched_json.to_string()).unwrap();

        let notifications: Arc<Mutex<Vec<(String, String)>>> = Arc::default();
        let gate_tool = Arc::new(tokio::sync::Notify::new());
        struct RichRunner {
            key: String,
            gate_tool: Arc<tokio::sync::Notify>,
        }
        impl TurnRunner for RichRunner {
            fn run<'a>(&'a mut self, prompt: &'a str, ui: &'a mut dyn Ui, _cancel: &'a Cancel) -> BoxFut<'a, (TurnStatus, String)> {
                let prompt = prompt.to_string();
                let gate = Arc::clone(&self.gate_tool);
                Box::pin(async move {
                    if prompt == "work" {
                        ui.event(&Event::Todos(vec![
                            kael_backend::Todo { text: "Inspect".into(), state: kael_backend::TodoState::Done },
                            kael_backend::Todo { text: "Patch".into(), state: kael_backend::TodoState::Doing },
                        ]));
                        ui.event(&Event::Thinking("planning patch".into()));
                        ui.event(&Event::Tool("Bash cargo check".into()));
                        gate.notified().await;
                        let req = PermissionRequest { id: "p1".into(), tool: "Bash".into(), summary: "Run cargo test?".into(), input: Default::default(), blocked_path: None };
                        let offer: Offer = Ok(Always { rules: vec![], folder: None });
                        let dec = ui.ask_permission(&req, &offer).await;
                        let reply = match dec {
                            Some(Decision::Allow) => "Tests passed.",
                            _ => "Denied.",
                        };
                        ui.event(&Event::Text(reply.into()));
                        return (TurnStatus::Answered, reply.into());
                    }
                    let reply = format!("Follow-up: {prompt}");
                    ui.event(&Event::Text(reply.clone()));
                    (TurnStatus::Answered, reply)
                })
            }
            fn start_conversation(&mut self) -> String {
                self.key.clone()
            }
        }

        let make: MakeRunner = {
            let gate_tool = Arc::clone(&gate_tool);
            Arc::new(move |_, _| {
                let gate_tool = Arc::clone(&gate_tool);
                Box::pin(async move { Box::new(RichRunner { key: "rich-1".into(), gate_tool }) as Box<dyn TurnRunner> })
            })
        };
        let notify: Notifier = {
            let notifications = Arc::clone(&notifications);
            Arc::new(move |key, _title, status| {
                lock(&notifications).push((key.to_string(), status.to_string()));
            })
        };
        let host = PartyHost::with_state(make, Arc::new(|| 9_000), Some(state.path().to_path_buf()))
            .with_schedules(config.path().to_path_buf(), Duration::from_millis(20))
            .with_notifier(notify);
        PartyDoor::start(&host);
        let port = serve_host(host.clone()).await;

        let mut board_only = Terminal::open(port).await;
        loop {
            if let PartyLine::Schedules { schedules } = board_only.next().await {
                assert_eq!(schedules.len(), 1);
                assert_eq!(schedules[0].id, "deps");
                assert_eq!(schedules[0].every, "1d");
                break;
            }
        }

        let mut runner_term = Terminal::open(port).await;
        runner_term.send(&PartyCommand::NewTask { id: "nt".into(), dir: project.path().display().to_string(), text: "work".into() }).await;
        let key = runner_term.wait_joined().await;
        assert_eq!(key, "rich-1");

        let working = board_only
            .until_board(|tasks| {
                tasks.iter().any(|t| t.task == "rich-1" && t.todos.len() == 2 && t.summary.as_deref() == Some("Bash cargo check"))
            })
            .await;
        let row = working.iter().find(|t| t.task == "rich-1").unwrap();
        assert_eq!(row.todos[1].state, kael_backend::TodoState::Doing);
        assert!(lock(&notifications).is_empty(), "live tool/todo updates must not trigger notifications");

        gate_tool.notify_one();
        let waiting = board_only
            .until_board(|tasks| tasks.iter().any(|t| t.task == "rich-1" && t.status == "waiting for you" && t.question.is_some()))
            .await;
        let q = waiting.iter().find(|t| t.task == "rich-1").unwrap().question.as_ref().unwrap();
        assert_eq!(q.summary, "Run cargo test?");

        board_only
            .send(&PartyCommand::AnswerTask {
                id: "ans1".into(),
                task: "rich-1".into(),
                question: q.id.clone(),
                choice: "allow".into(),
            })
            .await;
        assert_eq!(answer_to(&mut board_only, "ans1").await, Ok(()));

        let ready = board_only
            .until_board(|tasks| {
                tasks.iter().any(|t| t.task == "rich-1" && t.status == "ready for review" && t.question.is_none() && t.summary.as_deref() == Some("Tests passed."))
            })
            .await;
        assert!(ready.iter().any(|t| t.task == "rich-1"));

        board_only.send(&PartyCommand::SendTask { id: "st1".into(), task: "rich-1".into(), text: "more".into() }).await;
        assert_eq!(answer_to(&mut board_only, "st1").await, Ok(()));
        assert!(!board_only.seen.iter().any(|l| matches!(l, PartyLine::Joined { task, .. } if !task.is_empty())), "SendTask must not attach board_only to the task");
        board_only
            .until_board(|tasks| tasks.iter().any(|t| t.task == "rich-1" && t.summary.as_deref() == Some("Follow-up: more")))
            .await;
    }

    #[tokio::test]
    async fn rename_command_supports_explicit_title_and_model_generated_rename() {
        let state = kael_testkit::temp_folder::Dir::new();
        let explicit_saved: Arc<Mutex<Vec<String>>> = Arc::default();
        struct RenameRunner {
            key: String,
            explicit_saved: Arc<Mutex<Vec<String>>>,
        }
        impl TurnRunner for RenameRunner {
            fn run<'a>(&'a mut self, _prompt: &'a str, ui: &'a mut dyn Ui, _cancel: &'a Cancel) -> BoxFut<'a, (TurnStatus, String)> {
                Box::pin(async move {
                    ui.event(&Event::Text("done".into()));
                    (TurnStatus::Answered, "done".into())
                })
            }
            fn start_conversation(&mut self) -> String {
                self.key.clone()
            }
            fn set_explicit_name(&mut self, name: &str) {
                lock(&self.explicit_saved).push(name.to_string());
            }
            fn start_asked_naming(&self) -> Option<BoxFut<'static, AskedNameResult>> {
                Some(Box::pin(async { Ok((Box::new(()) as Box<dyn std::any::Any + Send>, "Fresh generated title".into())) }))
            }
        }
        let make: MakeRunner = {
            let explicit_saved = Arc::clone(&explicit_saved);
            Arc::new(move |_, _| {
                let explicit_saved = Arc::clone(&explicit_saved);
                Box::pin(async move { Box::new(RenameRunner { key: "rn-1".into(), explicit_saved }) as Box<dyn TurnRunner> })
            })
        };
        let host = PartyHost::with_state(make, Arc::new(|| 1_000), Some(state.path().to_path_buf()));
        let port = serve_host(host).await;
        let mut a = Terminal::open(port).await;
        a.send(&PartyCommand::NewTask { id: "nt".into(), dir: "/repo".into(), text: "hello".into() }).await;
        assert_eq!(a.wait_joined().await, "rn-1");
        a.until_board(|tasks| tasks.iter().any(|t| t.task == "rn-1" && t.status == "ready for review")).await;

        a.send(&PartyCommand::Rename { id: "r1".into(), task: "rn-1".into(), title: Some("Custom title".into()) }).await;
        assert_eq!(answer_to(&mut a, "r1").await, Ok(()));
        a.until_board(|tasks| tasks.iter().any(|t| t.task == "rn-1" && t.title == "Custom title")).await;

        a.send(&PartyCommand::Rename { id: "r2".into(), task: "rn-1".into(), title: None }).await;
        assert_eq!(answer_to(&mut a, "r2").await, Ok(()));
        a.until_board(|tasks| tasks.iter().any(|t| t.task == "rn-1" && t.title == "Fresh generated title")).await;
        assert_eq!(lock(&explicit_saved).as_slice(), ["Custom title"]);
    }

    #[tokio::test]
    async fn failed_turn_sets_failed_status_and_valid_ntfy_url_blocks_bad_schemes() {
        assert_eq!(valid_ntfy_url("https://ntfy.sh/kael"), Some("https://ntfy.sh/kael".into()));
        assert_eq!(valid_ntfy_url("file:///etc/passwd"), None);
        assert_eq!(valid_ntfy_url("https://ntfy.sh/a\r\nX-Inject: 1"), None);
        assert_eq!(sanitize_header_value("t1\r\nEvil: yes"), "t1Evil: yes");

        struct FailRunner;
        impl TurnRunner for FailRunner {
            fn run<'a>(&'a mut self, _prompt: &'a str, _ui: &'a mut dyn Ui, _cancel: &'a Cancel) -> BoxFut<'a, (TurnStatus, String)> {
                Box::pin(async { (TurnStatus::Failed, "boom".into()) })
            }
            fn start_conversation(&mut self) -> String {
                "fail-1".into()
            }
        }
        let make: MakeRunner = Arc::new(|_, _| Box::pin(async { Box::new(FailRunner) as Box<dyn TurnRunner> }));
        let host = PartyHost::with_state(make, Arc::new(|| 1_000), None);
        let port = serve_host(host).await;
        let mut a = Terminal::open(port).await;
        a.send(&PartyCommand::NewTask { id: "nt".into(), dir: "/repo".into(), text: "run".into() }).await;
        assert_eq!(a.wait_joined().await, "fail-1");
        a.until_board(|tasks| tasks.iter().any(|t| t.task == "fail-1" && t.status == "failed")).await;
    }

    #[tokio::test]
    async fn everything_coordinator_can_orchestrate_other_party_chats_end_to_end() {
        let state = kael_testkit::temp_folder::Dir::new();
        let repo = kael_testkit::temp_folder::Dir::new();
        let modes_seen: Arc<Mutex<Vec<Mode>>> = Arc::new(Mutex::new(Vec::new()));
        let runs = Arc::new(AtomicUsize::new(0));
        let make: MakeRunner = {
            let modes_seen = Arc::clone(&modes_seen);
            let runs = Arc::clone(&runs);
            Arc::new(move |_, mode| {
                let modes_seen = Arc::clone(&modes_seen);
                let runs = Arc::clone(&runs);
                Box::pin(async move {
                    lock(&modes_seen).push(mode);
                    Box::new(Pieces { gap: Duration::from_millis(5), runs }) as Box<dyn TurnRunner>
                })
            })
        };
        let clock = Arc::new(AtomicU64::new(1_000));
        let host = PartyHost::with_state(make, Arc::new(move || clock.fetch_add(1, Ordering::SeqCst)), Some(state.path().to_path_buf()));
        let port = serve_host(host.clone()).await;

        assert!(host.control("unknown-key", repo.path()).is_none(), "non-party conversations must not get PartyControl");

        let mut term = Terminal::open(port).await;
        term.send(&PartyCommand::Open { id: "open-e".into(), task: EVERYTHING_KEY.into() }).await;
        assert_eq!(term.wait_joined().await, EVERYTHING_KEY);
        term.send(&PartyCommand::SetMode { id: "m1".into(), task: EVERYTHING_KEY.into(), mode: "edit".into() }).await;
        assert_eq!(answer_to(&mut term, "m1").await, Ok(()));

        assert!(host.control(EVERYTHING_KEY, repo.path()).is_none(), "idle party chat must not grant PartyControl until a turn is actively working");
        let ev_task = lock(&host.inner.tasks).get(EVERYTHING_KEY).cloned().unwrap();
        ev_task.working.fetch_add(1, Ordering::SeqCst);
        let ev_dir = ev_task.dir.clone();
        assert!(host.control(EVERYTHING_KEY, Path::new("/tmp")).is_none(), "mismatched directory must not grant PartyControl");
        assert!(host.control(EVERYTHING_KEY, &ev_dir).is_some(), "active turn in matching dir gets PartyControl");
        ev_task.working.fetch_sub(1, Ordering::SeqCst);

        let ctrl = control::PartyTaskControl::new(host.clone(), EVERYTHING_KEY.into(), repo.path().to_path_buf());
        use kael_orchestration::application::ports::PartyControl as _;

        let started = ctrl.start("audit authentication".into(), None, Some("Auth Audit".into())).await.unwrap();
        assert!(started.contains("Auth Audit") && started.contains("edit mode"), "{started}");
        let child_key = started.split('[').nth(1).and_then(|s| s.split(']').next()).unwrap().to_string();
        assert_ne!(child_key, EVERYTHING_KEY);
        assert_eq!(*lock(&modes_seen).last().unwrap(), Mode::Edit, "party_start must inherit caller's permission mode");

        let waited = ctrl.wait(Some(vec![child_key.clone()]), Some(Duration::from_secs(5)), false).await.unwrap();
        assert!(waited.contains(&child_key) && waited.contains("ready for review"), "{waited}");

        let listed = ctrl.list().await.unwrap();
        assert!(listed.contains("(this chat)") && listed.contains("edit mode") && listed.contains("Auth Audit") && listed.contains(&child_key), "{listed}");

        let read = ctrl.read(child_key.clone(), 10).await.unwrap();
        assert!(read.contains("mode: edit") && read.contains("user: audit authentication") && read.contains("assistant: You said: audit authentication."), "{read}");

        let sent = ctrl.send(child_key.clone(), "check rate limits".into()).await.unwrap();
        assert!(sent.contains(&child_key), "{sent}");
        let waited2 = ctrl.wait(Some(vec![child_key.clone()]), Some(Duration::from_secs(5)), false).await.unwrap();
        assert!(waited2.contains("ready for review"), "{waited2}");
        let read2 = ctrl.read(child_key.clone(), 10).await.unwrap();
        assert!(read2.contains("check rate limits"), "{read2}");

        let child_ctrl = control::PartyTaskControl::new(host.clone(), child_key.clone(), repo.path().to_path_buf());
        assert!(child_ctrl.stop(EVERYTHING_KEY.into()).await.is_err(), "other chats must not stop Everything");
        assert!(child_ctrl.resolve(EVERYTHING_KEY.into()).await.is_err(), "other chats must not resolve Everything");

        let resolved = ctrl.resolve(child_key.clone()).await.unwrap();
        assert!(resolved.contains("resolved"), "{resolved}");
        let list_after = ctrl.list().await.unwrap();
        assert!(list_after.contains("(resolved, resolved, edit mode)"), "{list_after}");

        term.send(&PartyCommand::Resolve { id: "res-e".into(), task: EVERYTHING_KEY.into() }).await;
        assert_eq!(answer_to(&mut term, "res-e").await, Ok(()));
        let reopened = host.open_or_create_everything(repo.path(), None, Mode::Ask).await.unwrap();
        assert_eq!(lock(&reopened.meta).group, "important", "reopening Everything must unresolve it");
    }

    #[tokio::test]
    async fn party_control_enforces_self_guard_suggestion_guard_mode_ceiling_dir_safety_and_cap() {
        use kael_orchestration::application::ports::PartyControl as _;

        let state = kael_testkit::temp_folder::Dir::new();
        let repo = kael_testkit::temp_folder::Dir::new();
        let other_repo = kael_testkit::temp_folder::Dir::new();
        let runs = Arc::new(AtomicUsize::new(0));
        let make = made_runner(Duration::from_secs(30), runs);
        let clock = Arc::new(AtomicU64::new(1_000));
        let host = PartyHost::with_state(make, Arc::new(move || clock.fetch_add(1, Ordering::SeqCst)), Some(state.path().to_path_buf()));

        let _ev = host.open_or_create_everything(repo.path(), Some(Mode::Edit), Mode::Edit).await.unwrap();
        let ctrl = control::PartyTaskControl::new(host.clone(), EVERYTHING_KEY.into(), repo.path().to_path_buf());

        assert!(ctrl.send(EVERYTHING_KEY.into(), "loop".into()).await.is_err());
        assert!(ctrl.wait(Some(vec![EVERYTHING_KEY.into()]), Some(Duration::from_secs(1)), false).await.is_err());
        assert!(ctrl.stop(EVERYTHING_KEY.into()).await.is_err());
        assert!(ctrl.resolve(EVERYTHING_KEY.into()).await.is_err());

        let state_err = ctrl.start("sneak".into(), Some(state.path().display().to_string()), None).await.unwrap_err();
        assert!(state_err.contains("state directory"), "{state_err}");
        let root_err = ctrl.start("sneak".into(), Some("/".into()), None).await.unwrap_err();
        assert!(root_err.contains("root folder"), "{root_err}");

        let outside = ctrl.start("other repo job".into(), Some(other_repo.path().display().to_string()), None).await.unwrap();
        assert!(outside.contains("ask mode"), "spawning outside caller's folder must clamp Edit down to Ask: {outside}");
        let outside_key = outside.split('[').nth(1).and_then(|s| s.split(']').next()).unwrap().to_string();

        let auto_task = host.create_task(repo.path().to_path_buf(), Mode::Auto, "privileged").await;
        let esc_err = ctrl.send(auto_task.key.clone(), "run unattended".into()).await.unwrap_err();
        assert!(esc_err.contains("higher than this chat's edit mode"), "Edit chat must not steer Auto chat: {esc_err}");
        assert!(ctrl.resolve(auto_task.key.clone()).await.is_err(), "Edit chat must not resolve Auto chat");
        host.update_meta(&auto_task, |meta| meta.group = "resolved".into());
        let _ = ctrl.resolve(outside_key).await;

        task_db::suggest(
            state.path(),
            &task_db::NewSuggestion {
                key: "sug-1".into(),
                dedup: "sug-1".into(),
                source: "nightly".into(),
                dir: repo.path().display().to_string(),
                title: "Suggested job".into(),
                prompt: "do nightly".into(),
                now_ms: 1_000,
            },
        )
        .unwrap();
        let send_sug = ctrl.send("sug-1".into(), "go".into()).await.unwrap_err();
        assert!(send_sug.contains("suggestion"), "{send_sug}");
        let res_sug = ctrl.resolve("sug-1".into()).await.unwrap_err();
        assert!(res_sug.contains("suggestion"), "{res_sug}");
        let read_sug = ctrl.read("sug-1".into(), 5).await.unwrap();
        assert!(read_sug.contains("waiting for user to accept") && read_sug.contains("do nightly"), "{read_sug}");

        let mut keys = Vec::new();
        for i in 0..10 {
            let started = ctrl.start(format!("long job {i}"), None, None).await.unwrap();
            let k = started.split('[').nth(1).and_then(|s| s.split(']').next()).unwrap().to_string();
            keys.push(k);
        }
        let capped = ctrl.start("one too many".into(), None, None).await.unwrap_err();
        assert!(capped.contains("too many party chats already working"), "{capped}");

        let stopped = ctrl.stop(keys[0].clone()).await.unwrap();
        assert!(stopped.contains("stopped"), "{stopped}");
        for k in keys {
            let _ = ctrl.resolve(k).await;
        }
    }

    #[tokio::test]
    async fn party_wait_returns_immediately_when_target_is_waiting_for_user_permission() {
        use kael_orchestration::application::ports::PartyControl as _;

        let repo = kael_testkit::temp_folder::Dir::new();
        let runs = Arc::new(AtomicUsize::new(0));
        let make: MakeRunner = Arc::new(move |_, _| {
            let runs = Arc::clone(&runs);
            Box::pin(async move { Box::new(Asker { runs }) as Box<dyn TurnRunner> })
        });
        let clock = Arc::new(AtomicU64::new(1_000));
        let host = PartyHost::new(make, Arc::new(move || clock.fetch_add(1, Ordering::SeqCst)));
        let _ev = host.open_or_create_everything(repo.path(), Some(Mode::Ask), Mode::Ask).await.unwrap();
        let ctrl = control::PartyTaskControl::new(host.clone(), EVERYTHING_KEY.into(), repo.path().to_path_buf());

        let started = ctrl.start("ask".into(), None, Some("Needs Permission".into())).await.unwrap();
        let child_key = started.split('[').nth(1).and_then(|s| s.split(']').next()).unwrap().to_string();

        let t0 = std::time::Instant::now();
        let waited = ctrl.wait(Some(vec![child_key.clone()]), Some(Duration::from_secs(30)), false).await.unwrap();
        assert!(t0.elapsed() < Duration::from_secs(5), "party_wait must return immediately on waiting for you, took {:?}", t0.elapsed());
        assert!(waited.contains("waiting for you") && waited.contains("waiting on user (Bash)"), "{waited}");

        let send_waiting = ctrl.send(child_key.clone(), "keep going".into()).await.unwrap_err();
        assert!(send_waiting.contains("waiting for the user"), "party_send must refuse task blocked on user question: {send_waiting}");

        let _ = ctrl.resolve(child_key).await;
    }

    #[tokio::test]
    async fn party_control_enforces_plan_mode_and_stop_resolve_privilege_and_everything_title_survives_restart() {
        use kael_orchestration::application::ports::PartyControl as _;

        let state = kael_testkit::temp_folder::Dir::new();
        let repo = kael_testkit::temp_folder::Dir::new();
        let runs = Arc::new(AtomicUsize::new(0));
        let make = made_runner(Duration::from_millis(5), runs);
        let clock = Arc::new(AtomicU64::new(1_000));
        let host = PartyHost::with_state(make, Arc::new(move || clock.fetch_add(1, Ordering::SeqCst)), Some(state.path().to_path_buf()));

        let ev = host.open_or_create_everything(repo.path(), Some(Mode::Plan), Mode::Plan).await.unwrap();
        let auto_task = host.create_task(repo.path().to_path_buf(), Mode::Auto, "privileged").await;
        let ctrl = control::PartyTaskControl::new(host.clone(), EVERYTHING_KEY.into(), repo.path().to_path_buf());

        assert!(ctrl.start("nope".into(), None, None).await.unwrap_err().contains("Plan mode"));
        assert!(ctrl.send(auto_task.key.clone(), "nope".into()).await.unwrap_err().contains("Plan mode"));
        assert!(ctrl.stop(auto_task.key.clone()).await.unwrap_err().contains("Plan mode"));
        assert!(ctrl.resolve(auto_task.key.clone()).await.unwrap_err().contains("Plan mode"));

        ev.change_mode(Mode::Ask);
        assert!(ctrl.send("does-not-exist".into(), "hi".into()).await.unwrap_err().contains("not found"));
        assert!(ctrl.stop(auto_task.key.clone()).await.unwrap_err().contains("higher than this chat's ask mode"));
        assert!(ctrl.resolve(auto_task.key.clone()).await.unwrap_err().contains("higher than this chat's ask mode"));
        if Path::new("/etc").is_dir() {
            assert!(ctrl.start("bad".into(), Some("/etc".into()), None).await.unwrap_err().contains("system folder"));
        }

        struct AutoRenamer;
        impl TurnRunner for AutoRenamer {
            fn run<'a>(&'a mut self, _prompt: &'a str, ui: &'a mut dyn Ui, _cancel: &'a Cancel) -> BoxFut<'a, (TurnStatus, String)> {
                Box::pin(async move {
                    ui.event(&Event::Text("ok".into()));
                    (TurnStatus::Answered, "ok".into())
                })
            }
            fn wants_session_name(&self) -> bool {
                true
            }
            fn start_naming(&self) -> Option<BoxFut<'static, Box<dyn std::any::Any + Send>>> {
                Some(Box::pin(async { Box::new("Overwritten".to_string()) as Box<dyn std::any::Any + Send> }))
            }
            fn take_naming(&mut self, result: Box<dyn std::any::Any + Send>) -> Option<String> {
                result.downcast::<String>().ok().map(|s| *s)
            }
        }
        let make2: MakeRunner = Arc::new(|_, _| Box::pin(async { Box::new(AutoRenamer) as Box<dyn TurnRunner> }));
        let host2 = PartyHost::with_state(make2, Arc::new(|| 2_000), Some(state.path().to_path_buf()));
        let reopened = host2.open_or_create_everything(repo.path(), None, Mode::Ask).await.unwrap();
        let _ = reopened.send("check status".into());
        tokio::time::sleep(Duration::from_millis(60)).await;
        assert_eq!(lock(&reopened.meta).title, "Everything", "auto-rename must never overwrite Everything after daemon restart");
    }

    #[tokio::test]
    async fn delete_command_deletes_resolved_tasks_and_refuses_active_suggestions_and_everything() {
        let state = kael_testkit::temp_folder::Dir::new();
        let repo = kael_testkit::temp_folder::Dir::new();
        let runs = Arc::new(AtomicUsize::new(0));
        let make = made_runner(Duration::from_millis(5), runs);
        let clock = Arc::new(AtomicU64::new(1_000));
        let host = PartyHost::with_state(make, Arc::new(move || clock.fetch_add(1, Ordering::SeqCst)), Some(state.path().to_path_buf()));
        let port = serve_host(host.clone()).await;

        let mut term = Terminal::open(port).await;
        term.send(&PartyCommand::Open { id: "open-e".into(), task: EVERYTHING_KEY.into() }).await;
        assert_eq!(term.wait_joined().await, EVERYTHING_KEY);
        term.send(&PartyCommand::Delete { id: "del-e".into(), task: EVERYTHING_KEY.into() }).await;
        assert_eq!(answer_to(&mut term, "del-e").await, Err("cannot delete Everything".into()));

        task_db::suggest(
            state.path(),
            &task_db::NewSuggestion {
                key: "sug-del".into(),
                dedup: "sug-del".into(),
                source: "nightly".into(),
                dir: repo.path().display().to_string(),
                title: "Sug".into(),
                prompt: "do".into(),
                now_ms: 100,
            },
        )
        .unwrap();
        term.send(&PartyCommand::Delete { id: "del-sug".into(), task: "sug-del".into() }).await;
        assert_eq!(answer_to(&mut term, "del-sug").await, Err(SUGGESTION_FIRST.into()));

        term.send(&PartyCommand::NewTask { id: "nt".into(), dir: repo.path().display().to_string(), text: "job 1".into() }).await;
        let key = term.wait_joined().await;
        term.until_turn_ended(1).await;

        term.send(&PartyCommand::Delete { id: "del-act".into(), task: key.clone() }).await;
        assert_eq!(answer_to(&mut term, "del-act").await, Err("resolve the task first before deleting it".into()));

        term.send(&PartyCommand::Resolve { id: "res-1".into(), task: key.clone() }).await;
        assert_eq!(answer_to(&mut term, "res-1").await, Ok(()));
        term.until_board(|tasks| tasks.iter().any(|t| t.task == key && t.group == "resolved")).await;

        term.send(&PartyCommand::Delete { id: "del-1".into(), task: key.clone() }).await;
        assert_eq!(answer_to(&mut term, "del-1").await, Ok(()));
        term.until_board(|tasks| !tasks.iter().any(|t| t.task == key)).await;
        assert_eq!(task_db::get(state.path(), &key).unwrap(), None);
        assert!(!lock(&host.inner.tasks).contains_key(&key));

        term.send(&PartyCommand::Delete { id: "del-missing".into(), task: key.clone() }).await;
        assert_eq!(answer_to(&mut term, "del-missing").await, Err(TASK_NOT_FOUND.into()));
    }

    #[tokio::test]
    async fn resolved_tasks_are_evicted_from_memory_once_zero_terminals_are_attached() {
        let state = kael_testkit::temp_folder::Dir::new();
        let repo = kael_testkit::temp_folder::Dir::new();
        let runs = Arc::new(AtomicUsize::new(0));
        let make = made_runner(Duration::from_millis(5), runs);
        let clock = Arc::new(AtomicU64::new(1_000));
        let host = PartyHost::with_state(make, Arc::new(move || clock.fetch_add(1, Ordering::SeqCst)), Some(state.path().to_path_buf()));
        let port = serve_host(host.clone()).await;

        let mut term = Terminal::open(port).await;
        term.send(&PartyCommand::NewTask { id: "nt1".into(), dir: repo.path().display().to_string(), text: "job 1".into() }).await;
        let k1 = term.wait_joined().await;
        term.until_turn_ended(1).await;

        term.send(&PartyCommand::Resolve { id: "r1".into(), task: k1.clone() }).await;
        assert_eq!(answer_to(&mut term, "r1").await, Ok(()));
        assert!(lock(&host.inner.tasks).contains_key(&k1), "stays in memory while terminal is attached");

        term.send(&PartyCommand::NewTask { id: "nt2".into(), dir: repo.path().display().to_string(), text: "job 2".into() }).await;
        let k2 = term.wait_joined().await;
        term.until_turn_ended(1).await;
        assert!(!lock(&host.inner.tasks).contains_key(&k1), "switching away evicts idle resolved task k1 from memory");
        assert!(task_db::get(state.path(), &k1).unwrap().is_some(), "evicted task remains persisted in task_db");

        let mut watcher = Terminal::open(port).await;
        watcher.send(&PartyCommand::Resolve { id: "r2".into(), task: k2.clone() }).await;
        assert_eq!(answer_to(&mut watcher, "r2").await, Ok(()));
        assert!(lock(&host.inner.tasks).contains_key(&k2), "stays in memory while first terminal is attached");
        drop(term);
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(!lock(&host.inner.tasks).contains_key(&k2), "disconnecting last terminal evicts idle resolved task k2");

        use kael_orchestration::application::ports::PartyControl as _;
        let _ev = host.open_or_create_everything(repo.path(), Some(Mode::Edit), Mode::Edit).await.unwrap();
        let ctrl = control::PartyTaskControl::new(host.clone(), EVERYTHING_KEY.into(), repo.path().to_path_buf());
        let started = ctrl.start("headless job".into(), None, None).await.unwrap();
        let k3 = started.split('[').nth(1).and_then(|s| s.split(']').next()).unwrap().to_string();
        let _ = ctrl.wait(Some(vec![k3.clone()]), Some(Duration::from_secs(5)), false).await.unwrap();
        ctrl.resolve(k3.clone()).await.unwrap();
        assert!(!lock(&host.inner.tasks).contains_key(&k3), "resolving with 0 terminals evicts immediately");
    }

    #[tokio::test]
    async fn prune_old_resolved_respects_ttl_everything_and_open_terminals() {
        let state = kael_testkit::temp_folder::Dir::new();
        let repo = kael_testkit::temp_folder::Dir::new();
        let runs = Arc::new(AtomicUsize::new(0));
        let make = made_runner(Duration::from_millis(5), runs);
        let now = 30 * 24 * 60 * 60 * 1000u64;
        let host = PartyHost::with_state(make, Arc::new(move || now), Some(state.path().to_path_buf()));
        let port = serve_host(host.clone()).await;

        assert_eq!(resolved_ttl_ms_from(None), Some(RESOLVED_TTL_MS));
        assert_eq!(resolved_ttl_ms_from(Some("0")), None);
        assert_eq!(resolved_ttl_ms_from(Some("7")), Some(7 * 24 * 60 * 60 * 1000));

        let old_ts = now - RESOLVED_TTL_MS - 1_000;
        let fresh_ts = now - 1_000;

        let resolved_row = |key: &str, updated_ms: u64| TaskRow {
            key: key.into(),
            dir: repo.path().display().to_string(),
            title: key.into(),
            status: "resolved".into(),
            group: "resolved".into(),
            updated_ms,
        };
        task_db::upsert(state.path(), &resolved_row(EVERYTHING_KEY, old_ts)).unwrap();
        task_db::upsert(state.path(), &resolved_row("old-idle", old_ts)).unwrap();
        task_db::upsert(state.path(), &resolved_row("old-open", old_ts)).unwrap();
        task_db::upsert(state.path(), &resolved_row("fresh-res", fresh_ts)).unwrap();

        let mut term = Terminal::open(port).await;
        term.send(&PartyCommand::Open { id: "o1".into(), task: "old-open".into() }).await;
        assert_eq!(term.wait_joined().await, "old-open");

        assert!(host.prune_old_resolved_with_ttl(None).await.is_empty(), "TTL=None disables pruning");
        let pruned = host.prune_old_resolved_with_ttl(Some(RESOLVED_TTL_MS)).await;
        assert_eq!(pruned, vec!["old-idle".to_string()]);
        assert_eq!(task_db::get(state.path(), "old-idle").unwrap(), None);
        assert!(task_db::get(state.path(), EVERYTHING_KEY).unwrap().is_some(), "Everything must never be pruned");
        assert!(task_db::get(state.path(), "old-open").unwrap().is_some(), "task with open terminal must not be pruned");
        assert!(task_db::get(state.path(), "fresh-res").unwrap().is_some(), "fresh resolved task must not be pruned");
    }

    #[tokio::test]
    async fn resolving_a_working_task_evicts_it_once_cancelled_turn_unwinds() {
        let state = kael_testkit::temp_folder::Dir::new();
        let repo = kael_testkit::temp_folder::Dir::new();
        let runs = Arc::new(AtomicUsize::new(0));
        let make = made_runner(Duration::from_secs(5), runs);
        let clock = Arc::new(AtomicU64::new(1_000));
        let host = PartyHost::with_state(make, Arc::new(move || clock.fetch_add(1, Ordering::SeqCst)), Some(state.path().to_path_buf()));
        let port = serve_host(host.clone()).await;

        let mut t1 = Terminal::open(port).await;
        t1.send(&PartyCommand::NewTask { id: "nt1".into(), dir: repo.path().display().to_string(), text: "slow job".into() }).await;
        let key = t1.wait_joined().await;
        drop(t1);
        tokio::time::sleep(Duration::from_millis(20)).await;

        let mut t2 = Terminal::open(port).await;
        t2.send(&PartyCommand::Resolve { id: "res".into(), task: key.clone() }).await;
        assert_eq!(answer_to(&mut t2, "res").await, Ok(()));

        let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        while lock(&host.inner.tasks).contains_key(&key) {
            assert!(tokio::time::Instant::now() < deadline, "resolved task leaked in memory after cancelled turn unwound");
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let row = task_db::get(state.path(), &key).unwrap().expect("still in task_db");
        assert_eq!(row.group, "resolved");
    }

    #[tokio::test]
    async fn deleted_task_cannot_be_resurrected_by_stale_terminal_commands() {
        let state = kael_testkit::temp_folder::Dir::new();
        let repo = kael_testkit::temp_folder::Dir::new();
        let runs = Arc::new(AtomicUsize::new(0));
        let make = made_runner(Duration::from_millis(5), runs);
        let clock = Arc::new(AtomicU64::new(1_000));
        let host = PartyHost::with_state(make, Arc::new(move || clock.fetch_add(1, Ordering::SeqCst)), Some(state.path().to_path_buf()));
        let port = serve_host(host.clone()).await;

        let mut t1 = Terminal::open(port).await;
        t1.send(&PartyCommand::NewTask { id: "nt1".into(), dir: repo.path().display().to_string(), text: "job".into() }).await;
        let key = t1.wait_joined().await;
        t1.until_turn_ended(1).await;

        let mut t3 = Terminal::open(port).await;
        t3.send(&PartyCommand::Open { id: "o3".into(), task: key.clone() }).await;
        assert_eq!(t3.wait_joined().await, key);

        let mut t2 = Terminal::open(port).await;
        t2.send(&PartyCommand::Resolve { id: "r1".into(), task: key.clone() }).await;
        assert_eq!(answer_to(&mut t2, "r1").await, Ok(()));
        t2.send(&PartyCommand::Delete { id: "d1".into(), task: key.clone() }).await;
        assert_eq!(answer_to(&mut t2, "d1").await, Ok(()));
        assert_eq!(task_db::get(state.path(), &key).unwrap(), None);

        t1.send(&PartyCommand::SetMode { id: "sm".into(), task: key.clone(), mode: "auto".into() }).await;
        assert_eq!(answer_to(&mut t1, "sm").await, Err(TASK_NOT_FOUND.into()));
        assert_eq!(task_db::mode(state.path(), &key).unwrap(), None, "SetMode must not resurrect task_modes");

        t3.send(&PartyCommand::Send { id: "s1".into(), text: "hello ghost".into() }).await;
        assert_eq!(answer_to(&mut t3, "s1").await, Err(TASK_NOT_FOUND.into()));
        assert_eq!(task_db::get(state.path(), &key).unwrap(), None, "deleted task must stay deleted");
    }

    #[tokio::test]
    async fn explicit_rename_is_never_clobbered_by_in_flight_auto_naming() {
        let state = kael_testkit::temp_folder::Dir::new();
        let repo = kael_testkit::temp_folder::Dir::new();
        let naming_started = Arc::new(tokio::sync::Notify::new());
        let naming_release = Arc::new(tokio::sync::Notify::new());

        struct RacingNameRunner {
            started: Arc<tokio::sync::Notify>,
            release: Arc<tokio::sync::Notify>,
            explicit: bool,
        }
        impl TurnRunner for RacingNameRunner {
            fn run<'a>(&'a mut self, _prompt: &'a str, ui: &'a mut dyn Ui, _cancel: &'a Cancel) -> BoxFut<'a, (TurnStatus, String)> {
                Box::pin(async move {
                    ui.event(&Event::Text("done".into()));
                    (TurnStatus::Answered, "done".into())
                })
            }
            fn start_conversation(&mut self) -> String {
                "race-rename-1".into()
            }
            fn wants_session_name(&self) -> bool {
                !self.explicit
            }
            fn set_explicit_name(&mut self, _name: &str) {
                self.explicit = true;
            }
            fn start_naming(&self) -> Option<BoxFut<'static, Box<dyn std::any::Any + Send>>> {
                let started = Arc::clone(&self.started);
                let release = Arc::clone(&self.release);
                Some(Box::pin(async move {
                    started.notify_one();
                    release.notified().await;
                    Box::new("Stale auto title".to_string()) as Box<dyn std::any::Any + Send>
                }))
            }
            fn take_naming(&mut self, result: Box<dyn std::any::Any + Send>) -> Option<String> {
                result.downcast::<String>().ok().map(|s| *s)
            }
        }

        let s = Arc::clone(&naming_started);
        let r = Arc::clone(&naming_release);
        let make: MakeRunner = Arc::new(move |_dir, _mode| {
            let started = Arc::clone(&s);
            let release = Arc::clone(&r);
            Box::pin(async move { Box::new(RacingNameRunner { started, release, explicit: false }) as Box<dyn TurnRunner> })
        });
        let clock = Arc::new(AtomicU64::new(1_000));
        let host = PartyHost::with_state(make, Arc::new(move || clock.fetch_add(1, Ordering::SeqCst)), Some(state.path().to_path_buf()));
        let port = serve_host(host.clone()).await;

        let mut term = Terminal::open(port).await;
        term.send(&PartyCommand::NewTask { id: "nt".into(), dir: repo.path().display().to_string(), text: "alpha job".into() }).await;
        let key = term.wait_joined().await;
        term.until_turn_ended(1).await;
        naming_started.notified().await;

        term.send(&PartyCommand::Rename { id: "rn".into(), task: key.clone(), title: Some("Alpha Task".into()) }).await;
        naming_release.notify_one();
        assert_eq!(answer_to(&mut term, "rn").await, Ok(()));
        tokio::time::sleep(Duration::from_millis(40)).await;

        let row = task_db::get(state.path(), &key).unwrap().expect("task row");
        assert_eq!(row.title, "Alpha Task", "explicit rename must never be overwritten by in-flight auto-naming");
    }

    #[tokio::test]
    async fn mid_turn_message_steers_running_steerable_turn_without_running_duplicate_turn() {
        let turns_run = Arc::new(AtomicUsize::new(0));
        let entered = Arc::new(tokio::sync::Notify::new());
        struct SteerableRunner {
            turns_run: Arc<AtomicUsize>,
            entered: Arc<tokio::sync::Notify>,
        }
        impl TurnRunner for SteerableRunner {
            fn run<'a>(&'a mut self, prompt: &'a str, ui: &'a mut dyn Ui, _cancel: &'a Cancel) -> BoxFut<'a, (TurnStatus, String)> {
                let n = self.turns_run.fetch_add(1, Ordering::SeqCst);
                let entered = Arc::clone(&self.entered);
                Box::pin(async move {
                    let mut rx = ui.steering().expect("PartyUi must expose steering channel");
                    let wanted = ui.steer_wanted().expect("PartyUi must expose steer_wanted filter");
                    entered.notify_one();
                    if n == 0 {
                        let follow_up = tokio::time::timeout(Duration::from_secs(3), rx.recv())
                            .await
                            .expect("steered message should arrive mid-turn")
                            .expect("steering channel stayed open");
                        assert!(wanted(&follow_up), "un-cancelled message should be wanted");
                        ui.event(&kael_backend::Event::Steered(follow_up.clone()));
                        let reply = format!("handled {prompt} + {follow_up}");
                        ui.event(&kael_backend::Event::Text(reply.clone()));
                        return (TurnStatus::Answered, reply);
                    }
                    (TurnStatus::Answered, format!("unexpected second turn: {prompt}"))
                })
            }
        }

        let runs_for_make = Arc::clone(&turns_run);
        let entered_for_make = Arc::clone(&entered);
        let make: MakeRunner = Arc::new(move |_dir, _mode| {
            let runs = Arc::clone(&runs_for_make);
            let entered = Arc::clone(&entered_for_make);
            Box::pin(async move { Box::new(SteerableRunner { turns_run: runs, entered }) as Box<dyn TurnRunner> })
        });
        let clock = Arc::new(AtomicU64::new(1_000));
        let host = PartyHost::new(make, Arc::new(move || clock.fetch_add(1, Ordering::SeqCst)));
        let port = serve_host(host).await;

        let mut term = Terminal::open(port).await;
        term.send(&PartyCommand::NewTask { id: "nt".into(), dir: "/repo".into(), text: "first part".into() }).await;
        let _key = term.wait_joined().await;
        entered.notified().await;

        term.send(&PartyCommand::Send { id: "s2".into(), text: "second part".into() }).await;
        term.until_turn_ended(1).await;
        assert!(
            term.seen.iter().any(|l| matches!(l, PartyLine::Event(Numbered { event: PartyEvent::Steered { text }, .. }) if text == "second part")),
            "expected Steered event in {:?}",
            term.seen
        );
        assert!(
            term.seen.iter().any(|l| matches!(l, PartyLine::Event(Numbered { event: PartyEvent::TurnEnded { turn: 1, text, .. }, .. }) if text.contains("handled first part + second part"))),
            "expected combined turn answer in {:?}",
            term.seen
        );

        tokio::time::sleep(Duration::from_millis(60)).await;
        assert_eq!(turns_run.load(Ordering::SeqCst), 1, "steered follow-up must not run a duplicate second turn");
    }
}
