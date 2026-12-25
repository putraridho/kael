//! The adapter onto jev-code's engine: every turn runs on `kael_embed::Engine`, in the same
//! session store as the terminal. Commands arrive on a channel. Stop and the answers to a
//! turn's waits are handled the moment they arrive; the commands that need the engine wait
//! their turn in a queue of their own, so one held up by a running turn holds up nothing else.
//!
//! Each chat of the window has a host of its own, with its own engine: a turn in one never
//! waits for another's, and what one says can't reach another.

/// Call first thing in `main`: an agent may start the program as its question tool's server.
pub use kael_embed::serve_question_tool_if_asked;

/// The version of Kael that turns run on.
pub use kael_embed::VERSION as KAEL_VERSION;

/// Call first thing in `main` too: an agent may start the program as its plan tool's server.
pub use kael_embed::plan::serve_if_asked as serve_plan_tool_if_asked;

/// Call in `main` before any thread starts, with the folder the window opens on: the person's
/// settings, from the environment, `config.env` and the chosen profile, count here as they do in
/// the terminal. Local-only mode is one of them.
pub fn read_settings_files(folder: &Path) {
    kael_embed::start::ensure_home();
    kael_embed::start::apply_kael_names();
    let _ = SETTINGS_FILES.set(kael_embed::start::apply_files(folder));
}

static SETTINGS_FILES: std::sync::OnceLock<kael_embed::start::Applied> = std::sync::OnceLock::new();

/// What those files said that doesn't count, and why.
pub fn settings_files_problems() -> &'static [String] {
    SETTINGS_FILES.get().map_or(&[], |files| &files.problems)
}

/// The folder that Kael's settings are kept in, whether it is there yet or not.
pub fn settings_folder() -> Option<PathBuf> {
    kael_embed::workspace::Places::from_env(Path::new("")).user
}

/// The names this program's environment has from those files. A terminal started from here reads
/// them itself: given these, it would go on with what they said when Turnout started.
pub fn names_from_settings_files() -> &'static [String] {
    SETTINGS_FILES.get().map_or(&[], |files| &files.names)
}

/// Whether the program that wrote something as process `pid` at `written_ms` still runs.
pub fn still_runs(pid: u32, written_ms: u64) -> bool {
    kael_embed::live::written_by_live(pid, written_ms)
}

/// The message that starts the build of the plan.
pub use kael_embed::plan::BUILD as BUILD_PLAN;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use kael_embed as engine;
use tokio::runtime::Handle;
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};
use tokio::sync::{oneshot, watch, Mutex, OwnedMutexGuard};

use crate::application::{Canned, Command, EnginePort, PlanRow, PlanWindow, Steer, SteerPart, Update};
use crate::domain::asks::{Approval, ApprovalAnswer, Choice, Question, Questions, Reply, Request, Retry, MERGES_WORK, MOST_LINES};
use crate::domain::diff::changed_lines;
use crate::domain::elsewhere::{Elsewhere, Place, RunningThere};
use crate::domain::limit::Limit;
use crate::domain::plan::PlanChange;
use crate::domain::session::Mode;
use crate::domain::transcript::{
    one_per_ask, Changed, Edit, Ran, Route, Step, StepState, Switch, Turn, TurnEnd, TurnEvent,
};
use crate::infrastructure::diff::from_the_top;
use crate::infrastructure::history::{self, place_of};
use crate::infrastructure::mode_news::ModeNews;
use crate::infrastructure::plainly::{as_written, plainly};
use crate::infrastructure::plan::Plans;
use crate::infrastructure::ready::{end_after, ended, in_the_window, limit_said, limit_switch, providers};
use crate::infrastructure::{forms, prefs, rules, waiting};

/// Milliseconds since the epoch.
pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// A provider's name as people write it.
pub fn provider_name(id: &str) -> String {
    match id {
        "claude" => "Claude",
        "codex" => "Codex",
        "antigravity" => "Antigravity",
        "deepseek" => "DeepSeek",
        "grok" => "Grok",
        "oathbreaker" => "Oathbreaker",
        "nanogpt" => "NanoGPT",
        other => other,
    }
    .to_owned()
}

/// One chat's engine, behind a channel. Dropped, its running turn is stopped and the engine
/// goes, with the processes it started.
pub struct EngineHost {
    commands: UnboundedSender<Command>,
    asked: Shared<Option<Asked>>,
}

impl EnginePort for EngineHost {
    fn send(&self, command: Command) {
        // The host lives as long as the runtime; a closed channel means the app is quitting.
        let _ = self.commands.send(command);
    }
}

impl Drop for EngineHost {
    fn drop(&mut self) {
        // Here and not on the runtime, which may be ending too.
        if let Some(asked) = lock(&self.asked).as_ref() {
            asked.cancel.cancel();
        }
    }
}

impl EngineHost {
    /// Starts the host on `runtime`. `questions` lets the AI ask the person things; `choices` is
    /// the window's one, for all its chats.
    pub fn start(
        runtime: &Handle,
        questions: bool,
        choices: &Choices,
    ) -> (Self, UnboundedReceiver<Update>) {
        let (commands, inbox) = unbounded_channel();
        let (updates, outbox) = unbounded_channel();
        let host = Host::new(updates, questions, choices.0.clone());
        let asked = host.asked.clone();
        runtime.spawn(host.clone().watch());
        runtime.spawn(host.run(inbox));
        (Self { commands, asked }, outbox)
    }
}

/// The answers the running turn waits for, by Turnout's id.
#[derive(Default)]
struct Waits {
    next: u64,
    permissions: HashMap<u64, oneshot::Sender<Option<engine::Decision>>>,
    questions: HashMap<u64, oneshot::Sender<Vec<engine::QuestionAnswer>>>,
    /// The engine's request id for each of ours, to tell the window when one is withdrawn.
    by_request: HashMap<String, u64>,
}

impl Waits {
    fn id_for(&mut self, request: &str) -> u64 {
        self.next = self.next.saturating_add(1);
        self.by_request.insert(request.to_owned(), self.next);
        self.next
    }
}

type Shared<T> = Arc<StdMutex<T>>;

/// The engine, once a folder is open. A running turn holds it.
type Slot = Arc<Mutex<Option<engine::Engine>>>;

/// A turn asked for: the switch that stops it, and whether anything was heard of it yet. A
/// turn stopped before the engine took it up (the engine still starting, say) ends at once,
/// and is not run when its place in the queue comes.
#[derive(Clone)]
struct Asked {
    cancel: engine::Cancel,
    begun: Arc<AtomicBool>,
}

impl Asked {
    fn new() -> Self {
        Self {
            cancel: engine::Cancel::new(),
            begun: Arc::default(),
        }
    }

    /// Takes the turn up; false when someone did already.
    fn begin(&self) -> bool {
        !self.begun.swap(true, Ordering::AcqRel)
    }
}

/// The mode the person has the chat in, where a running turn and the next one find it.
#[derive(Default)]
struct Picked {
    /// As the window last said it. The project may allow less.
    mode: Mode,
    /// Where the running turn hears of another one.
    turn: Option<watch::Sender<engine::Settings>>,
    folder: PathBuf,
    /// The project's limit as the window last heard it.
    limit: Option<Option<Limit>>,
    /// Where the chat is saved, once it is, and what is known of the mode it is saved in.
    key: Option<PathBuf>,
    news: ModeNews,
    /// The chat is saved in that mode, or it isn't the person's pick here: the engine needn't save.
    saved: bool,
    /// A pick made here couldn't be saved with the chat.
    unsaved: bool,
    /// How many picks were made here.
    picks: u64,
    /// When the saved chats had last changed as the mode was looked at.
    looked: u64,
}

impl Picked {
    /// Puts `eng` in `mode`, what the person's mode comes to. The chat is saved in it too, unless
    /// it is already, or another program picked it: saving that again would undo a later pick there.
    fn put(&self, eng: &mut engine::Engine, mode: engine::Mode) {
        if self.saved {
            eng.take_over_mode(mode);
        } else {
            eng.set_mode(mode);
        }
    }
}

/// A command that needs the engine, with what stops the turn it starts.
struct Job {
    command: Command,
    asked: Asked,
}

#[derive(Clone)]
struct Host {
    engine: Slot,
    updates: UnboundedSender<Update>,
    waits: Shared<Waits>,
    /// The turn asked for last, running or still queued.
    asked: Shared<Option<Asked>>,
    questions: bool,
    /// What goes ahead of the next message.
    carry: Shared<Carry>,
    /// Whether the chat is on screen, and the ring that says it changed: one behind it is
    /// looked after less often.
    shown: Arc<AtomicBool>,
    look: Arc<tokio::sync::Notify>,
    /// When the last turn ended.
    ended_ms: Arc<AtomicU64>,
    /// Says to other programs that the chat's session is open here.
    held: Shared<Option<engine::live::Held>>,
    /// The chat was archived or deleted: nothing more runs in it.
    gone: Arc<AtomicBool>,
    kept: Shared<Kept>,
    picked: Shared<Picked>,
    plans: Plans,
    /// Changes by hand from before the chat's conversation was known, in order.
    plans_early: Shared<Vec<PlanChange>>,
    /// What the person was told of the project's servers and rules that wait for their yes.
    told: Shared<waiting::Told>,
}

/// What waits to go ahead of the person's next message: it is let go only once a model answered
/// one that had it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
struct Carry {
    /// The summary that `/compact` left in place of the chat.
    summary: Option<String>,
    /// The `!command`s the person ran since the last message, with what they printed.
    ran: Vec<String>,
}

impl Carry {
    /// `prompt` with everything that waits ahead of it.
    fn ahead_of(&self, prompt: String) -> String {
        let notes: Vec<&str> = self.summary.iter().chain(&self.ran).map(String::as_str).collect();
        if notes.is_empty() {
            return prompt;
        }
        format!("{}{CARRIED}{prompt}", notes.join("\n\n"))
    }

    /// The turn that all this went ahead of ended so. Its summary went to the store with it, but
    /// a model that failed or was stopped doesn't know it.
    fn turn_ended(&mut self, status: engine::TurnStatus) {
        if status == engine::TurnStatus::Answered {
            *self = Self::default();
        }
    }

    /// What waits in a chat opened again, with the turns `saved`: what went ahead of the messages
    /// since the last one that was answered.
    fn left_in(saved: &[engine::SavedTurn]) -> Self {
        let unanswered = saved.iter().rev().filter(|t| !t.note).take_while(|t| !t.ok);
        let notes = unanswered.filter_map(|t| notes_ahead(&t.prompt)).map(|(notes, _)| notes.to_owned()).next();
        Self { summary: notes, ran: Vec::new() }
    }
}

/// The mode, model, effort and helpers kept for the next session, as last read or written here.
/// The engines of all the window's chats share one, so that a choice made in one chat is news to
/// none of the others.
#[derive(Clone, Default)]
pub struct Choices(Shared<Kept>);

/// Held while the choices are written, so that the look for the terminal's changes never reads
/// them half written.
#[derive(Default)]
struct Kept {
    steer: Option<Steer>,
    /// Whether that was written by this window.
    from_window: bool,
    /// The window's own choice written last, as it counts them, and the last one of each kind.
    keeps: u64,
    last: Vec<(SteerPart, u64)>,
    /// How many times something else changed them.
    changes: u64,
}

/// Whether `command` starts a turn, which Stop must be able to stop.
fn starts_a_turn(command: &Command) -> bool {
    matches!(
        command,
        Command::Send { .. } | Command::Shell { .. } | Command::Canned { .. } | Command::Compact { .. }
    )
}

impl Host {
    fn new(updates: UnboundedSender<Update>, questions: bool, kept: Shared<Kept>) -> Self {
        Self {
            engine: Arc::new(Mutex::new(None)),
            updates,
            waits: Arc::default(),
            asked: Arc::default(),
            questions,
            carry: Arc::default(),
            shown: Arc::new(AtomicBool::new(true)),
            look: Arc::default(),
            ended_ms: Arc::default(),
            held: Arc::default(),
            gone: Arc::default(),
            kept,
            picked: Arc::default(),
            plans: Plans::default(),
            plans_early: Arc::default(),
            told: Arc::default(),
        }
    }

    /// Handles Stop, the answers to waits and Keep at once, none of which needs the engine,
    /// and hands every other command, in order, to the engine's queue.
    ///
    /// Opening waits until the chat has been looked at for a moment, or something needs its
    /// engine: starting one asks every provider's CLI, and a person going down the list looks
    /// at many chats they ask nothing of.
    async fn run(self, mut inbox: UnboundedReceiver<Command>) {
        let (jobs, queue) = unbounded_channel();
        tokio::spawn(self.clone().work(queue));
        let mut opening: Option<Job> = None;
        loop {
            let settled = opening.is_some() && self.shown.load(Ordering::Relaxed);
            let command = tokio::select! {
                command = inbox.recv() => command,
                () = tokio::time::sleep(SETTLED), if settled => {
                    if let Some(job) = opening.take() {
                        let _ = jobs.send(job);
                    }
                    continue;
                }
            };
            let Some(command) = command else { break };
            match command {
                Command::Shown(shown) => {
                    if self.shown.swap(shown, Ordering::Relaxed) != shown {
                        self.look.notify_one();
                    }
                }
                Command::Forget { key } => {
                    opening = None;
                    self.forget(key);
                }
                Command::Keep { steer, choice, keeps } => {
                    if let Some(state) = engine::state_dir() {
                        if let Some(stays) = keep_steer(&self.kept, &state, (&steer, choice), keeps) {
                            let mode = (choice == SteerPart::Mode).then_some(steer.mode);
                            let unsaved = lock(&self.picked).unsaved;
                            self.tell(Update::Problem(not_kept(mode, &stays, unsaved)));
                        }
                    }
                }
                Command::Stop => {
                    let asked = lock(&self.asked).clone();
                    if let Some(asked) = asked {
                        asked.cancel.cancel();
                        if asked.begin() {
                            self.tell(Update::Turn(TurnEvent::Ended(TurnEnd::Stopped)));
                        }
                    }
                }
                Command::Approve { id, answer } => {
                    let sender = lock(&self.waits).permissions.remove(&id);
                    if let (Some(_), ApprovalAnswer::No(said)) = (&sender, &answer) {
                        // What was said goes to the model; the turn shows it too.
                        if let Some(note) = rules::told(said) {
                            self.tell(Update::Turn(TurnEvent::Note(note)));
                        }
                    }
                    if let Some(sender) = sender {
                        let _ = sender.send(Some(decision(answer)));
                    }
                }
                Command::Answer { id, replies } => {
                    let sender = lock(&self.waits).questions.remove(&id);
                    if let Some(sender) = sender {
                        let _ = sender.send(replies.into_iter().map(answer).collect());
                    }
                }
                Command::Plan(change) if self.change_plan_now(&change) => {}
                command => {
                    match &command {
                        Command::Mode(mode) => self.pick(*mode),
                        Command::Send { steer, .. } | Command::Canned { steer, .. } => {
                            let mut picked = lock(&self.picked);
                            let mode = picked.news.sends_in(steer.mode, picked.mode);
                            picked.saved &= mode == picked.mode;
                            picked.mode = mode;
                        }
                        Command::Open { folder, resume, mode, .. } => {
                            let mut picked = lock(&self.picked);
                            picked.mode = *mode;
                            picked.folder = PathBuf::from(folder);
                            picked.key = resume.as_deref().map(PathBuf::from);
                            if picked.key.is_some() {
                                picked.news = ModeNews::opened_in(*mode);
                            }
                            self.held(&mut picked);
                        }
                        _ => {}
                    }
                    if opening.is_some() && matches!(command, Command::Mode(_)) {
                        continue;
                    }
                    let asked = Asked::new();
                    if starts_a_turn(&command) {
                        *lock(&self.asked) = Some(asked.clone());
                    }
                    let opens = matches!(command, Command::Open { .. });
                    let job = Job { command, asked };
                    if opens {
                        opening = Some(job);
                        continue;
                    }
                    if let Some(first) = opening.take() {
                        let _ = jobs.send(first);
                    }
                    let _ = jobs.send(job);
                }
            }
        }
        // The window let the chat go: end what runs in it, and have the watcher end too.
        if let Some(asked) = lock(&self.asked).as_ref() {
            asked.cancel.cancel();
        }
        self.look.notify_one();
    }

    /// The chat's session, saved under `key`, was archived or deleted: stops its turn and lets
    /// the engine go. A turn that was running saves as it ends, which would bring a deleted
    /// session back, so it is deleted again then.
    fn forget(&self, key: Option<String>) {
        self.gone.store(true, Ordering::Release);
        if let Some(asked) = lock(&self.asked).as_ref() {
            asked.cancel.cancel();
        }
        let slot = self.engine.clone();
        tokio::spawn(async move {
            let deleted = key
                .map(PathBuf::from)
                .filter(|key| engine::saved_chat(key).is_none());
            *slot.lock().await = None;
            if let Some(key) = deleted.filter(|key| engine::saved_chat(key).is_some()) {
                let _ = engine::delete_chats(&[key]);
            }
        });
    }

