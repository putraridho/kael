//! The daemon side of `kael party`: tasks keyed by conversation, their turns run here, every
//! event sent to every terminal. Closing a terminal stops nothing (R1). One queue and one
//! worker per task run messages one at a time, in arrival order (R6).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::time::Duration;

use kael_approval::domain::mode::Mode;
use kael_orchestration::application::ports::{BoxFut, GrillDesk};
use kael_orchestration::domain::grilling::StuckAnswer;
use kael_orchestration::infrastructure::grill_desk_file::DeskFiles;
use kael_orchestration::interface::mcp::daemon::{PartyDoor, PartyHello, PartyRead, PartyWrite};
use kael_routing::domain::decide::Pin;
use kael_session::domain::turn_status::TurnStatus;
use kael_session::infrastructure::task_db::{self, TaskRow};
use kael_shared::domain::audit::Surface;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt};
use tokio::sync::{broadcast, mpsc};

use crate::application::cancel::Cancel;
use crate::application::engine::Engine;
use crate::application::party_feed::{Clock, TaskFeed};
use crate::application::party_ui::{AnswerError, PartyQuestions, PartyUi};
use crate::application::ports::Ui;
use crate::application::remote_answers::RemoteAnswers;
use crate::domain::party_event::{BoardTask, Numbered, PartyCommand, PartyEvent, PartyLine};
use crate::infrastructure::ask_files::AskFiles;
use crate::infrastructure::party_wire::{parse_command, write_line};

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

    fn saved_turns(&self) -> Vec<(String, String)> {
        Vec::new()
    }
}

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
        let _ = self.resume_from(&path);
    }

    fn saved_turns(&self) -> Vec<(String, String)> {
        crate::infrastructure::desktop_history::saved_turns(self)
            .into_iter()
            .filter(|t| !t.note)
            .map(|t| (t.prompt, t.reply))
            .collect()
    }
}

pub type MakeRunner = Arc<dyn Fn(PathBuf, Mode) -> BoxFut<'static, Box<dyn TurnRunner>> + Send + Sync>;

