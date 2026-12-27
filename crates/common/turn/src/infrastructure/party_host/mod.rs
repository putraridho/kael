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
use kael_orchestration::infrastructure::grill_desk_file::DeskFiles;
use kael_orchestration::infrastructure::worker_file::Store;
use kael_orchestration::infrastructure::worker_tasks_file::{self, Taken};
use kael_orchestration::interface::mcp::daemon::{PartyDoor, PartyHello, PartyRead, PartyWrite};
use kael_routing::domain::decide::Pin;
use kael_session::domain::turn_status::TurnStatus;
use kael_session::infrastructure::task_db::{self, TaskRow};
use kael_shared::application::host::Host as _;
use kael_shared::domain::audit::Surface;
use kael_shared::infrastructure::system_host::SystemHost;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt};
use tokio::sync::{broadcast, mpsc, watch as latest};

use crate::application::cancel::Cancel;
use crate::application::engine::{CallBackBlocked, Engine, Settings};
use crate::application::party_feed::{Clock, TaskFeed};
use crate::application::party_ui::{AnswerError, PartyQuestions, PartyUi};
use crate::application::ports::Ui;
use crate::application::remote_answers::RemoteAnswers;
use crate::application::skips::Skips;
use crate::domain::party_event::{BoardTask, Numbered, PartyCommand, PartyEvent, PartyLine};
use crate::infrastructure::ask_files::AskFiles;
use crate::infrastructure::party_schedules;
use crate::infrastructure::party_wire::{command_refusal, parse_command, write_line};

mod watch;
mod web;
mod web_auth;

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

    fn prepare_call_back(&mut self, _planner: &str, _asked: &[String], _grill: GrillMode) {}

    fn finish_call_back(&mut self) {}

    fn set_mode(&mut self, _mode: Mode) {}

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
}

/// Puts a running turn into another mode.
pub type ModeSwitch = Box<dyn Fn(Mode) + Send + Sync>;