    /// Says to other programs which session is open here: the chat on screen's, and one whose
    /// turn runs behind it. One only kept ready isn't open to the person.
    fn hold(&self, session: Option<&Path>) {
        let mut held = lock(&self.held);
        if held.is_none() {
            *held = engine::state_dir()
                .map(|state| engine::live::Held::new(&state, engine::live::DESKTOP));
        }
        if let Some(held) = held.as_mut() {
            held.hold(session, now_ms());
        }
    }

    /// The engine's queue: each command takes the engine in the order it came, waiting
    /// while a turn holds it. A turn keeps the engine until it ends, in a task of its own.
    async fn work(self, mut queue: UnboundedReceiver<Job>) {
        while let Some(Job { command, asked }) = queue.recv().await {
            let mut guard = self.engine.clone().lock_owned().await;
            if self.gone.load(Ordering::Acquire)
                || (starts_a_turn(&command) && !asked.begin())
            {
                continue;
            }
            let cancel = asked.cancel;
            match command {
                Command::Open { folder, resume, shown, .. } => {
                    self.open(&mut guard, folder, resume, shown).await;
                }
                Command::Mode(_) => {
                    if let Some(eng) = guard.as_mut() {
                        self.leave_in_picked(eng);
                    }
                }
                Command::Switch { provider, on } => {
                    if let Some(eng) = guard.as_mut() {
                        self.switch(eng, &provider, on);
                    }
                }
                Command::LookAgain => {
                    if let Some(eng) = guard.as_mut() {
                        eng.refresh_providers().await;
                        self.tell(Update::Providers(providers(eng)));
                    }
                }
                Command::Send {
                    text,
                    attachments,
                    steer,
                } => {
                    let folder = guard.as_ref().map(|eng| eng.dir()).unwrap_or(Path::new(""));
                    let ask = Ask::written(text, attachments, folder);
                    self.send(guard, ask, steer, cancel);
                }
                Command::Canned { ask, words, steer } => {
                    let ask = Ask::canned(ask, words.as_deref(), guard.as_ref());
                    self.send(guard, ask, steer, cancel);
                }
                Command::Compact { focus } => self.compact(guard, focus, cancel),
                Command::Shell { command } => self.shell(guard, command, cancel),
                Command::Undo => self.undo(guard.as_mut()),
                Command::Rename(name) => {
                    if let Some(eng) = guard.as_mut() {
                        // Turns the terminal saved since come first, or this save would split
                        // the session in two.
                        self.catch_up(eng, Place::Terminal);
                        engine::name_session(eng, Some(&name));
                    }
                }
                // The chat had no conversation yet when it was asked for, and may have now.
                Command::Plan(_) => match guard.as_mut() {
                    _ if lock(&self.plans_early).is_empty() => {}
                    Some(eng) => {
                        eng.start_conversation();
                        self.follow_plan(eng);
                    }
                    None => {
                        lock(&self.plans_early).clear();
                        let why = "The plan stayed as it was: this chat could not be opened.";
                        self.tell(Update::Problem(why.into()));
                    }
                },
                // Handled in `run`, without the engine.
                Command::Keep { .. }
                | Command::Shown(_)
                | Command::Forget { .. }
                | Command::Stop
                | Command::Approve { .. }
                | Command::Answer { .. } => {}
            }
        }
    }

    /// The person's mode as far as the project allows it. The limit is read each time, and the
    /// window hears of it when it is news.
    fn held(&self, picked: &mut Picked) -> engine::Mode {
        let limit = prefs::limit(&picked.folder);
        // As in the window, a limit that goes away later doesn't bring the mode before it back.
        let mode = limit.as_ref().map_or(picked.mode, |l| l.held(picked.mode));
        // The person's pick stays saved with the chat for the programs that need not hold it.
        picked.saved |= mode != picked.mode && picked.key.is_some();
        picked.mode = mode;
        if picked.limit.as_ref() != Some(&limit) {
            picked.limit = Some(limit.clone());
            self.tell(Update::Limit(limit));
        }
        prefs::engine_mode(picked.mode)
    }

    /// The project's limit may have changed: a running turn goes by it from here too.
    fn look_at_limit(&self) {
        let mut picked = lock(&self.picked);
        if picked.folder.as_os_str().is_empty() {
            return;
        }
        let mode = self.held(&mut picked);
        if let Some(turn) = &picked.turn {
            turn.send_if_modified(|settings| std::mem::replace(&mut settings.mode, mode) != mode);
        }
    }

    /// Notes where `eng` saves the chat, so its mode there can be looked at while a turn holds `eng`.
    fn know_where_saved(&self, eng: &engine::Engine) {
        let mut picked = lock(&self.picked);
        let key = eng.session_path();
        if picked.key.as_deref() == key {
            return;
        }
        picked.key = key.map(Path::to_path_buf);
        // Just saved for the first time: what is picked elsewhere from here on is news.
        picked.news = eng.chat_mode().map(prefs::window_mode).map(ModeNews::opened_in).unwrap_or_default();
    }

    /// Another program that has the chat open may have picked its mode since: see [`ModeNews`]. A
    /// running turn goes on in that from here. Whether the chat is in another mode now.
    fn look_at_saved_mode(&self) -> bool {
        let mut picked = lock(&self.picked);
        let (Some(key), Some(state)) = (picked.key.clone(), engine::state_dir()) else { return false };
        // The mode is read out of the whole chat, so only after something was saved.
        let changed = history::changed_ms(&state);
        if changed == picked.looked && now_ms().saturating_sub(changed) > SETTLES_MS {
            return false;
        }
        picked.looked = changed;
        // Read with the lock held: a pick made here in between would look like news.
        let Some(saved) = engine::chat_left_in(&key).map(prefs::window_mode) else { return false };
        let now = picked.mode;
        let Some(mode) = picked.news.look(saved, now) else { return false };
        picked.mode = mode;
        picked.saved = true;
        let held = self.held(&mut picked);
        if let Some(turn) = &picked.turn {
            turn.send_modify(|settings| settings.put_mode(held, true));
        }
        self.tell(Update::PickedElsewhere {
            mode: picked.mode,
            picks: picked.picks,
        });
        true
    }

    /// The person picked `mode`: the chat is saved in it at once, and a running turn goes on in it
    /// from here.
    fn pick(&self, mode: Mode) {
        let mut picked = lock(&self.picked);
        picked.picks = picked.picks.saturating_add(1);
        picked.mode = mode;
        let held = self.held(&mut picked);
        let saved = picked.key.as_deref().map(|key| engine::leave_chat_in(key, held));
        picked.saved = saved == Some(true);
        picked.unsaved = saved == Some(false);
        let in_mode = picked.saved.then_some(picked.mode);
        picked.news.picked_here(in_mode);
        if let Some(turn) = &picked.turn {
            turn.send_modify(|settings| settings.put_mode(held, picked.saved));
        }
        if picked.unsaved {
            let mode = picked.mode.label();
            self.tell(Update::Problem(format!(
                "Couldn't save {mode} for this chat. It counts until you close Turnout."
            )));
        }
    }

    /// Puts `eng`, which runs no turn, in the person's mode.
    fn leave_in_picked(&self, eng: &mut engine::Engine) {
        // Turns the terminal saved since come first, or this save would split the session in two.
        self.catch_up(eng, Place::Terminal);
        let alone = engine::state_dir().zip(eng.session_path()).is_some_and(|(state, key)| {
            engine::live::open_elsewhere(&state, key, &engine::live::open_alive).is_empty()
        });
        if alone {
            eng.claim_workers();
        }
        let mut picked = lock(&self.picked);
        let mode = self.held(&mut picked);
        picked.put(eng, mode);
    }

    fn tell(&self, update: Update) {
        let _ = self.updates.send(update);
    }

    /// Turns the AI called `provider` on or off for every chat, here and in the terminal.
    fn switch(&self, eng: &mut engine::Engine, provider: &str, on: bool) {
        let Ok(id) = provider.parse() else { return };
        let (name, now) = (provider_name(provider), if on { "on" } else { "off" });
        self.tell(Update::Problem(match eng.runtime.switch(id, on, now_ms()) {
            Ok(_) if !on && !providers(eng).iter().any(|p| p.ready) => {
                format!("{name} is off, here and in the terminal. Now no AI is left to take a turn.")
            }
            Ok(_) => format!("{name} is {now}, here and in the terminal."),
            Err(e) => format!("Couldn't save that {name} is {now}: {e}. It lasts until this chat closes."),
        }));
        self.tell(Update::Providers(providers(eng)));
    }

    /// Does `change` at once, or keeps it until the conversation is known; false then.
    fn change_plan_now(&self, change: &PlanChange) -> bool {
        let mut early = lock(&self.plans_early);
        if early.is_empty() && self.change_plan(change) {
            return true;
        }
        early.push(change.clone());
        false
    }

    /// The chat's plan is the one of `eng`'s conversation, which may have just become known:
    /// what the person changed before that is done now.
    fn follow_plan(&self, eng: &engine::Engine) {
        self.plans.follow(eng);
        self.do_early_changes();
    }

    fn do_early_changes(&self) {
        lock(&self.plans_early).retain(|change| !self.change_plan(change));
    }

    /// Changes the plan in the store, where the AI's tool changes it too, and shows what came of
    /// it. False when the chat's conversation isn't known yet.
    fn change_plan(&self, change: &PlanChange) -> bool {
        let Some(done) = self.plans.change(change) else {
            return false;
        };
        if let Err(why) = done {
            self.tell(Update::Problem(format!("The plan stayed as it was: {why}.")));
        }
        self.show_plan();
        true
    }

    /// Tells the window of the plan when it changed, whoever changed it.
    fn show_plan(&self) {
        if self.gone.load(Ordering::Acquire) {
            return;
        }
        if let Some(plan) = self.plans.look() {
            self.tell(Update::Plan(plan));
        }
    }

    async fn open(
        &self,
        slot: &mut Option<engine::Engine>,
        folder: String,
        resume: Option<String>,
        shown: usize,
    ) {
        let dir = PathBuf::from(&folder);
        let mode = self.held(&mut lock(&self.picked));
        let built = {
            // One at a time: the first asks the providers' CLIs, the ones after it use what
            // it heard.
            let _alone = STARTING.lock().await;
            engine::build_desktop_engine_asking(
                dir.clone(),
                mode,
                false,
                engine::Pin::Auto,
                true,
                self.questions,
            )
            .await
        };
        let mut eng = built.engine;
        if let Some(key) = &resume {
            let path = Path::new(key);
            let resumed = if dir.is_dir() {
                eng.resume_from(path)
            } else {
                eng.resume_moved(path)
            };
            // The limit may have it in another mode than the one it was left in, which stays saved
            // until the person picks another; one that has none gets this one with its next turn.
            if eng.chat_mode().is_some() {
                eng.take_over_mode(eng.mode());
            } else {
                eng.leave_saved_mode();
            }
            if resumed.is_ok() {
                *lock(&self.carry) = Carry::left_in(&engine::saved_turns(&eng));
            }
            if let Err(error) = resumed {
                self.tell(Update::Problem(format!(
                    "Couldn't go on with this chat: {error}. Your next message starts a new one."
                )));
            }
        }
        if eng.mode() != self.held(&mut lock(&self.picked)) {
            self.leave_in_picked(&mut eng);
        }
        self.follow_plan(&eng);
        self.show_plan();
        self.tell(Update::Providers(providers(&eng)));
        self.await_a_model(&mut eng).await;
        let newest = eng.sessions.turns().saturating_sub(shown);
        let mut last = engine::saved_turns_from(&eng, eng.sessions.turns().saturating_sub(8));
        last.retain(|t| !t.note);
        let context = context_window(last.last(), eng.sessions.context_tokens_estimate());
        self.tell(Update::Ready {
            came: match newest {
                0 => Vec::new(),
                _ => shown_turns(engine::saved_turns_from(&eng, shown)),
            },
            context,
        });
        self.tell(Update::Providers(providers(&eng)));
        self.tell(Update::Plans(plans(&eng)));
        self.tell(Update::Models(
            engine::catalog_models()
                .into_iter()
                .map(|(p, m)| (p.to_string(), m.to_owned()))
                .collect(),
        ));
        *slot = Some(eng);
    }

    /// A provider whose CLI was too slow for the first round of asking is asked again behind
    /// it, with more time. While none can answer yet, the chat isn't ready: a message sent now
    /// waits for the first that can rather than fail.
    async fn await_a_model(&self, eng: &mut engine::Engine) {
        eng.runtime.retry_slow_probes(|_| {});
        while !providers(eng).iter().any(|p| p.ready)
            && eng.runtime.still_asking()
            && !self.updates.is_closed()
            && !self.gone.load(Ordering::Acquire)
        {
            tokio::time::sleep(Duration::from_millis(100)).await;
            eng.runtime.absorb_late();
        }
    }

    /// `/compact`: a read-only turn summarises the session; when a summary comes back, the
    /// engine starts a fresh session of the same conversation, with its plan and its workers, and
    /// the summary goes ahead of the next message.
    fn compact(
        &self,
        mut guard: OwnedMutexGuard<Option<engine::Engine>>,
        focus: Option<String>,
        cancel: engine::Cancel,
    ) {
        let (updates, waits, carry, host_plans) = (
            self.updates.clone(),
            self.waits.clone(),
            self.carry.clone(),
            self.plans.clone(),
        );
        let host = self.clone();
        tokio::spawn(async move {
            let Some(eng) = guard.as_mut() else { return };
            let turns = engine::saved_turns(eng).iter().filter(|t| !t.note).count();
            if turns == 0 {
                // A summary of nothing would take the place of the one that waits.
                let nothing = "There is nothing new to compact, so the chat is as it was.";
                let _ = updates.send(Update::Turn(TurnEvent::Ended(TurnEnd::Failed(nothing.into()))));
                return;
            }
            let prompt = engine::canned::compact_prompt(focus.as_deref(), &eng.sessions);
            let mut ui = TurnoutUi {
                updates: updates.clone(),
                waits,
                answering: false,
                plans: Plans::default(),
                folder: eng.dir().to_path_buf(),
                running: None,
                limited: false,
            };
            host.tell_what_waits(eng);
            let report = {
                let context = eng.summary_context();
                context
                    .engine
                    .run_cancellable(&prompt, &mut ui, &cancel)
                    .await
            };
            let _ = updates.send(Update::Turn(TurnEvent::Spent(spent(&report))));
            let summary = report.text.trim();
            let known = providers(eng);
            if report.status != engine::TurnStatus::Answered || summary.is_empty() {
                let pick = prefs::pick(eng.pin());
                let (limits, end) = ended(&report, ui.limited, &known, &pick, now_ms());
                let end = no_summary(end, !limits.is_empty(), ui.limited);
                for limit in limits {
                    let _ = updates.send(Update::Turn(TurnEvent::Switched(limit)));
                }
                let _ = updates.send(Update::Turn(TurnEvent::Ended(end)));
                let _ = updates.send(Update::Providers(known));
                let _ = updates.send(Update::Plans(plans(eng)));
                return;
            }
            eng.continue_session();
            // The new session is in the store only from its first turn on.
            host_plans.unsaved(true);
            lock(&carry).summary = Some(engine::canned::compact_note(summary));
            // First, for a queued message starts as the turn ends, and is no part of what goes.
            let _ = updates.send(Update::Compacted { turns });
            let _ = updates.send(Update::Turn(TurnEvent::Ended(TurnEnd::Done)));
        });
    }