pub fn engine_runner() -> MakeRunner {
    Arc::new(|dir, mode| {
        Box::pin(async move {
            let built = crate::infrastructure::desktop_engine::build_desktop_engine(dir, mode, false, Pin::Auto, true).await;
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
    mode: Mode,
    feed: Arc<TaskFeed>,
    questions: Arc<PartyQuestions>,
    meta: Mutex<TaskMeta>,
    /// Held while the user event is pushed and queued, so feed order matches run order.
    queue: Mutex<mpsc::UnboundedSender<Queued>>,
    pending: Mutex<Vec<(u64, Cancel)>>,
    queued: AtomicU64,
    /// Turns queued or running; keeps the daemon up.
    working: AtomicUsize,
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
            mode,
            feed,
            questions: questions.clone(),
            meta: Mutex::new(meta),
            queue: Mutex::new(tx),
            pending: Mutex::default(),
            queued: AtomicU64::new(0),
            working: AtomicUsize::new(0),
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
            tokio::spawn(watch_grill_desk(Arc::downgrade(&task), state_dir));
        }
        tokio::spawn(work(host, task.clone(), runner, rx, initial_turns));
        task
    }

    fn send(&self, text: String) -> u64 {
        let queue = lock(&self.queue);
        let n = self.feed.push(PartyEvent::User { text: text.clone() });
        let (id, cancel) = (self.queued.fetch_add(1, Ordering::SeqCst), Cancel::new());
        lock(&self.pending).push((id, cancel.clone()));
        self.working.fetch_add(1, Ordering::SeqCst);
        if queue.send(Queued { id, text, cancel }).is_err() {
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

    fn joined_line(&self, first: u64, last: u64) -> PartyLine {
        PartyLine::Joined {
            task: self.key.clone(),
            dir: self.dir.display().to_string(),
            mode: self.mode.name().into(),
            first,
            last,
            terminals: self.feed.terminals(),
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

async fn watch_grill_desk(task: Weak<PartyTask>, state_dir: PathBuf) {
    let desk = Arc::new(DeskFiles::new(&state_dir));
    let mut ask_keys: HashMap<String, String> = HashMap::new();
    let mut stuck_ids: HashMap<String, (String, u32, Arc<AtomicBool>)> = HashMap::new();
    loop {
        let Some(task) = task.upgrade() else { return };
        for news in desk.take_news(&task.key) {
            task.feed.push(PartyEvent::Note { text: news });
        }
        let raw_asks: HashSet<String> = desk.unanswered(&task.key).into_iter().map(|(_, key)| key).collect();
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
        let waiting = desk.waiting(&task.key);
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
        if !ask_keys.is_empty() || !stuck_ids.is_empty() || task.working.load(Ordering::SeqCst) > 0 {
            let mut keys: Vec<&str> = raw_asks.iter().map(String::as_str).collect();
            keys.sort_unstable();
            desk.attend(&task.key, &keys);
        }
        drop(task);
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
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
    while let Some(Queued { id, text, cancel }) = queue.recv().await {
        /// Counts the turn back and takes it out of the pending ones however it ends,
        /// even if the runner panics: a dead turn must not keep the daemon up for ever.
        struct Done<'a>(&'a PartyHost, &'a PartyTask, u64);
        impl Drop for Done<'_> {
            fn drop(&mut self) {
                self.1.forget(self.2);
                self.1.working.fetch_sub(1, Ordering::SeqCst);
                if std::thread::panicking() {
                    self.0.finish_turn_status(self.1, "stopped");
                }
            }
        }
        let done = Done(&host, &task, id);
        if cancel.is_cancelled() {
            task.feed.push(PartyEvent::Note { text: "Stopped before it started.".into() });
            drop(done);
            host.recompute_status(&task);
        } else {
            turns += 1;
            host.recompute_status(&task);
            task.feed.push(PartyEvent::TurnStarted { turn: turns });
            let mut ui = host.ui_for(&task, answers.clone());
            let (status, said) = runner.run(&text, &mut *ui, &cancel).await;
            drop(ui);
            task.feed.push(PartyEvent::TurnEnded { turn: turns, status: status_word(status).into(), text: said });
            let next_status = if status == TurnStatus::Answered { "ready for review" } else { "stopped" };
            drop(done);
            host.finish_turn_status(&task, next_status);
        }
    }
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
    tasks: Mutex<HashMap<String, Arc<PartyTask>>>,
    board_tx: broadcast::Sender<PartyLine>,
    next: AtomicU64,
    /// Shared ask counter across every turn in this daemon so concurrent turns keep the
    /// real process id without colliding on `<pid>-<n>.json`.
    board_next: Arc<AtomicU64>,
}

impl PartyHost {
    pub fn new(make: MakeRunner, clock: Clock) -> Self {
        Self::with_state(make, clock, None)
    }

    pub fn with_state(make: MakeRunner, clock: Clock, state_dir: Option<PathBuf>) -> Self {
        let (board_tx, _) = broadcast::channel(64);
        Self {
            inner: Arc::new(HostInner {
                make,
                clock,
                state_dir,
                tasks: Mutex::default(),
                board_tx,
                next: AtomicU64::new(1),
                board_next: Arc::new(AtomicU64::new(1)),
            }),
        }
    }

    pub fn real() -> Self {
        let clock: Clock = Arc::new(|| std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64));
        Self::with_state(engine_runner(), clock, kael_shared::infrastructure::jsonl_log::state_dir())
    }

    fn persist_row(&self, row: &TaskRow) {
        if let Some(state_dir) = &self.inner.state_dir {
            let _ = task_db::upsert(state_dir, row);
        }
    }

    fn board_line(&self) -> PartyLine {
        let mut tasks = if let Some(state_dir) = &self.inner.state_dir {
            task_db::list(state_dir)
                .map(|rows| rows.into_iter().map(board_task_from_row).collect())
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
        let change = {
            let mut meta = lock(&task.meta);
            let prev_group = meta.group.clone();
            let prev_status = meta.status.clone();
            edit(&mut meta);
            let next = if meta.group == "resolved" {
                "resolved".to_string()
            } else if task.questions.open_count() > 0 {
                "waiting for you".to_string()
            } else if task.working.load(Ordering::SeqCst) > 0 {
                "working".to_string()
            } else {
                meta.last_ended.clone()
            };
            let status_changed = next != prev_status;
            let group_changed = meta.group != prev_group;
            if status_changed || group_changed {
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
                Some((row, status_changed.then_some(next)))
            } else {
                None
            }
        };
        if let Some((row, status)) = change {
            self.persist_row(&row);
            if let Some(status) = status {
                task.feed.push(PartyEvent::Status { status });
            }
            self.broadcast_board();
        }
    }

    fn recompute_status(&self, task: &PartyTask) {
        self.update_meta(task, |_| {});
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
                    task.mode,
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
        if key.is_empty() {
            key = format!("party-{}-{}", std::process::id(), self.inner.next.fetch_add(1, Ordering::SeqCst));
        }
        let meta = TaskMeta {
            title: task_db::title_from(text),
            status: "working".into(),
            group: "important".into(),
            last_ended: "ready for review".into(),
            updated_ms: (self.inner.clock)(),
        };
        let task = PartyTask::start(self.clone(), key.clone(), dir, mode, meta, runner, 0);
        let row = task.row();
        lock(&self.inner.tasks).insert(key, task.clone());
        self.persist_row(&row);
        self.broadcast_board();
        task
    }

    async fn open_task(&self, key: &str, mode: Mode) -> Option<Arc<PartyTask>> {
        if let Some(existing) = lock(&self.inner.tasks).get(key).cloned() {
            return Some(existing);
        }
        let state_dir = self.inner.state_dir.as_ref()?;
        let row = task_db::get(state_dir, key).ok()??;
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
        let mut tasks = lock(&self.inner.tasks);
        Some(tasks.entry(key.to_string()).or_insert_with(|| task).clone())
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
    }
}

impl PartyDoor for PartyHost {
    fn serve(&self, dir: PathBuf, task: Option<String>, hello: PartyHello, read: PartyRead, write: PartyWrite) -> BoxFut<'static, ()> {
        let host = self.clone();
        Box::pin(async move { host.serve_terminal(dir, task, hello, read, write).await })
    }

    fn busy(&self) -> usize {
        self.all()
            .iter()
            .map(|t| t.working.load(Ordering::SeqCst).max(usize::from(t.questions.open_count() > 0)))
            .sum()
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
        let mode = hello.mode.parse().unwrap_or(Mode::Ask);
        let mut board_rx = self.inner.board_tx.subscribe();
        let mut active: Option<(Arc<PartyTask>, mpsc::UnboundedReceiver<Numbered>)> = None;

        let ok = if let Some(key) = asked {
            if let Some(task) = self.open_task(&key, mode).await {
                self.attach_task(task, hello.after, None, None, &mut active, &mut write).await
            } else {
                let empty = PartyLine::Joined {
                    task: String::new(),
                    dir: dir.display().to_string(),
                    mode: mode.name().into(),
                    first: 0,
                    last: 0,
                    terminals: 0,
                };
                send(&mut write, &empty).await.is_ok()
            }
        } else {
            let empty = PartyLine::Joined {
                task: String::new(),
                dir: dir.display().to_string(),
                mode: mode.name().into(),
                first: 0,
                last: 0,
                terminals: 0,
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
                            let Some(cmd) = parse_command(&line) else { continue };
                            if !self.handle_command(&dir, mode, cmd, &mut active, &mut write).await {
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
        mode: Mode,
        cmd: PartyCommand,
        active: &mut Option<(Arc<PartyTask>, mpsc::UnboundedReceiver<Numbered>)>,
        write: &mut PartyWrite,
    ) -> bool {
        match cmd {
            PartyCommand::Send { id, text } => {
                if text.trim().is_empty() {
                    return send(write, &PartyLine::Refused { id, why: "the message is empty".into() }).await.is_ok();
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
                if let Some(task) = self.open_task(&key, mode).await {
                    self.attach_task(task, 0, Some(id), None, active, write).await
                } else {
                    send(write, &PartyLine::Refused { id, why: "task not found".into() }).await.is_ok()
                }
            }
            PartyCommand::Resolve { id, task: key } => self.update_task_group(id, &key, "resolved", true, write).await,
            PartyCommand::Reopen { id, task: key } => self.update_task_group(id, &key, "important", false, write).await,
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
                tokio::spawn(host.serve(PathBuf::from("/repo"), None, PartyHello { after: 0, mode: "auto".into() }, BufReader::new(read), write));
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
}