impl TurnRunner for Engine {
    fn run<'a>(&'a mut self, prompt: &'a str, ui: &'a mut dyn Ui, cancel: &'a Cancel) -> BoxFut<'a, (TurnStatus, String)> {
        Box::pin(async move {
            let report = self.run_cancellable(prompt, ui, cancel).await;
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

    fn prepare_call_back(&mut self, planner: &str, asked: &[String], grill: GrillMode) {
        Engine::call_planner_back(self, planner, asked, grill);
    }

    fn finish_call_back(&mut self) {
        Engine::planner_called(self);
    }

    fn set_mode(&mut self, mode: Mode) {
        if self.persons_mode() != mode {
            Engine::set_mode(self, mode);
        }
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
        Engine::name_from_first_message(self, message).map(str::to_string)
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
    text: String,
    cancel: Cancel,
    /// The call from the `/skipped` list that this message has the model make.
    pass: Option<usize>,
}

#[derive(Clone)]
struct TaskMeta {
    title: String,
    status: String,
    group: String,
    last_ended: String,
    updated_ms: u64,
}

struct PartyTask {
    key: String,
    dir: PathBuf,
    mode: Mutex<Mode>,
    /// While a turn runs that can hear of another mode.
    switch: Mutex<Option<ModeSwitch>>,
    skips: Skips,
    /// When auto mode tries again to collect the workers' work.
    collect_again: Mutex<Option<tokio::time::Instant>>,
    /// The daemon run's epoch, sent in `joined`.
    epoch: String,
    feed: Arc<TaskFeed>,
    questions: Arc<PartyQuestions>,
    meta: Mutex<TaskMeta>,
    /// Serializes `persist_row` / `Status` / `Board` side-effects so concurrent updates never land out of order.
    status_lock: Mutex<()>,
    /// Held while the user event is pushed and queued, so feed order matches run order.
    queue: Mutex<mpsc::UnboundedSender<Queued>>,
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
        initial_turns: u64,
    ) -> Arc<Self> {
        let (tx, rx) = mpsc::unbounded_channel();
        let feed = Arc::new(TaskFeed::new(key.clone(), host.inner.clock.clone()));
        let questions = Arc::new(PartyQuestions::default());
        let task = Arc::new(Self {
            key,
            dir,
            mode: Mutex::new(mode),
            switch: Mutex::default(),
            skips: runner.skips(),
            collect_again: Mutex::default(),
            epoch: host.inner.epoch.clone(),
            feed,
            questions: questions.clone(),
            meta: Mutex::new(meta),
            status_lock: Mutex::default(),
            queue: Mutex::new(tx),
            pending: Mutex::default(),
            queued: AtomicU64::new(0),
            working: AtomicUsize::new(0),
            workers_active: AtomicBool::new(false),
            collect_blocked: AtomicBool::new(false),
            collect_wake: tokio::sync::Notify::new(),
            given_up_noted: AtomicU64::new(u64::MAX),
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
        if let Some(state_dir) = host.inner.state_dir.clone() {
            tokio::spawn(watch_grill_desk(Arc::downgrade(&task), state_dir.clone()));
            tokio::spawn(watch_workers(host.clone(), Arc::downgrade(&task), state_dir));
        }
        tokio::spawn(work(host, task.clone(), runner, rx, initial_turns));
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
        if let Some(switch) = &*lock(&self.switch) {
            switch(mode);
        }
        let mode = mode.name();
        self.feed.push(PartyEvent::Note { text: format!("{mode} mode: a terminal joined with --mode {mode}.") });
        true
    }

    fn send(&self, text: String) -> u64 {
        self.queue(text.clone(), text, None)
    }

    /// Queue `text` for the model, shown as `shown`.
    fn queue(&self, shown: String, text: String, pass: Option<usize>) -> u64 {
        let queue = lock(&self.queue);
        let n = self.feed.push(PartyEvent::User { text: shown });
        let (id, cancel) = (self.queued.fetch_add(1, Ordering::SeqCst), Cancel::new());
        lock(&self.pending).push((id, cancel.clone()));
        self.working.fetch_add(1, Ordering::SeqCst);
        if queue.send(Queued { id, text, cancel, pass }).is_err() {
            self.forget(id);
            self.working.fetch_sub(1, Ordering::SeqCst);
        }
        n
    }

    /// Stops the running turn and the queued ones.
    fn stop(&self) -> bool {
        let pending = lock(&self.pending);
        for (_, cancel) in pending.iter() {
            cancel.cancel();
        }
        !pending.is_empty()
    }

    fn forget(&self, id: u64) {
        lock(&self.pending).retain(|(at, _)| *at != id);
    }

    fn mode(&self) -> Mode {
        *self.mode.borrow()
    }

    /// Every terminal on the task hears of it, and so does the running turn.
    fn set_mode(&self, mode: Mode) -> u64 {
        if self.mode.send_replace(mode) == mode {
            return self.feed.last();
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
                Ok(self.queue(format!("/skipped {number}"), skipped.go_ahead(), Some(number)))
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
    loop {
        let Some(task) = task.upgrade() else { return };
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

/// Marks this daemon's turn as active in `worker_tasks_file` while a turn runs so another
/// `kael` terminal on the same conversation cannot steal a callback mid-turn.
struct TurnMark<'a>(Option<(&'a Path, &'a str)>);

impl<'a> TurnMark<'a> {
    fn begin(state_dir: Option<&'a Path>, key: &'a str) -> Self {
        if let Some(state_dir) = state_dir {
            worker_tasks_file::turn_began(state_dir, key);
            Self(Some((state_dir, key)))
        } else {
            Self(None)
        }
    }
}

impl Drop for TurnMark<'_> {
    fn drop(&mut self) {
        if let Some((state_dir, key)) = self.0 {
            worker_tasks_file::turn_ended(state_dir, key);
        }
    }
}

/// Counts the turn back and takes it out of the pending ones however it ends,
/// even if the runner panics: a dead turn must not keep the daemon up for ever.
struct Done<'a>(&'a PartyHost, &'a PartyTask, u64, bool);

impl Drop for Done<'_> {
    fn drop(&mut self) {
        self.1.forget(self.2);
        self.1.working.fetch_sub(1, Ordering::SeqCst);
        if std::thread::panicking() {
            if self.3 {
                if let Some(state_dir) = &self.0.inner.state_dir {
                    worker_tasks_file::call_back_failed(state_dir, &self.1.key);
                }
            }
            refresh_workers_active(self.0, self.1);
            self.0.finish_turn_status(self.1, "stopped");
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
        *switch = runner.mode_switch();
    }
    let ended = runner.run(prompt, ui, cancel).await;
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
    let Queued { id, text, cancel, pass } = queued;
    let done = Done(host, task, id, false);
    if cancel.is_cancelled() {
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
    let turn_mark = TurnMark::begin(host.inner.state_dir.as_deref(), &task.key);
    let mut ui = host.ui_for(task, Arc::clone(answers));
    let (status, said) = run_in_its_mode(task, runner, &text, &mut *ui, &cancel).await;
    drop(ui);
    drop(turn_mark);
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
    let next_status = if status == TurnStatus::Answered { "ready for review" } else { "stopped" };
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
    lock(&task.pending).push((id, cancel.clone()));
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
    let turn_mark = TurnMark::begin(host.inner.state_dir.as_deref(), &task.key);
    let mut ui = host.ui_for(task, Arc::clone(answers));
    let (status, said) = run_in_its_mode(task, runner, &prompt, &mut *ui, &cancel).await;
    drop(ui);
    drop(turn_mark);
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
    let next_status = if status == TurnStatus::Answered { "ready for review" } else { "stopped" };
    drop(done);
    host.finish_turn_status(task, next_status);
    status == TurnStatus::Answered
}

async fn work(
    host: PartyHost,
    task: Arc<PartyTask>,
    mut runner: Box<dyn TurnRunner>,
    mut queue: mpsc::UnboundedReceiver<Queued>,
    initial_turns: u64,
) {
    let answers = Arc::new(AtomicU64::new(initial_turns));
    let mut turns = initial_turns;
    let mut last_blocked: Option<(u64, &'static str)> = None;
    let mut naming: Option<tokio::task::JoinHandle<Box<dyn std::any::Any + Send>>> = None;
    let mut try_naming = initial_turns > 0 && runner.wants_session_name();
    loop {
        runner.set_mode(task.mode());
        if try_naming && naming.is_none() {
            try_naming = false;
            if let Some(fut) = runner.start_naming() {
                naming = Some(tokio::spawn(fut));
            }
        }
        let next = match queue.try_recv() {
            Ok(q) => Some(q),
            Err(mpsc::error::TryRecvError::Disconnected) => break,
            Err(mpsc::error::TryRecvError::Empty) => {
                if let Some(open) = try_auto_collect(&host, &task, &*runner, &mut last_blocked) {
                    if run_collecting_turn(&host, &task, &mut *runner, &answers, &mut turns, open, &mut last_blocked).await {
                        try_naming = runner.wants_session_name();
                    }
                    continue;
                }
                tokio::select! {
                    biased;
                    queued = queue.recv() => match queued {
                        Some(q) => Some(q),
                        None => break,
                    },
                    _ = task.collect_wake.notified() => None,
                    done = async {
                        match naming.as_mut() {
                            Some(handle) => handle.await,
                            None => std::future::pending().await,
                        }
                    } => {
                        naming = None;
                        if let Ok(result) = done {
                            if let Some(title) = runner.take_naming(result) {
                                host.rename_task(&task, title);
                            }
                        }
                        None
                    }
                }
            }
        };
        if let Some(queued) = next {
            if run_user_turn(&host, &task, &mut *runner, &answers, &mut turns, queued).await {
                try_naming = runner.wants_session_name();
            }
        }
    }
    if let Some(handle) = naming {
        handle.abort();
    }
}

/// Callback invoked when a task transitions to `"waiting for you"` or `"ready for review"`
/// with no terminals connected. Arguments: `(task_key, title, status)`.
pub type Notifier = Arc<dyn Fn(&str, &str, &str) + Send + Sync>;

fn noop_notifier() -> Notifier {
    Arc::new(|_, _, _| {})
}

fn real_notifier() -> Notifier {
    Arc::new(|task_key, title, status| {
        let summary = format!("kael party: {status}");
        let body = if title.is_empty() { task_key.to_string() } else { title.to_string() };
        let ntfy_url = std::env::var("KAEL_NTFY_URL")
            .ok()
            .filter(|v| !v.trim().is_empty())
            .or_else(|| std::env::var("JEV_NTFY_URL").ok().filter(|v| !v.trim().is_empty()));
        let task_key = task_key.to_string();
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            handle.spawn(async move {
                let _ = tokio::process::Command::new("notify-send")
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
                        .args(["-fsSL", "-m", "5", "-X", "POST", "-H"])
                        .arg(format!("Title: {title_hdr}"))
                        .arg("-d")
                        .arg(&msg)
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
                        .args(["-fsSL", "-m", "5", "-X", "POST", "-H"])
                        .arg(format!("Title: {title_hdr}"))
                        .arg("-d")
                        .arg(&msg)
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
    watching: AtomicBool,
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
                board_tx,
                next: AtomicU64::new(1),
                board_next: Arc::new(AtomicU64::new(1)),
                config_dir: None,
                schedule_every: Duration::from_secs(30),
                try_again_after: TRY_AGAIN.map(|(wait, _)| wait),
                schedules: AtomicUsize::new(0),
                watching: AtomicBool::new(false),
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
        let inner = Arc::try_unwrap(self.inner).ok().expect("with_schedules must be called before cloning PartyHost");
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
        let (Some(config), Some(state)) = (&self.inner.config_dir, &self.inner.state_dir) else { return };
        let schedules = party_schedules::read(config);
        self.inner.schedules.store(schedules.len(), Ordering::SeqCst);
        if party_schedules::tick(state, &schedules, (self.inner.clock)()) {
            self.broadcast_board();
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
        let Some(row) = task_db::get(&state_dir, key).ok().flatten().filter(|row| row.group == task_db::SUGGESTED) else {
            return Err(match task_db::claim(&state_dir, key, (self.inner.clock)()) {
                Ok(Err(why)) => not_open_text(&why).into(),
                _ => "could not read the board".into(),
            });
        };
        let dir = PathBuf::from(&row.dir);
        let mut runner = (self.inner.make)(dir.clone(), mode).await;
        let claimed = match task_db::claim(&state_dir, key, (self.inner.clock)()) {
            Ok(Ok(claimed)) => claimed,
            Ok(Err(why)) => return Err(not_open_text(&why).into()),
            Err(_) => return Err("could not read the board".into()),
        };
        runner.adopt_conversation_key(Some(&state_dir), key);
        let meta = TaskMeta {
            title: claimed.title,
            status: "working".into(),
            group: "important".into(),
            last_ended: "ready for review".into(),
            updated_ms: (self.inner.clock)(),
        };
        let task = PartyTask::start(self.clone(), key.to_string(), dir, mode, meta, runner, 0);
        let n = task.send(claimed.prompt);
        self.insert_task(key.to_string(), task.clone());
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
            Err(_) => Err("could not read the board".into()),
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

    /// `task` goes on in the mode the person gave, if they gave one, and so do its workers, which run
    /// between turns too.
    fn follow_mode(&self, task: &PartyTask, given: Option<Mode>) {
        if given.is_some_and(|mode| task.change_mode(mode)) {
            self.save_mode(task);
            let file = self.inner.state_dir.as_ref().map(|state| mode_file(state, &task.key));
            if let Some(file) = file.filter(|file| file.exists()) {
                let _ = SystemHost.write_private(&file, task.mode().name());
            }
        }
    }

    fn board_line(&self) -> PartyLine {
        let mut tasks = if let Some(state_dir) = &self.inner.state_dir {
            let mut prompts = task_db::open_prompts(state_dir).unwrap_or_default();
            task_db::list(state_dir)
                .map(|rows| {
                    rows.into_iter()
                        .map(|row| {
                            let prompt = prompts.remove(&row.key);
                            BoardTask { prompt, ..board_task_from_row(row) }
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
        PartyLine::Board { tasks }
    }

    fn memory_board_tasks(&self) -> Vec<BoardTask> {
        let mut tasks: Vec<BoardTask> = self.all().into_iter().map(|t| board_task_from_row(t.row())).collect();
        tasks.sort_by(|a, b| b.updated_ms.cmp(&a.updated_ms).then_with(|| a.task.cmp(&b.task)));
        tasks
    }

    fn broadcast_board(&self) {
        let _ = self.inner.board_tx.send(self.board_line());
    }

    fn update_meta(&self, task: &PartyTask, edit: impl FnOnce(&mut TaskMeta)) {
        let notify = {
            let _serial = lock(&task.status_lock);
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
                self.persist_row(&row);
                let notify = status.and_then(|(status, title)| {
                    task.feed.push(PartyEvent::Status { status: status.clone() });
                    ((status == "waiting for you" || status == "ready for review") && task.feed.terminals() == 0)
                        .then_some((title, status))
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

    fn recompute_status(&self, task: &PartyTask) {
        self.update_meta(task, |_| {});
    }

    fn rename_task(&self, task: &PartyTask, title: String) {
        self.update_meta(task, |meta| {
            meta.title = title;
        });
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
        let ui = PartyUi::new(task.feed.clone(), answers, task.questions.clone());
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
        let task = PartyTask::start(self.clone(), key.clone(), dir, mode, meta, runner, 0);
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
        let there = || {
            let existing = lock(&self.inner.tasks).get(key).cloned()?;
            self.follow_mode(&existing, given);
            Some(existing)
        };
        if let Some(existing) = there() {
            return Ok(existing);
        }
        let _gate = self.gate(key).await;
        if let Some(existing) = there() {
            return Ok(existing);
        }
        let state_dir = self.inner.state_dir.as_ref().ok_or(TASK_NOT_FOUND)?;
        let row = task_db::get(state_dir, key).ok().flatten().ok_or(TASK_NOT_FOUND)?;
        if row.group == task_db::SUGGESTED {
            return Err(SUGGESTION_FIRST);
        }
        let saved = || task_db::mode(state_dir, key).ok().flatten()?.parse().ok();
        let mode = given.or_else(saved).unwrap_or(Mode::Ask);
        let dir = PathBuf::from(&row.dir);
        let mut runner = (self.inner.make)(dir.clone(), mode).await;
        runner.resume(state_dir, key);
        let saved = runner.saved_turns();
        let initial_turns = saved.len() as u64;
        let last_ended = if row.status == "stopped" { "stopped".into() } else { "ready for review".into() };
        let meta = TaskMeta {
            title: row.title,
            status: row.status,
            group: row.group,
            last_ended,
            updated_ms: row.updated_ms,
        };
        let task = PartyTask::start(self.clone(), key.to_string(), dir, mode, meta, runner, initial_turns);
        for (idx, (prompt, reply)) in saved.into_iter().enumerate() {
            task.feed.push(PartyEvent::User { text: prompt });
            if !reply.is_empty() {
                task.feed.push(PartyEvent::Text { answer: (idx + 1) as u64, text: reply });
            }
        }
        self.insert_task(key.to_string(), task.clone());
        self.save_mode(&task);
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
    }
}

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

impl PartyDoor for PartyHost {
    fn start(&self) {
        if self.inner.config_dir.is_none() || self.inner.watching.swap(true, Ordering::SeqCst) {
            return;
        }
        self.look_at_schedules();
        let host = self.clone();
        tokio::spawn(async move {
            let mut every = tokio::time::interval(host.inner.schedule_every);
            every.tick().await;
            loop {
                every.tick().await;
                host.look_at_schedules();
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
}

async fn recv_live(active: &mut Option<(Arc<PartyTask>, mpsc::UnboundedReceiver<Numbered>)>) -> Option<Numbered> {
    match active.as_mut() {
        Some((_, rx)) => rx.recv().await,
        None => std::future::pending().await,
    }
}

fn detach(active: &mut Option<(Arc<PartyTask>, mpsc::UnboundedReceiver<Numbered>)>) {
    if let Some((prev, rx)) = active.take() {
        drop(rx);
        prev.feed.push(PartyEvent::Terminals { count: prev.feed.terminals() });
    }
}

impl PartyHost {
    async fn attach_task(
        &self,
        task: Arc<PartyTask>,
        after: u64,
        ack_id: Option<String>,
        ack_n: Option<u64>,
        active: &mut Option<(Arc<PartyTask>, mpsc::UnboundedReceiver<Numbered>)>,
        write: &mut PartyWrite,
    ) -> bool {
        detach(active);
        let mut joined = task.feed.join(after);
        if let Some(id) = ack_id {
            let n = ack_n.unwrap_or(joined.last);
            if send(write, &PartyLine::Ack { id, n }).await.is_err() {
                return false;
            }
        }
        if send(write, &task.joined_line(joined.first, joined.last)).await.is_err() {
            return false;
        }
        for missed in std::mem::take(&mut joined.missed) {
            if send(write, &PartyLine::Event(missed)).await.is_err() {
                return false;
            }
        }
        task.feed.push(PartyEvent::Terminals { count: task.feed.terminals() });
        *active = Some((task, joined.live));
        true
    }

    async fn serve_terminal(&self, dir: PathBuf, asked: Option<String>, hello: PartyHello, read: PartyRead, mut write: PartyWrite) {
        let mut given: Option<Mode> = hello.mode.parse().ok();
        let mode = given.unwrap_or(Mode::Ask);
        let after = if hello.epoch.is_empty() || hello.epoch == self.inner.epoch { hello.after } else { 0 };
        let mut board_rx = self.inner.board_tx.subscribe();
        let mut active: Option<(Arc<PartyTask>, mpsc::UnboundedReceiver<Numbered>)> = None;

        let ok = if let Some(key) = asked {
            match self.open_task(&key, given).await {
                Ok(task) => self.attach_task(task, after, None, None, &mut active, &mut write).await,
                Err(why) => {
                    let empty = PartyLine::Joined {
                        task: String::new(),
                        dir: dir.display().to_string(),
                        mode: mode.name().into(),
                        first: 0,
                        last: 0,
                        terminals: 0,
                        epoch: self.inner.epoch.clone(),
                    };
                    let refused = PartyLine::Refused { id: String::new(), why: why.into() };
                    send(&mut write, &empty).await.is_ok() && (why != SUGGESTION_FIRST || send(&mut write, &refused).await.is_ok())
                }
            }
        } else {
            let empty = PartyLine::Joined {
                task: String::new(),
                dir: dir.display().to_string(),
                mode: mode.name().into(),
                first: 0,
                last: 0,
                terminals: 0,
                epoch: self.inner.epoch.clone(),
            };
            send(&mut write, &empty).await.is_ok()
        };

        if ok && send(&mut write, &self.board_line()).await.is_ok() {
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
                            if !self.handle_command(&dir, &mut given, cmd, &mut active, &mut write).await {
                                break;
                            }
                        }
                        _ => break,
                    },
                }
            }
        }
        detach(&mut active);
    }

    async fn handle_command(
        &self,
        default_dir: &Path,
        given: &mut Option<Mode>,
        cmd: PartyCommand,
        active: &mut Option<(Arc<PartyTask>, mpsc::UnboundedReceiver<Numbered>)>,
        write: &mut PartyWrite,
    ) -> bool {
        let mode = given.unwrap_or(Mode::Ask);
        match cmd {
            PartyCommand::Send { id, text } => {
                if text.trim().is_empty() {
                    return send(write, &PartyLine::Refused { id, why: "the message is empty".into() }).await.is_ok();
                }
                if let Some(word) = skipped_command(&text) {
                    let said = active.as_ref().map_or_else(|| Err("no task open".to_string()), |(task, _)| task.skipped(word));
                    let answer = said.map_or_else(|why| PartyLine::Refused { id: id.clone(), why }, |n| PartyLine::Ack { id: id.clone(), n });
                    return send(write, &answer).await.is_ok();
                }
                if let Some((task, _)) = active.as_ref() {
                    let n = task.send(text);
                    self.update_meta(task, |meta| {
                        if meta.group == "resolved" {
                            meta.group = "important".into();
                        }
                    });
                    send(write, &PartyLine::Ack { id, n }).await.is_ok()
                } else {
                    let task = self.create_task(default_dir.to_path_buf(), mode, &text).await;
                    let n = task.send(text);
                    self.attach_task(task, 0, Some(id), Some(n), active, write).await
                }
            }
            PartyCommand::Stop { id } => {
                let stopped = active.as_ref().is_some_and(|(task, _)| task.stop());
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
                let n = task.send(text);
                self.attach_task(task, 0, Some(id), Some(n), active, write).await
            }
            PartyCommand::Open { id, task: key } => {
                match self.open_task(&key, *given).await {
                    Ok(task) => self.attach_task(task, 0, Some(id), None, active, write).await,
                    Err(why) => send(write, &PartyLine::Refused { id, why: why.into() }).await.is_ok(),
                }
            }
            PartyCommand::Resolve { id, task: key } if self.suggested(&key) => {
                let answer = match self.dismiss(&key) {
                    Ok(()) => PartyLine::Ack { id, n: 0 },
                    Err(why) => PartyLine::Refused { id, why },
                };
                send(write, &answer).await.is_ok()
            }
            PartyCommand::Reopen { id, task: key } if self.suggested(&key) => {
                send(write, &PartyLine::Refused { id, why: SUGGESTION_FIRST.into() }).await.is_ok()
            }
            PartyCommand::Resolve { id, task: key } => self.update_task_group(id, &key, "resolved", true, write).await,
            PartyCommand::Reopen { id, task: key } => self.update_task_group(id, &key, "important", false, write).await,
            PartyCommand::Accept { id, task: key } => match self.accept(&key, mode).await {
                Ok((task, n)) => self.attach_task(task, 0, Some(id), Some(n), active, write).await,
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
                let open = active.as_ref().map(|(task, _)| task).filter(|task| task.key == key);
                let answer = match (name.parse::<Mode>(), open) {
                    (Err(why), _) => PartyLine::Refused { id, why: why.to_string() },
                    (Ok(picked), _) if key.is_empty() => {
                        *given = Some(picked);
                        PartyLine::Ack { id, n: 0 }
                    }
                    (Ok(picked), Some(task)) => PartyLine::Ack { id, n: task.set_mode(picked) },
                    (Ok(_), None) => PartyLine::Refused { id, why: "that task is not open here".into() },
                };
                send(write, &answer).await.is_ok()
            }
            PartyCommand::Answer { id, question, choice } => {
                let answer = match active.as_ref() {
                    None => PartyLine::Refused { id, why: "no task open".into() },
                    Some((task, _)) => match task.questions.answer_quiet(&question, &choice) {
                        Err(AnswerError::InvalidChoice) => PartyLine::Refused { id, why: "invalid choice".into() },
                        Err(AnswerError::AlreadyAnswered) => PartyLine::Refused { id, why: "already answered".into() },
                        Ok(sender) => {
                            if sender.is_closed() {
                                task.questions.notify_change();
                                PartyLine::Refused { id, why: "already answered".into() }
                            } else {
                                let n = task.feed.push(PartyEvent::Answered {
                                    id: question,
                                    choice: choice.clone(),
                                    by: "terminal".into(),
                                });
                                task.questions.notify_change();
                                let _ = sender.send(choice);
                                PartyLine::Ack { id, n }
                            }
                        }
                    },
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
        let mem = lock(&self.inner.tasks).get(key).cloned();
        if let Some(task) = mem {
            let next_group = if resolve { "resolved" } else { group };
            self.update_meta(&task, |meta| {
                meta.group = next_group.into();
            });
            return send(write, &PartyLine::Ack { id, n: task.feed.last() }).await.is_ok();
        }
        if let Some(state_dir) = &self.inner.state_dir {
            if let Ok(Some(mut row)) = task_db::get(state_dir, key) {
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
                tokio::spawn(host.serve(PathBuf::from("/repo"), None, PartyHello { after: 0, mode: "auto".into(), epoch: String::new() }, BufReader::new(read), write));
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
            host.serve(PathBuf::from("/repo"), Some(key), PartyHello { after: 0, mode: "auto".into(), epoch: String::new() }, BufReader::new(read), write).await;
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

        let hello = |epoch: &str| PartyHello { after: 3, mode: "auto".into(), epoch: epoch.into() };
        let all = numbers_sent(&host, &key, PartyHello { after: 0, mode: "auto".into(), epoch: "run-2".into() }).await;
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

        // Turn finishes and becomes ready for review without waiting on naming.
        watcher.until_board(|tasks| tasks.iter().any(|t| t.task == "task-rename-1" && t.status == "ready for review")).await;
        assert_eq!(task_db::get(state.path(), "task-rename-1").unwrap().unwrap().title, "Fix the parser");

        // Let the background naming complete and verify board, DB, and notifications.
        gate.notify_one();
        watcher.until_board(|tasks| tasks.iter().any(|t| t.task == "task-rename-1" && t.title == "Parser fix")).await;
        assert_eq!(task_db::get(state.path(), "task-rename-1").unwrap().unwrap().title, "Parser fix");
        assert_eq!(naming_calls.load(Ordering::SeqCst), 1);
        assert_eq!(
            lock(&notifications).as_slice(),
            &[("task-rename-1".into(), "Fix the parser".into(), "ready for review".into())],
            "renaming must not re-fire desktop notifications",
        );

        // A second turn does not ask for a name again.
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
}