    /// `!command`: runs a shell command in the folder as a turn of one step, streaming what it
    /// prints. What it printed goes ahead of the next message, as in the terminal.
    fn shell(
        &self,
        guard: OwnedMutexGuard<Option<engine::Engine>>,
        command: String,
        cancel: engine::Cancel,
    ) {
        let (updates, carry) = (self.updates.clone(), self.carry.clone());
        tokio::spawn(async move {
            let Some(dir) = guard.as_ref().map(|eng| eng.dir().to_path_buf()) else {
                let _ = updates.send(Update::Turn(TurnEvent::Ended(TurnEnd::Failed(
                    "No folder is open.".into(),
                ))));
                return;
            };
            let _ = updates.send(Update::Turn(TurnEvent::StepStarted(format!("Bash {command}"))));
            let run = {
                let (command, updates, cancel) = (command.clone(), updates.clone(), cancel.clone());
                tokio::task::spawn_blocking(move || {
                    crate::infrastructure::shell::run(
                        &command,
                        &dir,
                        &|| cancel.is_cancelled(),
                        &mut |out| {
                            let _ = updates
                                .send(Update::Turn(TurnEvent::StepOutput(out.to_owned())));
                        },
                    )
                })
                .await
            };
            let ran = run.unwrap_or_else(|_| crate::infrastructure::shell::Ran {
                failed: Some("The command stopped unexpectedly.".into()),
                ..Default::default()
            });
            let output = match &ran.failed {
                Some(why) => format!("Couldn't start it: {why}"),
                None => ran.output.clone(),
            };
            let _ = updates.send(Update::Turn(TurnEvent::StepFinished {
                ok: ran.ok(),
                output,
            }));
            lock(&carry).ran.push(shell_note(&command, &ran));
            let end = if ran.stopped { TurnEnd::Stopped } else { TurnEnd::Done };
            let _ = updates.send(Update::Turn(TurnEvent::Ended(end)));
            drop(guard);
        });
    }

    /// Runs a turn in a task of its own, which keeps the engine (`guard`) until it ends.
    fn send(
        &self,
        mut guard: OwnedMutexGuard<Option<engine::Engine>>,
        ask: Ask,
        steer: Steer,
        cancel: engine::Cancel,
    ) {
        let Ask { shown: text, prompt, attachments } = ask;
        let host = self.clone();
        let updates = self.updates.clone();
        let waits = self.waits.clone();
        let carry = self.carry.clone();
        tokio::spawn(async move {
            let Some(eng) = guard.as_mut() else {
                let _ = updates.send(Update::Turn(TurnEvent::Ended(TurnEnd::Failed(
                    "No folder is open.".into(),
                ))));
                return;
            };
            let before = host.begin_in_picked(eng, &steer);
            eng.runtime.absorb_late();
            // Watch the planner's workers while the turn runs.
            let watching = Arc::new(std::sync::atomic::AtomicBool::new(true));
            let team = eng.state_dir().map(Path::to_path_buf).map(|state| {
                let conversation = eng.start_conversation();
                let project = eng.dir().to_path_buf();
                (state, project, conversation, now_ms())
            });
            if let Some((state, project, conversation, since)) = team.clone() {
                let updates = updates.clone();
                let watching = watching.clone();
                tokio::spawn(async move {
                    let mut last = None;
                    while watching.load(std::sync::atomic::Ordering::Relaxed) {
                        let (state, project, conversation) =
                            (state.clone(), project.clone(), conversation.clone());
                        let now = tokio::task::spawn_blocking(move || {
                            crate::infrastructure::team::read(
                                &state,
                                &project,
                                &conversation,
                                since,
                                now_ms(),
                            )
                        })
                        .await
                        .unwrap_or_default();
                        if last.as_ref() != Some(&now) {
                            let _ = updates.send(Update::Workers(now.clone()));
                            last = Some(now);
                        }
                        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                    }
                });
            }
            host.catch_up(eng, Place::Terminal);
            eng.start_conversation();
            host.follow_plan(eng);
            host.show_plan();
            host.hold(eng.session_path());
            let running = eng.state_dir().map(|state| {
                engine::live::RunningTurn::begin(
                    state,
                    eng.dir(),
                    eng.session_path(),
                    engine::live::DESKTOP,
                    &text,
                    now_ms(),
                )
            });
            eng.read_prompt_route(&text);
            let images: Vec<PathBuf> = attachments
                .iter()
                .map(PathBuf::from)
                .filter(|p| is_image(p))
                .collect();
            eng.attach_images(images);
            // The engine is this turn's until it ends, so nothing is added meanwhile.
            let prompt = lock(&carry).ahead_of(prompt);
            let mut ui = TurnoutUi {
                updates: updates.clone(),
                waits,
                answering: false,
                plans: host.plans.clone(),
                folder: eng.dir().to_path_buf(),
                running,
                limited: false,
            };
            host.tell_what_waits(eng);
            let report = eng.run_cancellable(&prompt, &mut ui, &cancel).await;
            lock(&carry).turn_ended(report.status);
            host.end_in_picked(eng, &before);
            if let Some(running) = ui.running.take() {
                running.end();
            }
            host.ended_ms.store(now_ms(), Ordering::Relaxed);
            host.hold(eng.session_path());
            if let Some(usage) = &report.usage {
                if let (Some(used), Some(window)) = (usage.context_tokens, usage.window_tokens) {
                    let _ = updates.send(Update::Turn(TurnEvent::Context {
                        used,
                        window: u64::from(window),
                    }));
                }
            }
            let _ = updates.send(Update::Turn(TurnEvent::Spent(spent(&report))));
            if let Some(changed) = changed_by(&report, eng.dir()) {
                let _ = updates.send(Update::Turn(TurnEvent::Changed(changed)));
            }
            host.show_plan();
            watching.store(false, std::sync::atomic::Ordering::Relaxed);
            if let Some((state, project, conversation, since)) = team {
                let workers = crate::infrastructure::team::read(
                    &state,
                    &project,
                    &conversation,
                    since,
                    now_ms(),
                );
                let _ = updates.send(Update::Workers(workers));
            }
            let known = providers(eng);
            let (limits, end) = ended(&report, ui.limited, &known, &steer.pick, now_ms());
            for limit in limits {
                let _ = updates.send(Update::Turn(TurnEvent::Switched(limit)));
            }
            let _ = updates.send(Update::Turn(TurnEvent::Ended(end)));
            let _ = updates.send(Update::Undoable(eng.last_changes().is_some()));
            if let Some(path) = eng.session_path() {
                host.plans.unsaved(false);
                let _ = updates.send(Update::Saved(path.display().to_string()));
            }
            let _ = updates.send(Update::Providers(known));
            let _ = updates.send(Update::Plans(plans(eng)));
        });
    }

    /// Says in the turn that starts what the project brings along that no AI gets yet.
    fn tell_what_waits(&self, eng: &mut engine::Engine) {
        for news in waiting::news(eng, &mut lock(&self.told)) {
            self.tell(Update::Turn(TurnEvent::Note(news)));
        }
    }

    /// A turn steered by `steer` is about to start on `eng`: it starts in the mode the person has
    /// the chat in by now, and hears of each other one they pick. What `eng` is set to.
    fn begin_in_picked(&self, eng: &mut engine::Engine, steer: &Steer) -> engine::Settings {
        self.know_where_saved(eng);
        self.look_at_saved_mode();
        let mut picked = lock(&self.picked);
        apply_steer(eng, steer);
        let mode = self.held(&mut picked);
        if eng.mode() != mode {
            picked.put(eng, mode);
        }
        let settings = eng.settings();
        let (turn, news) = watch::channel(settings.clone());
        eng.follow_settings(Some(news));
        picked.turn = Some(turn);
        settings
    }

    /// The turn that began with `before` is over: `eng` stays in the mode picked last.
    fn end_in_picked(&self, eng: &mut engine::Engine, before: &engine::Settings) {
        if let Some(turn) = lock(&self.picked).turn.take() {
            let after = turn.borrow().clone();
            eng.take_settings(before, after);
        }
        self.know_where_saved(eng);
    }

    fn undo(&self, eng: Option<&mut engine::Engine>) {
        let Some(eng) = eng else { return };
        if eng.last_changes().is_none() {
            self.tell(Update::Undone(nothing_to_undo(eng).to_owned()));
            self.tell(Update::Undoable(false));
            return;
        }
        let line = match eng.undo_last() {
            Ok(report) => {
                let n = report
                    .restored
                    .len()
                    .saturating_add(report.removed.len())
                    .saturating_add(report.recreated.len());
                format!(
                    "Undid the last turn's edits to {n} file{}.",
                    if n == 1 { "" } else { "s" }
                )
            }
            Err(error) => {
                let why = error.to_string();
                let why = why.strip_prefix("not undone: ").unwrap_or(&why);
                format!("No files were put back: {why}.")
            }
        };
        self.show_plan();
        self.tell(Update::Undone(line));
        self.tell(Update::Undoable(eng.last_changes().is_some()));
    }
}

/// Why there is nothing to put back, in the window's words: the engine keeps the files of
/// the newest turn run here, once, so after an undo, after reopening, or when that turn changed
/// nothing, there are none.
fn nothing_to_undo(eng: &engine::Engine) -> &'static str {
    let put_back = eng.sessions.log().last().is_some_and(|r| r.is_note());
    if put_back {
        "Nothing to put back: the last turn's files were already put back."
    } else {
        "Nothing to put back: only the files of the newest turn run in this window can be put back, and it changed none."
    }
}

/// How a compact without a summary ended, when its turn ended as `end`: with the limits that kept
/// every model from it in `end`'s words (`worded`), or after an AI hit its limit in it (`limited`).
fn no_summary(end: TurnEnd, worded: bool, limited: bool) -> TurnEnd {
    const AS_IT_WAS: &str = "No summary came back, so the chat is as it was.";
    match end {
        TurnEnd::NoRoute(why) if worded => TurnEnd::NoRoute(format!("{AS_IT_WAS} {why}")),
        TurnEnd::NoRoute(_) if limited => end,
        TurnEnd::Stopped => end,
        _ => TurnEnd::Failed(AS_IT_WAS.to_owned()),
    }
}

/// What joins the notes that go ahead of a prompt to the prompt.
const CARRIED: &str = "\n\n---\n\n";

/// How the note of a `!command` starts.
const RAN: &str = "The person ran `";

/// What the model is told of a `!command` the person ran, ahead of their next message.
fn shell_note(command: &str, ran: &crate::infrastructure::shell::Ran) -> String {
    let how = match (&ran.failed, ran.stopped, ran.code) {
        (Some(why), _, _) => format!("it could not start: {why}"),
        (_, true, _) => "the person stopped it".to_owned(),
        (_, _, Some(code)) => format!("exit code {code}"),
        _ => "it was killed".to_owned(),
    };
    let printed = if ran.output.trim().is_empty() {
        "It printed nothing.".to_owned()
    } else {
        let tail = if ran.truncated { " (the last lines only)" } else { "" };
        format!("What it printed{tail}:\n````\n{}\n````", ran.output)
    };
    format!("{RAN}{command}` in the project folder themselves ({how}). {printed}")
}

/// What a saved turn shows as the person's message: for a `/commit` or `/pr` turn the same
/// short words it showed while it ran ("Commit the changes"), not the long prompt the engine
/// saved and the model read. What Turnout put ahead of a message is no part of it.
fn shown_prompt(prompt: String) -> String {
    match canned_of(&prompt) {
        Some((ask, words)) => ask.shown(words),
        None => match notes_ahead(&prompt) {
            Some((_, said)) => as_written(said.to_owned()),
            None => as_written(prompt),
        },
    }
}

/// What Turnout put ahead of a message, and the message: a `/compact` summary, what a `!command`
/// printed. `None` when nothing is ahead of it.
fn notes_ahead(prompt: &str) -> Option<(&str, &str)> {
    let summary = engine::canned::compact_note("");
    let noted = [summary.trim_end(), RAN].iter().any(|start| prompt.starts_with(start));
    prompt.rsplit_once(CARRIED).filter(|_| noted)
}

/// The canned ask a saved prompt is, if any (after a note carried over from `/compact`), with
/// what the person said about it: the `/commit` prompt, or a `/pr` prompt, whose middle names
/// the branch and base, so it's known by the start and end every `/pr` prompt shares.
fn canned_of(prompt: &str) -> Option<(Canned, Option<&str>)> {
    /// Stands for the person's words.
    const WORDS: &str = "\u{0}";
    let commit = engine::canned::commit_prompt(None);
    // Its end is the person's, and may have a line like the one after a note.
    let after_note = || prompt.find(&format!("{CARRIED}{commit}")).map(|at| &prompt[at + CARRIED.len()..]);
    let committed = if prompt.starts_with(&commit) { Some(prompt) } else { after_note() };
    if let Some(asked) = committed {
        let with_words = engine::canned::commit_prompt(Some(WORDS));
        let words = with_words
            .split_once(WORDS)
            .and_then(|(before, after)| asked.strip_prefix(before)?.strip_suffix(after));
        return Some((Canned::Commit, words));
    }
    let asked = prompt.rsplit_once(CARRIED).map_or(prompt, |(_, p)| p);
    let shapes = [
        engine::canned::pr_prompt(None, Some("main"), Some("fix it")),
        engine::canned::pr_prompt(Some("dev"), Some("feature"), None),
        engine::canned::pr_prompt(None, None, None),
    ];
    let (mut head, mut tail) = (shapes[0].as_str(), shapes[0].as_str());
    for shape in &shapes[1..] {
        head = common_start(head, shape);
        tail = common_end(tail, shape);
    }
    (!head.is_empty()
        && asked.len() >= head.len() + tail.len()
        && asked.starts_with(head)
        && asked.ends_with(tail))
    .then_some((Canned::PullRequest, None))
}

/// The start `a` shares with `b`.
fn common_start<'a>(a: &'a str, b: &str) -> &'a str {
    let len = a
        .char_indices()
        .zip(b.chars())
        .take_while(|((_, x), y)| x == y)
        .last()
        .map_or(0, |((i, c), _)| i + c.len_utf8());
    &a[..len]
}

/// The end `a` shares with `b`.
fn common_end<'a>(a: &'a str, b: &str) -> &'a str {
    let len: usize = a
        .chars()
        .rev()
        .zip(b.chars().rev())
        .take_while(|(x, y)| x == y)
        .map(|(c, _)| c.len_utf8())
        .sum();
    &a[a.len() - len..]
}

/// The `/commit` or `/pr` prompt for the folder `eng` has open; a commit's with the person's `words`.
fn canned(eng: Option<&engine::Engine>, ask: Canned, words: Option<&str>) -> String {
    match ask {
        Canned::Commit => engine::canned::commit_prompt(words),
        Canned::PullRequest => {
            let branch = eng.and_then(|e| engine::canned::current_branch(e.dir()));
            let task = eng
                .and_then(|e| engine::saved_turns(e).into_iter().find(|t| !t.note))
                .map(|t| shown_prompt(t.prompt));
            engine::canned::pr_prompt(None, branch.as_deref(), task.as_deref())
        }
    }
}

/// How often Turnout looks at the session in the other program, while the chat is on screen or
/// a turn runs there.
const LOOK_EVERY: Duration = Duration::from_secs(1);

/// How often it looks for a chat behind the one on screen. Opening the chat looks at once.
const LOOK_BEHIND: Duration = Duration::from_secs(10);

/// For how long after the saved chats changed the same change time may hide another change, in ms.
const SETTLES_MS: u64 = 2_000;

/// How long a chat behind counts as open here after its turn ended.
const HELD_AFTER_MS: u64 = 5_000;

/// How long a chat is on screen before its engine starts by itself.
const SETTLED: Duration = Duration::from_millis(300);

/// Held while an engine starts.
static STARTING: Mutex<()> = Mutex::const_new(());

/// Keeps the window's own choice, one in `picked`, for the next session: the `keeps`th it made, in
/// whichever chat. One that comes after a later one of its kind is out of date already.
/// What was written is noted, not what is there after: that may already be the terminal's, which
/// the window must hear of, as it must of the other choices when nothing looked at them yet. When it
/// couldn't be written, what the next session starts with instead.
fn keep_steer(kept: &Shared<Kept>, state: &Path, picked: (&Steer, SteerPart), keeps: u64) -> Option<Steer> {
    let ((steer, choice), mut kept) = (picked, lock(kept));
    if kept.last.iter().any(|(part, last)| *part == choice && keeps <= *last) {
        return None;
    }
    kept.last.retain(|(part, _)| *part != choice);
    kept.last.push((choice, keeps));
    kept.keeps = kept.keeps.max(keeps);
    let wrote = prefs::keep(state, steer, choice);
    // What stayed as it was is no change of the terminal's.
    let stays = (!wrote).then(|| prefs::load(state));
    if let Some(mut now) = kept.steer.take() {
        now.take(choice, stays.as_ref().unwrap_or(&prefs::as_kept(steer)));
        kept.steer = Some(now);
        kept.from_window = true;
    }
    stays
}

/// What to say when a choice couldn't be kept and the next session starts with `stays`. For the
/// `mode` picked above all, as a person who left Full auto must know that it comes back.
fn not_kept(mode: Option<Mode>, stays: &Steer, chat_too: bool) -> String {
    match mode {
        Some(mode) if chat_too => format!(
            "Couldn't save {}. After a restart, this chat and new ones are in the mode from before again.",
            mode.label()
        ),
        Some(mode) if mode != stays.mode => format!(
            "Couldn't save {}. After a restart, new chats start in {} again.",
            mode.label(),
            stays.mode.label()
        ),
        _ => "Couldn't save this choice. It counts until you close Turnout.".into(),
    }
}

/// The kept choices, when something other than this window changed them and the chat that asks
/// hasn't said so yet (or on the first look of all): `told` is the last change it knows of.
fn steer_changed(kept: &Shared<Kept>, state: &Path, told: &mut u64) -> Option<Update> {
    let mut kept = lock(kept);
    let steer = prefs::load(state);
    if kept.steer.as_ref() != Some(&steer) {
        kept.steer = Some(steer.clone());
        kept.from_window = false;
        kept.changes += 1;
    }
    let news = std::mem::replace(told, kept.changes) != kept.changes;
    (news && !kept.from_window).then_some(Update::Steer {
        steer,
        keeps: kept.keeps,
    })
}

impl Host {
    /// Takes in the turns another program saved into the session, and the name it was given
    /// there.
    fn catch_up(&self, eng: &mut engine::Engine, place: Place) {
        let Some(turns) = engine::follow_session(eng) else {
            return;
        };
        followed(&self.updates, turns, place);
        if let Some(title) = eng.sessions.title() {
            self.tell(Update::Titled(title));
        }
    }

    /// While no turn runs here: says that this window has the session open, takes in the turns
    /// the terminal saved into it, and tells the window where else it is open and what runs
    /// there.
    async fn watch(self) {
        let mut last: Option<Elsewhere> = None;
        let mut relayed = Relayed::default();
        let mut told = 0;
        // Whether the engine is yet to be put in a mode picked there.
        let mut moved = false;
        let mut ready = Vec::new();
        loop {
            let shown = self.shown.load(Ordering::Relaxed);
            if let Some(state) = engine::state_dir().filter(|_| shown) {
                if let Some(update) = steer_changed(&self.kept, &state, &mut told) {
                    self.tell(update);
                }
            }
            // A turn that runs here behind another chat must hear of a stricter mode as soon.
            let runs = lock(&self.picked).turn.is_some();
            let near = shown || runs || last.as_ref().is_some_and(|there| there.turn.is_some());
            let wait = if near { LOOK_EVERY } else { LOOK_BEHIND };
            tokio::select! {
                () = tokio::time::sleep(wait) => {}
                () = self.look.notified() => {}
            }
            if self.updates.is_closed() {
                return;
            }
            self.show_plan();
            self.look_at_limit();
            // Before the engine, which a running turn holds.
            moved |= self.look_at_saved_mode();
            let shown = self.shown.load(Ordering::Relaxed);
            let Ok(mut guard) = self.engine.try_lock() else {
                continue;
            };
            let Some(eng) = guard.as_mut() else { continue };
            self.know_where_saved(eng);
            if std::mem::take(&mut moved) {
                self.leave_in_picked(eng);
            }
            self.follow_plan(eng);
            eng.runtime.absorb_late();
            // The chat on screen says which AIs it can use, also when the terminal finds one at
            // its limit.
            let now = if shown { providers(eng) } else { Vec::new() };
            if shown && now != ready {
                self.tell(Update::Providers(now.clone()));
            }
            ready = now;
            let (Some(state), Some(key)) = (
                eng.state_dir().map(Path::to_path_buf),
                eng.session_path().map(Path::to_path_buf),
            ) else {
                continue;
            };
            // A turn that just ended here is still news there, where it says who typed it.
            let ended = self.ended_ms.load(Ordering::Relaxed);
            let open = shown || now_ms().saturating_sub(ended) < HELD_AFTER_MS;
            self.hold(open.then_some(key.as_path()));
            let holders = engine::live::open_elsewhere(&state, &key, &engine::live::open_alive);
            let running =
                engine::live::running_elsewhere(&state, &key, &engine::live::marker_alive);
            let open_in = holders.first().map(|o| place_of(&o.surface));
            let there = running.as_ref().map(|m| place_of(&m.surface));
            self.catch_up(eng, there.or(open_in).unwrap_or(Place::Terminal));
            drop(guard);
            let asking = running.as_ref().map(|m| Asking {
                pid: m.pid,
                since_ms: m.started_ms,
                place: place_of(&m.surface),
            });
            relayed.look(&state, asking, &self.waits, &self.updates);
            let now = Elsewhere {
                open_in,
                turn: running.map(|m| RunningThere {
                    place: place_of(&m.surface),
                    prompt: shown_prompt(m.prompt),
                    doing: m.doing,
                    started_ms: m.started_ms,
                    by: if m.by.is_empty() {
                        String::new()
                    } else {
                        provider_name(&m.by)
                    },
                }),
            };
            if last.as_ref() != Some(&now) {
                self.tell(Update::Elsewhere(now.clone()));
                last = Some(now);
            }
        }
    }
}

/// What a turn running elsewhere asks the person, shown here too: the terminal posts each
/// approval and each set of the model's questions on the ask board, and whichever answer
/// reaches that turn first, here or there, counts. Keyed by the board's file stem.
#[derive(Default)]
struct Relayed {
    shown: HashMap<String, Shown>,
}

/// The turn running elsewhere whose asks are relayed: its process, when it started (asks
/// older than that were left by an earlier process given the same pid), and where it runs.
#[derive(Clone, Copy)]
struct Asking {
    pid: u32,
    since_ms: u64,
    place: Place,
}

/// One relayed ask: Turnout's id for its card, and which kind of card it is.
#[derive(Clone, Copy)]
struct Shown {
    id: u64,
    question: bool,
}

impl Relayed {
    /// Show what the turn `asking` has posted and nobody has answered, and take
    /// down what was answered or settled since. No turn elsewhere takes everything down.
    fn look(
        &mut self,
        state: &Path,
        asking: Option<Asking>,
        waits: &Shared<Waits>,
        updates: &UnboundedSender<Update>,
    ) {
        let asks = asking.map_or_else(Vec::new, |a| {
            engine::live::posted(state, a.pid, a.since_ms)
        });
        let open: std::collections::HashSet<String> = asks.iter().map(|a| a.id.stem()).collect();
        self.shown.retain(|stem, shown| {
            if open.contains(stem) {
                return true;
            }
            let mut w = lock(waits);
            w.by_request.remove(&board_key(stem));
            if shown.question {
                w.questions.remove(&shown.id);
                drop(w);
                let _ = updates.send(Update::QuestionsGone(shown.id));
            } else {
                w.permissions.remove(&shown.id);
                drop(w);
                let _ = updates.send(Update::ApprovalGone(shown.id));
            }
            false
        });
        let place = asking.map_or(Place::Terminal, |a| a.place);
        for ask in asks {
            let stem = ask.id.stem();
            if self.shown.contains_key(&stem) {
                continue;
            }
            let shown = relay(state, ask, place, waits, updates);
            self.shown.insert(stem, shown);
        }
    }
}

/// The wait key of a relayed ask, apart from the engine's own request ids.
fn board_key(stem: &str) -> String {
    format!("board:{stem}")
}

/// Put `ask` on a card here; the answer given here goes back on the board.
fn relay(
    state: &Path,
    ask: engine::live::OpenAsk,
    place: Place,
    waits: &Shared<Waits>,
    updates: &UnboundedSender<Update>,
) -> Shown {
    let (state, ask_id) = (state.to_path_buf(), ask.id.clone());
    let key = board_key(&ask.id.stem());
    match ask.kind {
        engine::live::AskKind::Approval {
            tool,
            summary,
            always,
            ..
        } => {
            let (tx, rx) = oneshot::channel();
            let id = {
                let mut w = lock(waits);
                let id = w.id_for(&key);
                w.permissions.insert(id, tx);
                id
            };
            let _ = updates.send(Update::Approval(Approval {
                id,
                tool,
                asked: Request::default(),
                summary,
                always,
                no_always: None,
                shown_ms: now_ms(),
            }));
            tokio::spawn(async move {
                let answer = match rx.await {
                    Ok(Some(engine::Decision::Allow)) => engine::live::RemoteAnswer::AllowOnce,
                    Ok(Some(engine::Decision::AllowAlways)) => {
                        engine::live::RemoteAnswer::AllowAlways
                    }
                    Ok(Some(engine::Decision::Deny { reason })) => {
                        engine::live::RemoteAnswer::Deny { note: reason }
                    }
                    Ok(None) | Err(_) => return,
                };
                let _ = engine::live::give(&state, &ask_id, &answer);
            });
            Shown {
                id,
                question: false,
            }
        }
        engine::live::AskKind::Questions(asked) => {
            let questions = asked
                .into_iter()
                .map(|q| Question {
                    header: String::new(),
                    text: q.text,
                    choices: q
                        .choices
                        .into_iter()
                        .map(|label| Choice {
                            label,
                            description: String::new(),
                        })
                        .collect(),
                    multi: q.multi,
                    field: None,
                    other: true,
                })
                .collect();
            let note = match place {
                Place::Terminal => {
                    "Asked in the terminal. The first answer, here or there, counts."
                }
                Place::Turnout => {
                    "Asked in another Turnout window. The first answer, here or there, counts."
                }
            };
            let rx = show_questions(
                updates,
                waits,
                &key,
                Questions {
                    questions,
                    note: Some(note.to_owned()),
                    ..Questions::default()
                },
            );
            tokio::spawn(async move {
                if let Ok(answers) = rx.await {
                    let _ = engine::live::give(
                        &state,
                        &ask_id,
                        &engine::live::RemoteAnswer::Questions(answers),
                    );
                }
            });
            let id = lock(waits)
                .by_request
                .get(&key)
                .copied()
                .unwrap_or_default();
            Shown { id, question: true }
        }
    }
}

/// Tells the window about turns another program saved into the session.
fn followed(updates: &UnboundedSender<Update>, turns: Vec<engine::SavedTurn>, place: Place) {
    let turns = shown_turns(turns);
    if !turns.is_empty() {
        let _ = updates.send(Update::Followed { turns, place });
    }
}

fn lock<T>(shared: &Shared<T>) -> std::sync::MutexGuard<'_, T> {
    shared
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Sets `eng` to `steer`, all but its mode.
fn apply_steer(eng: &mut engine::Engine, steer: &Steer) {
    // The terminal's `/provider off`, which the window has no choice for.
    let routes = engine::state_dir().and_then(|state| engine::prefs::Saved::load(&state).routing);
    eng.set_enabled(routes.unwrap_or(true));
    eng.set_pin(prefs::pin(&steer.pick));
    eng.set_effort(prefs::effort(steer.effort));
    eng.set_orchestrate(steer.orchestrate);
    eng.set_verify_mode(prefs::verify(&steer.check));
    eng.set_show_thinking(steer.reasoning);
}

fn is_image(path: &Path) -> bool {
    path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
        matches!(
            e.to_ascii_lowercase().as_str(),
            "png" | "jpg" | "jpeg" | "gif" | "webp"
        )
    })
}

/// What a turn asks the AI.
struct Ask {
    /// The person's message, as the chat shows it.
    shown: String,
    /// What the model reads.
    prompt: String,
    attachments: Vec<String>,
}

impl Ask {
    /// What the person wrote in the chat of `folder`, with the files it came with.
    fn written(text: String, attachments: Vec<String>, folder: &Path) -> Self {
        let prompt = with_files(&plainly(&text, folder), &attachments);
        Self { shown: text, prompt, attachments }
    }

    /// A commit or a pull request in the folder `eng` has open.
    fn canned(ask: Canned, words: Option<&str>, eng: Option<&engine::Engine>) -> Self {
        Self { shown: ask.shown(words), prompt: canned(eng, ask, words), attachments: Vec::new() }
    }
}

/// The prompt with the attached files that aren't images named, so the model reads them.
fn with_files(text: &str, attachments: &[String]) -> String {
    let files: Vec<&String> = attachments
        .iter()
        .filter(|a| !is_image(Path::new(a)))
        .collect();
    if files.is_empty() {
        return text.to_owned();
    }
    let list: Vec<String> = files.iter().map(|f| format!("- {f}")).collect();
    format!("{text}\n\nAttached files:\n{}", list.join("\n"))
}

/// The most files listed of one turn: a command can make thousands.
const MOST_CHANGED: usize = 200;

/// The files that differ in `folder` from before the turn of `report`, as the engine found them:
/// a shell command says nothing of the ones it changes.
fn changed_by(report: &engine::TurnReport, folder: &Path) -> Option<Changed> {
    let files = report.changes.as_ref()?.may_be_its();
    let named = files.iter().map(|f| (f.path.as_str(), f.old_path.as_deref(), f.added, f.removed));
    listed(with_old_names(named), &folder.to_string_lossy())
}

/// Each file with the lines it gained and lost, and last where the moved ones are gone from.
fn with_old_names<'f>(files: impl Iterator<Item = (&'f str, Option<&'f str>, u32, u32)> + Clone) -> Vec<(&'f str, u32, u32)> {
    let gone = files.clone().filter_map(|(_, old, ..)| Some((old?, 0, 0)));
    files.map(|(path, _, added, removed)| (path, added, removed)).chain(gone).collect()
}

/// `files`, named from the top of the repository that `folder` is in, with the lines each gained
/// and lost, as a turn lists them.
fn listed(files: Vec<(&str, u32, u32)>, folder: &str) -> Option<Changed> {
    let some = files.get(..files.len().min(MOST_CHANGED)).filter(|some| !some.is_empty())?;
    let paths = from_the_top(folder, some.iter().map(|(path, ..)| *path))?;
    let edits = paths.into_iter().zip(some);
    let edits = edits.map(|(path, (_, added, removed))| Edit { path, added: *added, removed: *removed });
    Some(Changed { files: edits.collect(), more: files.len() - some.len(), folder: folder.to_owned(), shared: false })
}

/// The tokens a turn spent, when its provider reported them.
fn spent(report: &engine::TurnReport) -> Option<(u64, u64)> {
    report
        .usage
        .as_ref()
        .filter(|u| u.measurement == engine::Measurement::Reported)
        .map(|u| (u.input_tokens, u.output_tokens))
}

fn decision(answer: ApprovalAnswer) -> engine::Decision {
    match answer {
        ApprovalAnswer::Once => engine::Decision::Allow,
        ApprovalAnswer::Always => engine::Decision::AllowAlways,
        ApprovalAnswer::No(reason) => engine::Decision::Deny { reason },
    }
}

fn answer(reply: Reply) -> engine::QuestionAnswer {
    match reply {
        Reply::Picked { labels, other } => engine::QuestionAnswer::Picked { labels, other },
        Reply::Skipped => engine::QuestionAnswer::Declined,
    }
}

/// What the AI is told for a question the person skipped while answering others: the engine
/// takes only a whole set of answers, so the skip goes as this typed answer and the other
/// answers stand.
const SKIPPED: &str = "No answer: the user skipped this question.";

/// The AI's `asked` questions answered with the card's `answers`: each clicked label becomes
/// its option's value, and a question skipped among answered ones says so in words (where the
/// question takes typed answers). Skipping them all declines them.
fn question_answers(
    asked: &[engine::Question],
    answers: Vec<engine::QuestionAnswer>,
) -> Vec<engine::QuestionAnswer> {
    if answers
        .iter()
        .all(|a| matches!(a, engine::QuestionAnswer::Declined))
    {
        return answers;
    }
    answers
        .into_iter()
        .zip(asked)
        .map(|(answer, q)| match answer {
            engine::QuestionAnswer::Picked { labels, other } => engine::QuestionAnswer::Picked {
                labels: labels
                    .into_iter()
                    .map(|l| {
                        q.options
                            .iter()
                            .find(|o| o.label == l)
                            .map_or(l, |o| o.value.clone())
                    })
                    .collect(),
                other,
            },
            engine::QuestionAnswer::Declined if q.allow_other => {
                engine::QuestionAnswer::other(SKIPPED)
            }
            other => other,
        })
        .collect()
}

/// Each provider's plan reading as the engine itself reads it: the freshest one it has (a
/// Codex or Antigravity reading taken during a turn before the saved one), and none whose window
/// has reset since, so a reading from before a reset never shows as today's use.
fn plans(eng: &engine::Engine) -> Vec<PlanRow> {
    let mut providers: Vec<engine::ProviderId> = eng.runtime.plan.keys().copied().collect();
    providers.extend([engine::ProviderId::Codex, engine::ProviderId::Gemini]);
    providers.sort_by_key(|p| p.as_str());
    providers.dedup();
    let now = now_ms();
    let mut rows: Vec<PlanRow> = providers
        .into_iter()
        .filter_map(|p| Some((p, eng.runtime.plan_usage(p)?)))
        .map(|(p, u)| PlanRow {
            provider: provider_name(p.as_str()),
            window: u.window.clone(),
            used: percent(u.utilization),
            resets_ms: u.resets_at.map(|s| s.saturating_mul(1000)),
            other: u.other.as_ref().map(|o| PlanWindow {
                window: o.window.clone(),
                used: percent(o.utilization),
                resets_ms: o.resets_at.map(|s| s.saturating_mul(1000)),
            }),
        })
        .filter_map(|row| row.as_of(now))
        .collect();
    rows.sort_by(|a, b| a.provider.cmp(&b.provider));
    rows
}

/// A share from 0.0 to 1.0 as a whole percentage.
fn percent(share: f64) -> u8 {
    let pct = (share * 100.0).round().clamp(0.0, 100.0);
    // In range after the clamp.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let pct = pct as u8;
    pct
}

/// How full the context of a reopened session is, before any turn here reports it: the
/// engine's `estimate` of the saved conversation in tokens, against the window of the model
/// `last` ran on. `None` with no saved turn or a model the catalog doesn't know.
pub(crate) fn context_window(
    last: Option<&engine::SavedTurn>,
    estimate: usize,
) -> Option<(u64, u64)> {
    let last = last?;
    let window = engine::model_context_window(last.provider, &last.model)?;
    Some((u64::try_from(estimate).unwrap_or(u64::MAX), window))
}

/// The turns a session saved, as the window shows them.
pub(crate) fn shown_turns(saved: Vec<engine::SavedTurn>) -> Vec<Turn> {
    one_per_ask(saved.into_iter().filter(|t| !t.note).map(saved_turn).collect())
}

/// A turn the session saved, as the window shows it: each step named by its tool summary, as
/// it was named while it ran, with what a failed step returned under it. A turn the person
/// stopped reads as stopped, after the answer as far as it had come. A turn that got no answer
/// shows why, as the engine saved it, after what had been written until then.
/// When and how long, and the tokens and context, are unknown for turns saved before the
/// engine kept them, and stay zero and `None`.
fn saved_turn(t: engine::SavedTurn) -> Turn {
    let mut steps: Vec<Step> = t
        .tools
        .iter()
        .enumerate()
        .map(|(i, summary)| saved_step(summary, t.shown.steps.get(i)))
        .collect();
    // The step a stopped turn was on never came back: it was stopped with it. So was the one an
    // answer was on that went on under another setting.
    // Several can run at once, and an edit always says how it went.
    let last = steps.len().saturating_sub(1);
    let cut_short = |i: usize, s: &engine::ShownStep| s.ok.is_none() && (i == last || s.edit.is_some());
    for (i, (step, shown)) in steps.iter_mut().zip(&t.shown.steps).enumerate().filter(|_| t.stopped || t.moved) {
        if cut_short(i, shown) {
            step.state = StepState::Stopped;
        }
    }
    let ended = (!t.stopped && !t.ok)
        .then(|| no_answer(&t.reply))
        .flatten();
    let reason = ended.map(|(_, why)| in_the_window(why));
    // A limit reads as it did when the turn hit it.
    let limit = ended.and_then(|(_, why)| limit_said(why));
    let end = if t.stopped {
        TurnEnd::Stopped
    } else if t.ok {
        TurnEnd::Done
    } else if limit.is_some() {
        TurnEnd::NoRoute(String::new())
    } else {
        TurnEnd::Failed(reason.unwrap_or_default())
    };
    let limit = limit.map(|back| Switch {
        model: t.model.clone(),
        back,
        ..limit_switch(provider_name(t.provider.as_str()), "hit its usage limit")
    });
    let answer = match ended {
        Some((written, _)) => written.to_owned(),
        None => t.reply,
    };
    let ran = canned_of(&t.prompt).map(|(ask, words)| Ran::Git(ask, words.map(str::to_owned)));
    let tokens = t.shown.tokens;
    let window = tokens
        .and_then(|k| k.window)
        .or_else(|| engine::model_context_window(t.provider, &t.model));
    Turn {
        prompt: shown_prompt(t.prompt),
        ran,
        attachments: vec![],
        route: Some(Route {
            provider: provider_name(t.provider.as_str()),
            model: t.model,
            reason: t.shown.route.clone(),
            switched: false,
        }),
        switches: limit.into_iter().collect(),
        notes: vec![],
        thinking: false,
        reasoning: saved_reasoning(&t.shown.thinking),
        thought_ms: None,
        heard_ms: t.shown.asked_ms,
        steps,
        changed: vec![],
        changed_more: 0,
        changed_shared: false,
        // One that moved on keeps what it wrote before the one that went on from it.
        attempt_from: if t.moved { answer.len() } else { 0 },
        answer,
        end: Some(end),
        asked_ms: t.shown.asked_ms,
        took_ms: (t.shown.took_ms > 0).then_some(t.shown.took_ms),
        typed_in: None,
        waiting: vec![],
        next_call: None,
        tokens: tokens.map(|k| (k.input, k.output)),
        context: tokens.and_then(|k| k.context).zip(window),
    }
}

/// A saved turn's reasoning, with its blocks apart again. The engine keeps a turn's thinking as
/// one run of text, its blocks end to end ("…split.Then I check…"), so a sentence's end that
/// runs straight into the next block's capital letter or bold title starts a new paragraph.
fn saved_reasoning(thinking: &str) -> String {
    let chars: Vec<char> = thinking.chars().collect();
    let mut out = String::with_capacity(thinking.len() + 16);
    for (i, &c) in chars.iter().enumerate() {
        out.push(c);
        let next = |k: usize| chars.get(i + k).copied();
        let starts_block = match next(1) {
            Some(n) if n.is_uppercase() => true,
            // A bold title opens the next block: "**" and then a capital.
            Some('*') => next(2) == Some('*') && next(3).is_some_and(char::is_uppercase),
            _ => false,
        };
        if matches!(c, '.' | '!' | '?' | ':') && starts_block {
            out.push_str("\n\n");
        }
    }
    out.trim().to_owned()
}

/// A turn that got no whole answer, from what the engine saved in place of one: what had been
/// written until then, and why it ended there, empty when it gave no reason. The engine saves
/// `(no answer: why)`, on its own or on a line after what was written; `None` when the reply is
/// something else.
fn no_answer(reply: &str) -> Option<(&str, &str)> {
    const NOTE: &str = "(no answer: ";
    let at = reply.rfind(&format!("\n{NOTE}")).map_or(0, |line| line + 1);
    let why = reply[at..].strip_prefix(NOTE)?.strip_suffix(')')?;
    Some((reply[..at].trim_end(), why.trim()))
}

/// One saved step: `summary` names it, as [`TurnEvent::StepStarted`] did while it ran; `shown`
/// is what came of it, when the engine kept that.
fn saved_step(summary: &str, shown: Option<&engine::ShownStep>) -> Step {
    let failed = shown.is_some_and(|s| s.ok == Some(false));
    Step {
        label: summary.to_owned(),
        state: if failed {
            StepState::Failed
        } else {
            StepState::Done
        },
        output: shown.map(|s| s.preview.clone()).unwrap_or_default(),
        edit: shown.and_then(|s| s.edit.as_ref()).map(saved_edit),
    }
}

/// A saved edit's lines in and out, counted as `git diff` counts them when the engine kept
/// every line; a big edit whose lines were cut counts them all, as the engine did.
fn saved_edit(e: &engine::ShownEdit) -> Edit {
    let whole = count(e.removed.len()) == e.counts.0 && count(e.added.len()) == e.counts.1;
    let (added, removed) = if whole {
        changed_lines(&e.removed, &e.added)
    } else {
        (e.counts.1, e.counts.0)
    };
    Edit {
        path: e.path.clone(),
        added,
        removed,
    }
}

/// A failure as a row label and as what the provider did.
fn failure_words(kind: &engine::ErrorKind) -> (&'static str, &'static str) {
    use engine::ErrorKind as K;
    match kind {
        K::Quota { .. } => ("Usage limit", "hit its usage limit"),
        K::ModelQuota { .. } => ("Model limit", "hit the model's usage limit"),
        K::NotEntitled => ("Not on your plan", "isn't on your plan for this model"),
        K::Auth => ("Signed out", "needs you to sign in again"),
        K::OutOfCredit => ("Out of credit", "ran out of credit"),
        K::Empty => ("Empty answer", "gave an empty answer"),
        K::Stalled => ("No reply", "stopped replying"),
        K::UnusableHere => ("Won't run here", "won't run in this folder"),
        K::Unsupported => ("Outdated CLI", "has a CLI that's too old"),
        K::Network => ("Server error", "hit a server error"),
        K::Denied => ("Refused", "refused the request"),
        K::ToolDenied => ("Tool not allowed", "was stopped by a tool rule"),
        K::FolderGone => ("Folder gone", "couldn't find the folder"),
        K::Blocked(_) => ("Blocked", "was blocked by its own setup"),
        K::PlanExcluded => ("Plan excluded", "is excluded by plan"),
        K::Other => ("Error", "hit an error"),
    }
}

/// When a provider that hit a limit can take turns again, as its CLI said it.
fn back_at(kind: &engine::ErrorKind) -> Option<String> {
    use engine::ErrorKind as K;
    match kind {
        K::Quota { resets_at } => resets_at.clone(),
        K::ModelQuota { resets_at } => resets_at.as_deref().map(str::to_owned),
        _ => None,
    }
}

/// The first line of what the CLI said, at most 120 characters.
fn short_said(message: &str) -> String {
    let line = message
        .lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("")
        .trim();
    if line.chars().count() > 120 {
        format!("{}…", line.chars().take(119).collect::<String>())
    } else {
        line.to_owned()
    }
}

fn count(n: impl TryInto<u32>) -> u32 {
    n.try_into().unwrap_or(u32::MAX)
}

/// The engine's view of the window during one turn.
struct TurnoutUi {
    updates: UnboundedSender<Update>,
    waits: Shared<Waits>,
    /// Whether answer text has started (the whole text arrives again at the end).
    answering: bool,
    /// The plan beside the chat, which the turn may change.
    plans: Plans,
    /// The project folder.
    folder: PathBuf,
    /// The turn's marker, where each step is noted for a terminal with the session open.
    running: Option<engine::live::RunningTurn>,
    /// What went wrong last in the turn was a usage limit.
    limited: bool,
}

impl TurnoutUi {
    fn turn(&self, event: TurnEvent) {
        let _ = self.updates.send(Update::Turn(event));
    }
}

/// Put `card` on the screen for the engine's request `request` and wait for the answers. The
/// card's id and the time it appeared are set here.
fn show_questions(
    updates: &UnboundedSender<Update>,
    waits: &Shared<Waits>,
    request: &str,
    mut card: Questions,
) -> oneshot::Receiver<Vec<engine::QuestionAnswer>> {
    let (tx, rx) = oneshot::channel();
    card.id = {
        let mut waits = lock(waits);
        let id = waits.id_for(request);
        waits.questions.insert(id, tx);
        id
    };
    card.shown_ms = now_ms();
    let _ = updates.send(Update::Questions(card));
    rx
}

/// Take the card for the engine's request `request` down: the CLI withdrew it. True when the
/// card was still waiting for an answer.
fn withdraw_questions(
    updates: &UnboundedSender<Update>,
    waits: &Shared<Waits>,
    request: &str,
) -> bool {
    let (id, waiting) = {
        let mut waits = lock(waits);
        let id = waits.by_request.remove(request);
        let waiting = id.is_some_and(|id| waits.questions.remove(&id).is_some());
        (id, waiting)
    };
    if let Some(id) = id {
        let _ = updates.send(Update::QuestionsGone(id));
    }
    waiting
}

/// How many times a form whose answer does not fit is shown again before it is cancelled.
const FORM_TRIES: usize = 3;

impl engine::Ui for TurnoutUi {
    fn route(&mut self, line: &str) {
        self.turn(TurnEvent::Note(line.to_owned()));
    }

    fn route_facts(&mut self, facts: &engine::RouteFacts) {
        if let Some(running) = &mut self.running {
            running.routed(&facts.provider);
        }
        self.turn(TurnEvent::Routed(Route {
            provider: provider_name(&facts.provider),
            model: facts.model.clone(),
            reason: facts.reason.clone(),
            switched: facts.switched_provider,
        }));
    }

    fn plan(&mut self, news: engine::plan::PlanNews<'_>) {
        let now = match news {
            engine::plan::PlanNews::Begins(plan) => self.plans.begins(plan),
            engine::plan::PlanNews::Is(_) => self.plans.look(),
        };
        if let Some(plan) = now {
            let _ = self.updates.send(Update::Plan(plan));
        }
    }

    fn event(&mut self, e: &engine::Event) {
        match e {
            engine::Event::Call(id) => self.turn(TurnEvent::Call(id.clone())),
            engine::Event::Tool(summary) => {
                if let Some(running) = &mut self.running {
                    running.doing(summary);
                }
                self.turn(TurnEvent::StepStarted(summary.clone()));
            }
            engine::Event::Thinking(text) => self.turn(TurnEvent::Thinking(text.clone())),
            engine::Event::ToolResult { ok, text, exit } => {
                let ok = *ok && exit.is_none_or(|code| code == 0);
                self.turn(TurnEvent::StepFinished {
                    ok,
                    output: text.clone(),
                });
            }
            engine::Event::Edit {
                path,
                removed,
                added,
            } => {
                let (added, removed) = changed_lines(removed, added);
                self.turn(TurnEvent::Edited(Edit {
                    path: path.clone(),
                    added,
                    removed,
                }));
            }
            engine::Event::TextDelta(piece) => {
                self.answering = true;
                self.turn(TurnEvent::Text(piece.clone()));
            }
            engine::Event::Text(text) if !self.answering => {
                self.turn(TurnEvent::Text(text.clone()))
            }
            engine::Event::Failed { message } => self.turn(TurnEvent::Note(message.clone())),
            engine::Event::ModelSwap(swap) => self.turn(TurnEvent::Note(format!(
                "{} served the turn instead of {}",
                swap.served, swap.requested
            ))),
            engine::Event::Hint(hint) => self.turn(TurnEvent::Note(hint.clone())),
            _ => {}
        }
    }

    fn note(&mut self, line: &str) {
        self.turn(TurnEvent::Note(line.to_owned()));
    }

    fn moved(&mut self, line: &str) {
        self.answering = false;
        self.turn(TurnEvent::Moved);
        self.note(line);
    }

    fn failover(&mut self, f: &engine::Failover) {
        // The next model's answer is new text: take its whole text too when it streams none.
        self.answering = false;
        self.limited = matches!(f.kind, engine::ErrorKind::Quota { .. } | engine::ErrorKind::ModelQuota { .. });
        let (what, how) = failure_words(f.kind);
        self.turn(TurnEvent::Switched(Switch {
            from: provider_name(f.provider.as_str()),
            model: f.model.to_owned(),
            what: what.to_owned(),
            how: how.to_owned(),
            said: in_the_window(&short_said(f.message)),
            dropped: f.discarded,
            retry: f.will_retry,
            back: back_at(f.kind).map(|said| end_after(&said, now_ms())),
            ..Switch::default()
        }));
    }

    fn ask_permission(
        &mut self,
        req: &engine::PermissionRequest,
        offer: &engine::Offer,
    ) -> engine::Answer {
        let (tx, rx) = oneshot::channel();
        let id = {
            let mut waits = lock(&self.waits);
            let id = waits.id_for(&req.id);
            waits.permissions.insert(id, tx);
            id
        };
        let (always, no_always) = match offer {
            Ok(always) => (Some(always.label()).filter(|l| !l.is_empty()), None),
            Err(refusal) => (None, Some(rules::asks_each_time(refusal.why()))),
        };
        let (review, same) = engine::review::review_of(req, &self.folder, MOST_LINES);
        let merges = req.tool == MERGES_WORK;
        let _ = self.updates.send(Update::Approval(Approval {
            id,
            tool: req.tool.clone(),
            summary: review.lines.first().filter(|_| merges).unwrap_or(&req.summary).clone(),
            asked: Request::whole(review.notes.iter().map(|n| n.replacen('=', ": ", 1)).collect(), review.lines, merges),
            always,
            no_always,
            shown_ms: now_ms(),
        }));
        Box::pin(async move { same.or_refused(rx.await.ok().flatten()) })
    }

    /// The person picked Full auto while its card was up, which answers it.
    fn permission_allowed_by_mode(&mut self, req: &engine::PermissionRequest) {
        self.permission_withdrawn(req);
    }

    fn permission_withdrawn(&mut self, req: &engine::PermissionRequest) {
        let id = {
            let mut waits = lock(&self.waits);
            let id = waits.by_request.remove(&req.id);
            if let Some(id) = id {
                waits.permissions.remove(&id);
            }
            id
        };
        if let Some(id) = id {
            let _ = self.updates.send(Update::ApprovalGone(id));
        }
    }

    fn ask_questions(&mut self, req: &engine::QuestionRequest) -> engine::QuestionReply {
        let questions = req
            .questions
            .iter()
            .map(|q| Question {
                header: q.header.clone(),
                text: q.text.clone(),
                choices: q
                    .options
                    .iter()
                    .map(|o| Choice {
                        label: o.label.clone(),
                        description: o.description.clone(),
                    })
                    .collect(),
                multi: q.multi_select,
                field: None,
                other: q.allow_other,
            })
            .collect();
        let rx = show_questions(
            &self.updates,
            &self.waits,
            &req.id,
            Questions {
                questions,
                ..Questions::default()
            },
        );
        let asked = req.questions.clone();
        Box::pin(async move {
            rx.await.map_or_else(
                |_| vec![engine::QuestionAnswer::Declined],
                |answers| question_answers(&asked, answers),
            )
        })
    }

    fn questions_withdrawn(&mut self, req: &engine::QuestionRequest) {
        withdraw_questions(&self.updates, &self.waits, &req.id);
    }

    /// An MCP server's form, on the same card as the AI's questions. The card checks each
    /// answer as it is given; an answer that still does not fit is asked again with every other
    /// answer kept, and when the form is cancelled the transcript says why.
    fn elicit(&mut self, req: &engine::ElicitationRequest) -> engine::ElicitationReply {
        let card = match forms::card(req) {
            Ok(card) => card,
            Err(why) => {
                self.turn(TurnEvent::Note(forms::cannot_show(&req.server, &why)));
                return Box::pin(std::future::ready(engine::ElicitationAnswer::Cancel));
            }
        };
        let (updates, waits, req) = (self.updates.clone(), self.waits.clone(), req.clone());
        let shown = Questions {
            questions: card.questions,
            from: Some(req.server.clone()),
            note: Some(card.note),
            ..Questions::default()
        };
        let mut rx = show_questions(&updates, &waits, &req.id, shown.clone());
        Box::pin(async move {
            for tried in 1..=FORM_TRIES {
                let Ok(answers) = rx.await else {
                    return engine::ElicitationAnswer::Cancel;
                };
                match forms::answer(&req, &answers) {
                    Ok(answer) => return answer,
                    Err((_, problem)) if tried == FORM_TRIES => {
                        let note = forms::gave_up(&req.server, &problem, FORM_TRIES);
                        let _ = updates.send(Update::Turn(TurnEvent::Note(note)));
                        break;
                    }
                    Err((question, problem)) => {
                        let again = Questions {
                            retry: Some(Retry {
                                replies: forms::replies(&answers),
                                question,
                                problem,
                            }),
                            ..shown.clone()
                        };
                        rx = show_questions(&updates, &waits, &req.id, again);
                    }
                }
            }
            engine::ElicitationAnswer::Cancel
        })
    }

    /// The server took its form back before it was answered: the card goes, and the turn says
    /// so, so the form doesn't just vanish.
    fn elicitation_withdrawn(&mut self, req: &engine::ElicitationRequest) {
        if withdraw_questions(&self.updates, &self.waits, &req.id) {
            self.turn(TurnEvent::Note(forms::withdrawn(&req.server)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_waits_goes_ahead_of_every_message_until_it_is_let_go() {
        let mut carry = Carry::default();
        assert_eq!(carry.ahead_of("hi".into()), "hi");
        carry.ran.push("The person ran `ls`.".into());
        carry.summary = Some("A summary.".into());
        carry.ran.push("The person ran `pwd`.".into());
        let sent = "A summary.\n\nThe person ran `ls`.\n\nThe person ran `pwd`.\n\n---\n\nhi";
        assert_eq!([carry.ahead_of("hi".into()), carry.ahead_of("hi".into())], [sent, sent]);
    }

    #[test]
    fn a_message_is_shown_without_what_was_put_ahead_of_it() {
        let after = |notes: &str| shown_prompt(format!("{notes}{CARRIED}fix the parser"));
        assert_eq!(after(&engine::canned::compact_note("We did a.\n\n---\n\nThen b.")), "fix the parser");
        let ran = crate::infrastructure::shell::Ran { output: "a secret".into(), ..Default::default() };
        assert_eq!(after(&shell_note("env", &ran)), "fix the parser");
        assert_eq!(after("My own words"), format!("My own words{CARRIED}fix the parser"));
        assert_eq!(shown_prompt("fix it".into()), "fix it");
    }

    #[test]
    fn a_summary_waits_until_a_message_is_answered_also_in_a_chat_opened_again() {
        let waiting = || Carry { summary: Some(engine::canned::compact_note("We did a.")), ran: vec!["The person ran `ls`.".into()] };
        for (status, waits) in [
            (engine::TurnStatus::Answered, false),
            (engine::TurnStatus::Failed, true),
            (engine::TurnStatus::Cancelled, true),
            (engine::TurnStatus::NoRoute, true),
        ] {
            let mut carry = waiting();
            carry.turn_ended(status);
            assert_eq!(carry == waiting(), waits, "{status:?}");
            assert_eq!(carry == Carry::default(), !waits);
        }
        let asked = |prompt: String, ok: bool| engine::SavedTurn { prompt, ..saved(&[], vec![], ok, false) };
        let first = waiting().ahead_of("fix it".into());
        let failed = [asked(first.clone(), false)];
        assert_eq!(Carry::left_in(&failed).ahead_of("fix it".into()), first, "the same goes again");
        assert_eq!(Carry::left_in(&[asked(first.clone(), true)]), Carry::default());
        assert_eq!(Carry::left_in(&[asked(first, false), asked("go on".into(), true)]), Carry::default());
        assert_eq!(Carry::left_in(&[asked("fix it".into(), false)]), Carry::default());
        // In a chat that goes on: answered before, and failed twice since.
        let ran = Carry { summary: None, ran: vec!["The person ran `ls`.".into()] };
        let failed = [asked("hi".into(), true), asked(ran.ahead_of("and?".into()), false), asked("so?".into(), false)];
        assert_eq!(Carry::left_in(&failed).ahead_of("and?".into()), ran.ahead_of("and?".into()));
    }

    #[test]
    fn a_saved_commit_is_known_with_what_the_person_said_about_it() {
        let ran = |prompt: String| saved_turn(engine::SavedTurn { prompt, ..saved(&[], vec![], false, false) }).ran;
        let commit = |words| canned(None, Canned::Commit, words);
        assert_eq!(ran(commit(Some("only a.txt"))), Some(Ran::Git(Canned::Commit, Some("only a.txt".into()))));
        assert_eq!(ran(commit(None)), Some(Ran::Git(Canned::Commit, None)));
        assert_eq!(ran(canned(None, Canned::PullRequest, None)), Some(Ran::Git(Canned::PullRequest, None)));
        assert_eq!(ran("Commit the changes".into()), None, "the person's own words");
    }

    #[test]
    fn a_compact_that_was_stopped_did_not_fail() {
        let ends = |end, worded, limited| no_summary(end, worded, limited);
        assert_eq!(ends(TurnEnd::Stopped, false, false), TurnEnd::Stopped);
        assert!(matches!(ends(TurnEnd::Failed("x".into()), false, false), TurnEnd::Failed(why) if why.contains("as it was")));
        assert!(matches!(ends(TurnEnd::Done, false, false), TurnEnd::Failed(_)), "an empty summary is none");
        assert!(matches!(ends(TurnEnd::NoRoute("Claude is.".into()), true, false), TurnEnd::NoRoute(why) if why.ends_with("as it was. Claude is.")));
        assert_eq!(ends(TurnEnd::NoRoute(String::new()), false, true), TurnEnd::NoRoute(String::new()));
    }

    #[test]
    fn a_turn_lists_what_commands_changed() {
        let dir = std::env::temp_dir().join(format!("turnout-listed-{}", std::process::id()));
        let _ = std::fs::create_dir_all(dir.join("src"));
        let git = std::process::Command::new("git").arg("-C").arg(&dir).args(["init", "-q"]).status();
        if !git.is_ok_and(|s| s.success()) {
            return;
        }
        let (top, folder) = (dir.to_string_lossy().into_owned(), dir.join("src").to_string_lossy().into_owned());
        let of = |c: Option<Changed>| c.map(|c| (c.files.into_iter().map(|e| (e.path, e.added)).collect::<Vec<_>>(), c.more));
        let two = of(listed(vec![("src/a.rs", 2, 0), ("b.txt", 1, 1)], &folder));
        assert_eq!(two, Some((vec![(format!("{folder}/a.rs"), 2), (format!("{top}/b.txt"), 1)], 0)));
        assert_eq!(listed(vec![], &folder), None);
        let moved = [("new.rs", Some("old.rs"), 3, 1), ("b.rs", None, 1, 0)];
        assert_eq!(with_old_names(moved.into_iter()), [("new.rs", 3, 1), ("b.rs", 1, 0), ("old.rs", 0, 0)]);
        let many: Vec<String> = (0..MOST_CHANGED + 3).map(|i| format!("{i}.o")).collect();
        let many = of(listed(many.iter().map(|p| (p.as_str(), 0, 0)).collect(), &folder));
        assert_eq!(many.map(|(files, more)| (files.len(), more)), Some((MOST_CHANGED, 3)));
        let _ = std::fs::remove_dir_all(&dir);
    }
    use crate::domain::session::{Mode, Pick};

    #[test]
    fn changes_from_before_the_conversation_was_known_come_first() {
        #[derive(Default)]
        struct Kept(StdMutex<kael_embed::plan::WorkPlan>);
        impl kael_embed::plan::PlanStore for Kept {
            fn load(&self, _: &str) -> std::io::Result<Option<kael_embed::plan::WorkPlan>> {
                Ok(self.0.lock().ok().map(|p| p.clone()))
            }
            fn change(
                &self,
                _: &str,
                edit: &mut dyn FnMut(&mut kael_embed::plan::WorkPlan),
            ) -> std::io::Result<kael_embed::plan::WorkPlan> {
                let mut plan = self.0.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                edit(&mut plan);
                Ok(plan.clone())
            }
        }
        let (updates, _seen) = unbounded_channel();
        let host = Host::new(updates, false, Arc::default());
        let add = |text: &str| host.change_plan_now(&PlanChange::Add(text.into()));
        assert_eq!([add("one"), add("two")], [false, false]);
        let kept = Arc::new(Kept::default());
        host.plans.sit(kept.clone(), "c1".into());
        assert!(!add("three"), "the earlier ones aren't done yet");
        host.do_early_changes();
        assert!(add("four"));
        let plan = kept.0.lock().map(|p| p.clone()).unwrap_or_default();
        let texts: Vec<_> = plan.steps.iter().map(|s| s.text.as_str()).collect();
        assert_eq!(texts, ["one", "two", "three", "four"]);
    }

    #[test]
    fn a_choice_that_isnt_kept_is_said_with_what_comes_back() {
        let on = |mode| Steer { mode, ..Steer::default() };
        let (ask, auto) = (on(Mode::Ask), on(Mode::Auto));
        let says = not_kept(Some(Mode::Ask), &auto, false);
        assert!(says.contains(Mode::Ask.label()) && says.contains(&format!("start in {} again", Mode::Auto.label())), "{says}");
        assert!(not_kept(Some(Mode::Ask), &auto, true).contains("this chat and new ones"));
        assert!(!not_kept(None, &ask, false).contains(Mode::Ask.label()), "only the model wasn't");
    }

    fn asked(id: &str, allow_other: bool) -> engine::Question {
        engine::Question {
            id: id.into(),
            header: String::new(),
            text: format!("Question {id}?"),
            options: vec![engine::QuestionOption {
                value: format!("{id}-value"),
                label: "Pick me".into(),
                description: String::new(),
            }],
            multi_select: false,
            allow_other,
        }
    }

    #[test]
    fn a_skipped_question_keeps_the_other_answers_and_clicks_send_option_values() {
        let asked = [asked("a", true), asked("b", true), asked("c", false)];
        let picked = engine::QuestionAnswer::label("Pick me");
        let declined = engine::QuestionAnswer::Declined;
        assert_eq!(
            question_answers(&asked, vec![picked.clone(), declined.clone(), declined.clone()]),
            vec![
                engine::QuestionAnswer::label("a-value"),
                engine::QuestionAnswer::other(SKIPPED),
                declined.clone(),
            ],
            "a question that takes no typed answer stays declined"
        );
        assert_eq!(
            question_answers(&asked, vec![declined.clone(); 3]),
            vec![declined; 3],
            "skipping them all declines them"
        );
    }

    fn post(state: &Path, stem: &str, body: &serde_json::Value) {
        let dir = state.join("asks");
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::write(dir.join(format!("{stem}.json")), body.to_string());
    }

    fn answer_of(state: &Path, stem: &str) -> serde_json::Value {
        let text = std::fs::read_to_string(state.join(format!("asks/{stem}.answer.json")))
            .unwrap_or_default();
        serde_json::from_str(&text).unwrap_or_default()
    }

    /// The turn of process `pid` in the terminal, running since the epoch.
    fn terminal(pid: u32) -> Option<Asking> {
        Some(Asking {
            pid,
            since_ms: 0,
            place: Place::Terminal,
        })
    }

    async fn settle_a_little() {
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }

    fn copies_form() -> engine::ElicitationRequest {
        engine::ElicitationRequest {
            id: "e1".into(),
            server: "deploy".into(),
            message: "How many?".into(),
            kind: engine::ElicitationKind::Form(vec![
                engine::ElicitationField {
                    name: "name".into(),
                    title: "Name".into(),
                    description: String::new(),
                    required: true,
                    kind: engine::FieldKind::Text,
                    default: String::new(),
                    min: None,
                    max: None,
                    min_length: None,
                    max_length: None,
                },
                engine::ElicitationField {
                    name: "copies".into(),
                    title: "Copies".into(),
                    description: String::new(),
                    required: true,
                    kind: engine::FieldKind::Integer,
                    default: String::new(),
                    min: None,
                    max: Some(5.0),
                    min_length: None,
                    max_length: None,
                },
            ]),
        }
    }

    #[tokio::test]
    async fn a_form_asked_again_keeps_the_answers_and_giving_up_says_so() {
        use engine::Ui as _;
        let (updates, mut seen) = unbounded_channel();
        let waits: Shared<Waits> = Arc::default();
        let mut ui = TurnoutUi {
            updates,
            waits: waits.clone(),
            answering: false,
            plans: Plans::default(),
            folder: PathBuf::new(),
            running: None,
            limited: false,
        };
        let reply = tokio::spawn(ui.elicit(&copies_form()));
        let wrong = vec![
            engine::QuestionAnswer::other("web"),
            engine::QuestionAnswer::other("9"),
        ];
        for tried in 1..=FORM_TRIES {
            settle_a_little().await;
            let Ok(Update::Questions(card)) = seen.try_recv() else {
                panic!("try {tried} shows the card");
            };
            if tried > 1 {
                let Some(retry) = &card.retry else {
                    panic!("a card shown again carries the last answers")
                };
                assert_eq!(
                    (retry.question, retry.problem.as_str()),
                    (1, "It must be 5 or less.")
                );
                assert_eq!(retry.replies.len(), 2, "the right answer is kept too");
            }
            let answer = lock(&waits).questions.remove(&card.id);
            let Some(answer) = answer else {
                panic!("the card waits for an answer")
            };
            let _ = answer.send(wrong.clone());
        }
        let Ok(answer) = reply.await else {
            panic!("the form settles")
        };
        assert_eq!(answer, engine::ElicitationAnswer::Cancel);
        let Ok(Update::Turn(TurnEvent::Note(note))) = seen.try_recv() else {
            panic!("the cancel is told, not silent")
        };
        assert!(note.starts_with("deploy's form was cancelled"), "{note}");
    }

    #[tokio::test]
    async fn a_form_the_card_cannot_show_is_cancelled_with_a_note() {
        use engine::Ui as _;
        let (updates, mut seen) = unbounded_channel();
        let mut ui = TurnoutUi {
            updates,
            waits: Arc::default(),
            answering: false,
            plans: Plans::default(),
            folder: PathBuf::new(),
            running: None,
            limited: false,
        };
        let mut req = copies_form();
        req.kind =
            engine::ElicitationKind::Unsupported("The field x uses an unsupported schema".into());
        assert_eq!(ui.elicit(&req).await, engine::ElicitationAnswer::Cancel);
        let Ok(Update::Turn(TurnEvent::Note(note))) = seen.try_recv() else {
            panic!("the cancel is told, not silent")
        };
        assert!(note.contains("can't show (the field x"), "{note}");
    }

    #[test]
    fn a_limit_keeps_when_the_provider_is_back() {
        use engine::ErrorKind as K;
        assert_eq!(
            back_at(&K::Quota {
                resets_at: Some("1794853451".into())
            }),
            Some("1794853451".to_owned())
        );
        assert_eq!(
            back_at(&K::ModelQuota {
                resets_at: Some("5pm".into())
            }),
            Some("5pm".to_owned())
        );
        assert_eq!(back_at(&K::Quota { resets_at: None }), None);
        assert_eq!(back_at(&K::Network), None);
    }

    #[tokio::test]
    async fn a_form_taken_back_before_its_answer_leaves_a_note_and_one_after_does_not() {
        use engine::Ui as _;
        let (updates, mut seen) = unbounded_channel();
        let mut ui = TurnoutUi {
            updates,
            waits: Arc::default(),
            answering: false,
            plans: Plans::default(),
            folder: PathBuf::new(),
            running: None,
            limited: false,
        };
        let req = copies_form();
        let _pending = ui.elicit(&req);
        let Ok(Update::Questions(_)) = seen.try_recv() else {
            panic!("the form shows")
        };
        ui.elicitation_withdrawn(&req);
        assert!(matches!(seen.try_recv(), Ok(Update::QuestionsGone(_))));
        let Ok(Update::Turn(TurnEvent::Note(note))) = seen.try_recv() else {
            panic!("the turn says the form was taken back")
        };
        assert_eq!(note, forms::withdrawn(&req.server));

        let _pending = ui.elicit(&req);
        let Ok(Update::Questions(card)) = seen.try_recv() else {
            panic!("the form shows again")
        };
        lock(&ui.waits).questions.remove(&card.id);
        ui.elicitation_withdrawn(&req);
        assert!(matches!(seen.try_recv(), Ok(Update::QuestionsGone(_))));
        assert!(seen.try_recv().is_err(), "an answered form is not said to be taken back");
    }

    #[tokio::test]
    async fn the_terminals_asks_show_here_and_the_answer_given_here_goes_back() {
        let state = std::env::temp_dir().join(format!("turnout-relay-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&state);
        post(
            &state,
            "77-1",
            &serde_json::json!({"v":1,"pid":77,"n":1,"asked_ms":1,"kind":"approval",
                "tool":"Bash","summary":"cargo test","mode":"ask","always":"Bash(cargo test:*)"}),
        );
        post(
            &state,
            "77-2",
            &serde_json::json!({"v":1,"pid":77,"n":2,"asked_ms":2,"kind":"questions",
                "questions":[{"text":"Which branch?","choices":["main","turnout"]}]}),
        );
        let (updates, mut seen) = unbounded_channel();
        let waits: Shared<Waits> = Arc::default();
        let mut relayed = Relayed::default();
        relayed.look(&state, terminal(77), &waits, &updates);

        let Ok(Update::Approval(card)) = seen.try_recv() else {
            panic!("the approval shows first");
        };
        assert_eq!(
            (card.tool.as_str(), card.always.as_deref()),
            ("Bash", Some("Bash(cargo test:*)"))
        );
        let Ok(Update::Questions(asked)) = seen.try_recv() else {
            panic!("then the questions");
        };
        assert_eq!(asked.questions[0].choices.len(), 2);
        assert!(asked
            .note
            .as_deref()
            .is_some_and(|n| n.contains("terminal")));

        relayed.look(&state, terminal(77), &waits, &updates);
        assert!(
            seen.try_recv().is_err(),
            "an ask already shown is not shown again"
        );

        let allow = lock(&waits).permissions.remove(&card.id);
        let Some(allow) = allow else {
            panic!("the approval waits for an answer");
        };
        let _ = allow.send(Some(engine::Decision::AllowAlways));
        let pick = lock(&waits).questions.remove(&asked.id);
        let Some(pick) = pick else {
            panic!("the questions wait for an answer");
        };
        let _ = pick.send(vec![engine::QuestionAnswer::Picked {
            labels: vec!["turnout".into()],
            other: None,
        }]);
        settle_a_little().await;
        assert_eq!(answer_of(&state, "77-1")["answer"], "allow_always");
        assert_eq!(
            answer_of(&state, "77-2")["answers"][0]["labels"][0],
            "turnout"
        );

        // The terminal settles both: the cards come down here.
        let _ = std::fs::remove_file(state.join("asks/77-1.json"));
        let _ = std::fs::remove_file(state.join("asks/77-2.json"));
        relayed.look(&state, terminal(77), &waits, &updates);
        let gone: Vec<Update> = std::iter::from_fn(|| seen.try_recv().ok()).collect();
        assert!(matches!(
            gone.as_slice(),
            [Update::ApprovalGone(_), Update::QuestionsGone(_)]
                | [Update::QuestionsGone(_), Update::ApprovalGone(_)]
        ));
        let _ = std::fs::remove_dir_all(&state);
    }

    #[tokio::test]
    async fn an_ask_the_terminal_answered_first_comes_down_without_an_answer_from_here() {
        let state =
            std::env::temp_dir().join(format!("turnout-relay-first-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&state);
        post(
            &state,
            "78-1",
            &serde_json::json!({"v":1,"pid":78,"n":1,"asked_ms":1,"kind":"approval",
                "tool":"Edit","summary":"src/lib.rs","mode":"ask"}),
        );
        let (updates, mut seen) = unbounded_channel();
        let waits: Shared<Waits> = Arc::default();
        let mut relayed = Relayed::default();
        relayed.look(&state, terminal(78), &waits, &updates);
        let Ok(Update::Approval(card)) = seen.try_recv() else {
            panic!("the approval shows");
        };
        let _ = std::fs::remove_file(state.join("asks/78-1.json"));
        relayed.look(&state, None, &waits, &updates);
        assert!(matches!(seen.try_recv(), Ok(Update::ApprovalGone(id)) if id == card.id));
        assert!(
            lock(&waits).permissions.is_empty(),
            "nothing waits for an answer here"
        );
        assert!(!state.join("asks/78-1.answer.json").exists());
        let _ = std::fs::remove_dir_all(&state);
    }

    fn saved(
        tools: &[&str],
        steps: Vec<engine::ShownStep>,
        ok: bool,
        stopped: bool,
    ) -> engine::SavedTurn {
        engine::SavedTurn {
            prompt: "fix it".into(),
            provider: engine::ProviderId::Claude,
            model: "claude-sonnet-5-5".into(),
            reply: "Fixed.".into(),
            tools: tools.iter().map(|t| (*t).to_owned()).collect(),
            ok,
            shown: engine::TurnShown {
                steps,
                ..engine::TurnShown::default()
            },
            note: false,
            stopped,
            moved: false,
        }
    }

    #[test]
    fn a_reopened_commit_or_pr_turn_shows_its_short_words() {
        let commit = engine::canned::commit_prompt(None);
        let mut t = saved(&[], vec![], true, false);
        t.prompt = commit.clone();
        assert_eq!(saved_turn(t).prompt, "Commit the changes");
        // The terminal's `/commit <hint>`, and either after a note carried from `/compact`.
        let hinted = engine::canned::commit_prompt(Some("tidy the parser"));
        assert_eq!(shown_prompt(hinted), "Commit the changes: tidy the parser");
        let carried = format!("Summary of the work so far.{CARRIED}{commit}");
        assert_eq!(shown_prompt(carried), "Commit the changes");
        // `/pr` on a trunk with a task, on a branch, against a base, detached.
        for pr in [
            engine::canned::pr_prompt(None, Some("master"), Some("Fix the lexer")),
            engine::canned::pr_prompt(None, Some("jev/lexer"), None),
            engine::canned::pr_prompt(Some("release"), Some("x"), None),
            engine::canned::pr_prompt(None, None, Some("t")),
        ] {
            assert_eq!(shown_prompt(pr), "Open a pull request");
        }
    }

    #[test]
    fn a_commit_is_asked_for_with_the_persons_words() {
        let ask = Ask::canned(Canned::Commit, Some("only a.txt, not the rest"), None);
        assert_eq!(ask.shown, "Commit the changes: only a.txt, not the rest");
        assert!(ask.prompt.contains("only a.txt, not the rest"), "{}", ask.prompt);
        assert_eq!(shown_prompt(ask.prompt), ask.shown);
        for words in ["one\n\n---\n\ntwo", "The person says about the change: x.", "only a.txt...", "é"] {
            let prompt = canned(None, Canned::Commit, Some(words));
            let shown = Canned::Commit.shown(Some(words));
            assert_eq!(shown_prompt(format!("A summary.{CARRIED}{prompt}")), shown);
            assert_eq!(shown_prompt(prompt), shown);
        }
        assert_eq!(canned(None, Canned::Commit, None), engine::canned::commit_prompt(None));
    }

    #[test]
    fn a_reopened_turn_the_person_wrote_keeps_their_words() {
        for words in [
            "fix it",
            "Commit the current changes",
            "Prepare a pull request against main, please",
            "/clear",
            "",
        ] {
            assert_eq!(shown_prompt(words.to_owned()), words);
            let ask = Ask::written(words.to_owned(), Vec::new(), Path::new("/"));
            assert_eq!((shown_prompt(ask.prompt).as_str(), ask.shown.as_str()), (words, words), "as it went out");
        }
        assert_eq!(common_start("abcd", "abxy"), "ab");
        assert_eq!(common_end("xé.", "yé."), "é.");
    }

    #[test]
    fn saved_steps_are_named_as_they_were_while_they_ran() {
        let steps = vec![
            engine::ShownStep {
                ok: Some(true),
                preview: "1\tuse crate::token;".into(),
                edit: None,
            },
            engine::ShownStep {
                ok: Some(false),
                preview: "Exit code 101\nerror[E0425]".into(),
                edit: None,
            },
            engine::ShownStep {
                ok: Some(true),
                preview: "The file a.txt has been updated.".into(),
                edit: Some(engine::ShownEdit {
                    path: "/w/a.txt".into(),
                    counts: (1, 3),
                    ..engine::ShownEdit::default()
                }),
            },
        ];
        let turn = saved_turn(saved(
            &[
                "Read /w/src/lib.rs",
                "Bash cargo test",
                "Edit /w/a.txt",
                "Bash ls",
            ],
            steps,
            true,
            false,
        ));
        let rows: Vec<(&str, StepState, &str)> = turn
            .steps
            .iter()
            .map(|s| (s.label.as_str(), s.state, s.output.as_str()))
            .collect();
        assert_eq!(
            rows,
            [
                ("Read /w/src/lib.rs", StepState::Done, "1\tuse crate::token;"),
                (
                    "Bash cargo test",
                    StepState::Failed,
                    "Exit code 101\nerror[E0425]"
                ),
                (
                    "Edit /w/a.txt",
                    StepState::Done,
                    "The file a.txt has been updated."
                ),
                // A step whose outcome wasn't kept still shows, named.
                ("Bash ls", StepState::Done, ""),
            ]
        );
        let edit = turn.steps[2].edit.as_ref().map(|e| (e.added, e.removed));
        assert_eq!(edit, Some((3, 1)));
        assert_eq!(turn.end, Some(TurnEnd::Done));
        // Times the engine never kept stay unknown.
        assert_eq!((turn.asked_ms, turn.took_ms), (0, None));
    }

    #[test]
    fn a_stopped_answer_reopens_as_far_as_it_had_come() {
        let turn = |reply: &str| saved_turn(engine::SavedTurn { reply: reply.into(), ..saved(&[], vec![], false, true) });
        let half = turn("It starts with");
        assert_eq!((half.answer.as_str(), half.end), ("It starts with", Some(TurnEnd::Stopped)));
        assert_eq!(turn("").answer, "");
        let quotes = turn("The log says\n(no answer: limit)");
        assert_eq!((quotes.answer.as_str(), quotes.end), ("The log says\n(no answer: limit)", Some(TurnEnd::Stopped)));
    }

    #[test]
    fn what_was_written_before_a_setting_changed_reopens_too() {
        let part = |reply: &str, moved: bool, stopped: bool, ok: bool| engine::SavedTurn {
            reply: reply.into(),
            moved,
            shown: engine::TurnShown { asked_ms: 5, ..engine::TurnShown::default() },
            ..saved(&[], vec![], ok, stopped)
        };
        let read = |parts: Vec<engine::SavedTurn>| shown_turns(parts).into_iter().map(|t| (t.answer, t.end)).collect::<Vec<_>>();
        let both = |end| vec![("One,\n\nand two".to_owned(), Some(end))];
        assert_eq!(read(vec![part("One,", true, false, false), part("and two", false, true, false)]), both(TurnEnd::Stopped));
        assert_eq!(read(vec![part("One,", true, false, false), part("and two", false, false, true)]), both(TurnEnd::Done));
        assert_eq!(read(vec![part("One,", true, false, false), part("", false, true, false)]), [("One,".to_owned(), Some(TurnEnd::Stopped))]);
        let failed = "lost\n(no answer: server error)";
        assert_eq!(read(vec![part("One,", true, false, false), part(failed, false, false, false), part("and two", false, false, true)]), both(TurnEnd::Done), "as it was live");
    }

    #[test]
    fn the_step_a_stopped_turn_was_on_reopens_as_stopped() {
        let step = |ok| engine::ShownStep {
            ok,
            ..engine::ShownStep::default()
        };
        let states = |last: Option<bool>, stopped: bool| {
            let steps = vec![step(None), step(last)];
            let turn = saved_turn(saved(&["Read a.rs", "Bash sleep 9"], steps, !stopped, stopped));
            turn.steps.iter().map(|s| s.state).collect::<Vec<_>>()
        };
        assert_eq!(states(None, true), [StepState::Done, StepState::Stopped]);
        assert_eq!(states(Some(true), true), [StepState::Done; 2], "it was over by then");
        let edit = engine::ShownStep { edit: Some(engine::ShownEdit::default()), ..engine::ShownStep::default() };
        let turn = saved_turn(saved(&["Edit a.rs", "Read b.rs"], vec![edit, step(Some(true))], false, true));
        let states_of = turn.steps.iter().map(|s| s.state).collect::<Vec<_>>();
        assert_eq!(states_of, [StepState::Stopped, StepState::Done], "an edit says how it went");
        assert_eq!(states(None, false), [StepState::Done; 2], "the provider didn't say");
        let steps = vec![step(None), step(None)];
        let moved = engine::SavedTurn { moved: true, ..saved(&["Read a.rs", "Bash sleep 9"], steps, false, false) };
        assert_eq!(saved_turn(moved).steps.last().map(|s| s.state), Some(StepState::Stopped));
    }

    #[test]
    fn a_stopped_turn_reopens_as_stopped_not_failed() {
        let turn = saved_turn(saved(&[], vec![], false, true));
        assert_eq!(turn.end, Some(TurnEnd::Stopped));
        let failed = saved_turn(saved(&[], vec![], false, false));
        assert_eq!(failed.end, Some(TurnEnd::Failed(String::new())));
        assert_eq!(failed.answer, "Fixed.");
    }

    /// Waits up to a second for `done`.
    async fn eventually(done: impl Fn() -> bool) -> bool {
        for _ in 0..100 {
            if done() {
                return true;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        done()
    }

    #[tokio::test]
    async fn stop_and_answers_get_through_while_a_turn_holds_the_engine() {
        let (updates, mut seen) = unbounded_channel();
        let host = Host::new(updates, false, Arc::default());
        let (slot, waits, asked) = (
            host.engine.clone(),
            host.waits.clone(),
            host.asked.clone(),
        );
        // A running turn holds the engine.
        let turn = slot.lock().await;
        let (commands, inbox) = unbounded_channel();
        tokio::spawn(host.run(inbox));
        // Commands that need the engine wait for it, behind the turn.
        let _ = commands.send(Command::Rename("later".into()));
        let _ = commands.send(Command::Undo);

        let (allow, allowed) = oneshot::channel();
        let (pick, picked) = oneshot::channel();
        let (approval, questions) = {
            let mut w = lock(&waits);
            let approval = w.id_for("permission");
            w.permissions.insert(approval, allow);
            let questions = w.id_for("questions");
            w.questions.insert(questions, pick);
            (approval, questions)
        };
        let _ = commands.send(Command::Approve {
            id: approval,
            answer: ApprovalAnswer::Once,
        });
        let _ = commands.send(Command::Answer {
            id: questions,
            replies: vec![Reply::Skipped],
        });
        let second = std::time::Duration::from_secs(1);
        assert!(matches!(
            tokio::time::timeout(second, allowed).await,
            Ok(Ok(Some(engine::Decision::Allow)))
        ));
        assert!(matches!(
            tokio::time::timeout(second, picked).await,
            Ok(Ok(answers)) if matches!(answers.as_slice(), [engine::QuestionAnswer::Declined])
        ));

        // A turn asked for while the engine is busy waits in the queue. Stop ends it there,
        // and it doesn't run when its place comes.
        let _ = commands.send(Command::Compact { focus: None });
        let _ = commands.send(Command::Stop);
        let stopped = || lock(&asked).as_ref().is_some_and(|a| a.cancel.is_cancelled());
        assert!(eventually(stopped).await);
        let ended = |seen: &mut UnboundedReceiver<Update>| {
            std::iter::from_fn(|| seen.try_recv().ok())
                .filter(|u| matches!(u, Update::Turn(TurnEvent::Ended(TurnEnd::Stopped))))
                .count()
        };
        tokio::time::sleep(Duration::from_millis(20)).await;
        assert_eq!(ended(&mut seen), 1, "it ends at once");
        drop(turn);
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert_eq!(ended(&mut seen), 0, "and only once");
    }

    #[test]
    fn a_picked_mode_is_held_to_the_projects_limit_as_it_is_now() {
        let dir = std::env::temp_dir().join(format!("turnout-held-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::create_dir_all(dir.join(".kael"));
        let (updates, mut seen) = unbounded_channel();
        let host = Host::new(updates, false, Arc::default());
        lock(&host.picked).folder = dir.clone();
        let runs_in = |host: &Host| host.held(&mut lock(&host.picked));
        let mut told = || {
            std::iter::from_fn(|| seen.try_recv().ok())
                .filter_map(|u| match u {
                    Update::Limit(limit) => Some(limit.map(|l| l.most)),
                    _ => None,
                })
                .collect::<Vec<_>>()
        };
        host.pick(Mode::Auto);
        assert_eq!((runs_in(&host), told()), (engine::Mode::Auto, vec![None]));
        // A pull or an edit brings a limit in while the chat is open.
        let team = dir.join(".kael/team.json");
        let _ = std::fs::write(&team, r#"{"max_profile":"careful"}"#);
        assert_eq!((runs_in(&host), told()), (engine::Mode::Ask, vec![Some(Mode::Ask)]));
        host.pick(Mode::Auto);
        assert_eq!((runs_in(&host), told()), (engine::Mode::Ask, vec![]), "it is said once");
        host.pick(Mode::Plan);
        assert_eq!(runs_in(&host), engine::Mode::Plan, "less than the limit is fine");
        host.pick(Mode::Ask);
        let _ = std::fs::remove_file(&team);
        host.look_at_limit();
        assert_eq!((runs_in(&host), told()), (engine::Mode::Ask, vec![None]), "nobody picked more since");
        host.pick(Mode::Auto);
        assert_eq!((runs_in(&host), told()), (engine::Mode::Auto, vec![]));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_failed_turn_reopens_with_why_it_got_no_answer() {
        let mut t = saved(&[], vec![], false, false);
        t.reply = "(no answer: segmentation fault)".into();
        let failed = saved_turn(t);
        assert_eq!(
            failed.end,
            Some(TurnEnd::Failed("segmentation fault".into()))
        );
        assert_eq!(
            failed.answer, "",
            "the reason shows once, in the error card"
        );
        let mut t = saved(&[], vec![], false, false);
        t.reply = "(no answer: )".into();
        let failed = saved_turn(t);
        assert_eq!(failed.end, Some(TurnEnd::Failed(String::new())));
        assert_eq!(
            failed.answer, "",
            "nothing to say, so the card says nothing more"
        );
    }

    #[test]
    fn a_failed_turn_that_had_begun_its_answer_reopens_with_both() {
        let failed = |reply: &str| {
            let turn = saved_turn(engine::SavedTurn { reply: reply.into(), ..saved(&[], vec![], false, false) });
            let backs: Vec<_> = turn.switches.iter().map(|s| s.back.clone()).collect();
            (turn.answer, turn.end, backs)
        };
        let begun = "I looked at the parser and\n\nits usage limit check";
        assert_eq!(
            failed(&format!("{begun}\n(no answer: Claude AI usage limit reached|1798095514)")),
            (begun.to_owned(), Some(TurnEnd::NoRoute(String::new())), vec![Some("1798095514".to_owned())])
        );
        assert_eq!(
            failed(&format!("{begun}\n(no answer: connection reset)")),
            (begun.to_owned(), Some(TurnEnd::Failed("connection reset".into())), vec![]),
            "a limit the answer is about is not why it ended"
        );
    }

    #[test]
    fn a_saved_edit_counts_its_lines_as_git_does_when_they_were_all_kept() {
        let edit = |removed: &[&str], added: &[&str], counts| engine::ShownEdit {
            path: "a.txt".into(),
            removed: removed.iter().map(|l| (*l).to_owned()).collect(),
            added: added.iter().map(|l| (*l).to_owned()).collect(),
            counts,
        };
        let whole = saved_edit(&edit(&["hello"], &["hello", "one", "two", "three"], (1, 4)));
        assert_eq!(
            (whole.added, whole.removed),
            (3, 0),
            "the kept line isn't counted, as in Changes"
        );
        let cut = saved_edit(&edit(&["a"], &["a", "b"], (500, 900)));
        assert_eq!(
            (cut.added, cut.removed),
            (900, 500),
            "cut lines can't be compared: the engine's counts"
        );
    }

    #[test]
    fn a_limit_reads_the_same_when_the_chat_is_opened_again() {
        let failed = |why: &str| engine::SavedTurn {
            reply: format!("(no answer: {why})"),
            ..saved(&[], vec![], false, false)
        };
        let turn = saved_turn(failed("Claude AI usage limit reached|1798095514"));
        assert_eq!(turn.end, Some(TurnEnd::NoRoute(String::new())));
        let limits: Vec<_> = turn.switches.iter().map(|s| (s.from.as_str(), s.back.as_deref())).collect();
        assert_eq!(limits, [("Claude", Some("1798095514"))]);
        assert_eq!(saved_turn(failed("5-hour limit reached ∙ resets 3pm")).end, turn.end);
        assert_eq!(saved_turn(failed("connection reset")).end, Some(TurnEnd::Failed("connection reset".into())));
        // Another AI took over and answered: that is one turn, and nothing of the limit is left.
        let turns = shown_turns(vec![failed("usage limit reached|1798095514"), saved(&[], vec![], true, false)]);
        let ends: Vec<_> = turns.iter().map(|t| (t.end.clone(), t.answer.as_str())).collect();
        assert_eq!(ends, [(Some(TurnEnd::Done), "Fixed.")]);
    }

    #[test]
    fn a_limit_in_a_turn_is_noted_whether_or_not_another_ai_is_tried() {
        use engine::Ui as _;
        let (updates, mut seen) = unbounded_channel();
        let mut ui = TurnoutUi {
            updates,
            waits: Arc::default(),
            answering: false,
            plans: Plans::default(),
            folder: PathBuf::new(),
            running: None,
            limited: false,
        };
        let mut fails = |kind: engine::ErrorKind, will_retry| {
            ui.failover(&engine::Failover {
                provider: engine::ProviderId::Claude,
                model: "m",
                kind: &kind,
                message: "it said so",
                discarded: false,
                will_retry,
                text: "",
            });
            let Ok(Update::Turn(TurnEvent::Switched(switch))) = seen.try_recv() else {
                panic!("the failure is told")
            };
            (ui.limited, switch.back)
        };
        let limit = |at: &str| engine::ErrorKind::Quota { resets_at: Some(at.into()) };
        assert_eq!(fails(limit("5pm"), true), (true, Some("5pm".to_owned())));
        assert_eq!(fails(engine::ErrorKind::Network, true), (false, None));
        let (limited, back) = fails(limit("2h"), false);
        let back: u64 = back.and_then(|b| b.parse().ok()).unwrap_or_default();
        assert!(limited && back.abs_diff(now_ms() / 1000 + 7_200) < 5, "{back}");
    }

    #[test]
    fn a_saved_turn_keeps_its_reasoning_in_paragraphs() {
        let mut t = saved(&[], vec![], false, false);
        t.shown.thinking =
            "**Reading the parser.** Lines split here.**Checking callers** Then two: A and B.".into();
        assert_eq!(
            saved_turn(t).reasoning,
            "**Reading the parser.** Lines split here.\n\n**Checking callers** Then two: A and B."
        );
        assert_eq!(saved_reasoning("Use e.g. the parser. Then stop."), "Use e.g. the parser. Then stop.");
        assert_eq!(saved_reasoning(""), "");
    }

    #[test]
    fn a_saved_turn_keeps_its_tokens_and_context() {
        let mut t = saved(&[], vec![], true, false);
        t.shown.tokens = Some(engine::ShownTokens {
            input: 9_000,
            output: 300,
            context: Some(12_000),
            window: None,
        });
        let turn = saved_turn(t);
        assert_eq!(turn.tokens, Some((9_000, 300)));
        let window = engine::model_context_window(engine::ProviderId::Claude, "claude-sonnet-5-5");
        assert_eq!(
            turn.context,
            window.map(|w| (12_000, w)),
            "a window the provider didn't say comes from the catalog"
        );
        let old = saved_turn(saved(&[], vec![], true, false));
        assert_eq!((old.tokens, old.context), (None, None));
    }

    #[test]
    fn files_that_are_not_images_are_named_in_the_prompt() {
        let prompt = with_files("look", &["/a/shot.PNG".into(), "/a/notes.md".into()]);
        assert_eq!(prompt, "look\n\nAttached files:\n- /a/notes.md");
        assert_eq!(with_files("look", &[]), "look");
        // Claude would clear the chat it keeps, and answer nothing.
        let prompt = |files| Ask::written("/clear".into(), files, Path::new("/")).prompt;
        assert_eq!(prompt(Vec::new()), " /clear");
        assert!(prompt(vec!["/a/notes.md".into()]).starts_with(" /clear\n"));
    }

    #[test]
    fn shares_become_whole_percentages() {
        assert_eq!(percent(0.624), 62);
        assert_eq!(percent(1.7), 100);
        assert_eq!(percent(-0.2), 0);
    }

    fn kept_dir(name: &str) -> std::path::PathBuf {
        let state = std::env::temp_dir().join(format!("turnout-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&state);
        let _ = std::fs::create_dir_all(&state);
        state
    }

    #[test]
    fn the_windows_own_choices_dont_come_back_as_the_terminals() {
        let state = kept_dir("kept");
        let kept: Shared<Kept> = Arc::default();
        let told = &mut 0;
        assert!(
            steer_changed(&kept, &state, told).is_some(),
            "the first look says what is kept"
        );
        let mut steer = prefs::load(&state);
        steer.mode = Mode::Plan;
        // One whose name the files can't hold reads back as another, and is still the window's.
        steer.pick = Pick::Model {
            provider: "nanogpt".into(),
            model: "Some-Model-In-Capitals".into(),
        };
        keep_steer(&kept, &state, (&steer, SteerPart::Mode), 1);
        keep_steer(&kept, &state, (&steer, SteerPart::Model), 2);
        assert_eq!(steer_changed(&kept, &state, told), None, "kept here");
        steer.mode = Mode::Edit;
        prefs::keep(&state, &steer, SteerPart::Mode);
        assert_eq!(
            steer_changed(&kept, &state, told),
            Some(Update::Steer {
                steer: prefs::as_kept(&steer),
                keeps: 2
            }),
            "changed in the terminal"
        );
        let _ = std::fs::remove_dir_all(&state);
    }

    #[test]
    fn a_choice_made_here_hides_none_of_the_terminals() {
        let state = kept_dir("hides");
        let kept: Shared<Kept> = Arc::default();
        // Kept before anything looked: what else is kept is still news.
        let plan = Steer { mode: Mode::Plan, ..Steer::default() };
        keep_steer(&kept, &state, (&plan, SteerPart::Mode), 1);
        let told = &mut 0;
        let news = |steer: &Steer, keeps| Some(Update::Steer { steer: steer.clone(), keeps });
        assert_eq!(steer_changed(&kept, &state, told), news(&prefs::load(&state), 1));
        // The terminal sets its own check, and before the next look a chat here changes the mode.
        let mut both = prefs::load(&state);
        both.check = crate::domain::session::Check::Command("npm test".into());
        prefs::keep(&state, &both, SteerPart::Check);
        let edit = Steer { mode: Mode::Edit, ..Steer::default() };
        keep_steer(&kept, &state, (&edit, SteerPart::Mode), 2);
        both.mode = Mode::Edit;
        assert_eq!(prefs::load(&state), both);
        assert_eq!(steer_changed(&kept, &state, told), news(&both, 2));
        let _ = std::fs::remove_dir_all(&state);
    }

    #[test]
    fn a_choice_made_in_one_chat_is_no_news_to_the_others() {
        let state = kept_dir("chats");
        let kept: Shared<Kept> = Arc::default();
        let (one, two) = (&mut 0, &mut 0);
        assert!(steer_changed(&kept, &state, one).is_some(), "the first look");
        let mut steer = prefs::load(&state);
        steer.mode = Mode::Plan;
        keep_steer(&kept, &state, (&steer, SteerPart::Mode), 1);
        // The one that starts just now never hears of what was there before.
        assert_eq!(steer_changed(&kept, &state, two), None);
        // Another chat's engine is slower to keep an earlier choice: the later one stays.
        let mut later = steer.clone();
        later.mode = Mode::Edit;
        keep_steer(&kept, &state, (&later, SteerPart::Mode), 3);
        keep_steer(&kept, &state, (&steer, SteerPart::Mode), 2);
        assert_eq!(prefs::load(&state).mode, Mode::Edit);
        // What the terminal changes is news to each, once.
        later.mode = Mode::Auto;
        prefs::keep(&state, &later, SteerPart::Mode);
        let news = Some(Update::Steer {
            steer: later.clone(),
            keeps: 3,
        });
        assert_eq!(steer_changed(&kept, &state, one), news);
        assert_eq!(steer_changed(&kept, &state, two), news);
        assert_eq!(steer_changed(&kept, &state, two), None);
        let _ = std::fs::remove_dir_all(&state);
    }

    /// The window and the terminal change the mode over each other, for real: a terminal, a look
    /// for its changes and the window's own keeping, all at once. However they fall, the window
    /// ends on what is kept.
    #[test]
    fn window_and_terminal_agree_after_changing_the_mode_at_once() {
        use std::sync::mpsc::channel;
        use std::time::Duration;
        let (state, terminal) = (kept_dir("race"), kept_dir("race-terminal"));
        // As another program does it: a file of its own, moved over the kept one.
        let save = |mode: Mode| {
            let mode = prefs::engine_mode(mode);
            let _ = engine::prefs::save_mode_with(&engine::prefs::SystemHost, &terminal, mode);
            for file in std::fs::read_dir(&terminal).into_iter().flatten().flatten() {
                let _ = std::fs::rename(file.path(), state.join(file.file_name()));
            }
        };
        for round in 0..150_u64 {
            let kept: Shared<Kept> = Arc::default();
            save(Mode::Ask);
            steer_changed(&kept, &state, &mut 0);
            let mut steer = prefs::load(&state);
            let (updates, inbox) = channel();
            let (keep, jobs) = channel::<(Steer, u64)>();
            std::thread::scope(|s| {
                s.spawn(|| {
                    std::thread::sleep(Duration::from_micros(round * 37 % 6000));
                    save(Mode::Auto);
                });
                // The engine's side: keeping what the window sends, and looking meanwhile.
                s.spawn(|| {
                    for (steer, keeps) in jobs {
                        keep_steer(&kept, &state, (&steer, SteerPart::Mode), keeps);
                    }
                });
                s.spawn(|| {
                    let told = &mut 1;
                    for _ in 0..8 {
                        std::thread::sleep(Duration::from_micros(700));
                        if let Some(update) = steer_changed(&kept, &state, told) {
                            let _ = updates.send(update);
                        }
                    }
                });
                // The window: a pick, then another while the first may still be written.
                for (mode, keeps) in [(Mode::Plan, 1), (Mode::Edit, 2)] {
                    std::thread::sleep(Duration::from_micros(round * 53 % 2500));
                    steer.mode = mode;
                    let _ = keep.send((steer.clone(), keeps));
                }
                drop(keep);
            });
            // What came meanwhile, and the next look, once all is quiet.
            drop(updates);
            for update in inbox.into_iter().chain(steer_changed(&kept, &state, &mut 0)) {
                if let Update::Steer { steer: now, keeps } = update {
                    if keeps == 2 {
                        steer = now;
                    }
                }
            }
            assert_eq!(steer, prefs::load(&state), "round {round}");
        }
        let _ = std::fs::remove_dir_all(&state);
        let _ = std::fs::remove_dir_all(&terminal);
    }

    #[test]
    fn provider_names_read_as_people_write_them() {
        assert_eq!(provider_name("deepseek"), "DeepSeek");
        assert_eq!(provider_name("antigravity"), "Antigravity");
        assert_eq!(provider_name("oathbreaker"), "Oathbreaker");
        assert_eq!(provider_name("nanogpt"), "NanoGPT");
    }
}
