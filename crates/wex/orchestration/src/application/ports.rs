//! The doors the delegator talks through. Real adapters live in
//! `orchestration::infrastructure`; tests use fakes.

use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use anyhow::Result;
use serde_json::Value;

use kael_backend::auto_skip::Skipped;
use kael_backend::{Approver, BackendFactory, ProviderId, TurnError, TurnOutcome, TurnRequest};
use kael_catalog::domain::model_table::{ModelSpec, TaskType};
use kael_judgment::application::judge::Router;
use kael_judgment::domain::want::ProviderWant;
use crate::domain::leave::Leave;
use crate::domain::delegation::DelegateRequest;
use crate::domain::recovery::Scan;
use crate::domain::worker::{Owner, Saved};

pub type BoxFut<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// A worktree [`Worktrees::create`] just made for a worker.
pub struct Created {
    /// The checkout the worker works in.
    pub path: PathBuf,
    /// What to tell the worker before its brief when the project's dependencies could not be
    /// set up, so it does not claim to have run checks it could not run. `None` when there is
    /// nothing to say.
    pub dependency_note: Option<String>,
}

/// The only door to git. Real: [`GitWorktrees`]; tests use a fake. Every method blocks;
/// the [`Delegator`] runs them off the async threads in one place.
pub trait Worktrees: Send + Sync {
    /// The repository workers start from and merges apply to.
    fn repo(&self) -> PathBuf;
    /// The directory every worktree lives under.
    fn root(&self) -> PathBuf;
    /// A fresh isolated working copy at the main tree's `HEAD`, named `id`, with the project's
    /// dependencies set up for the worker.
    fn create(&self, id: &str) -> Result<Created>;
    /// A second working copy named `id`, holding what the worker in `of` has changed so far (not
    /// committed, new files staged), for a worker that checks it: nothing done in it reaches `of`.
    fn copy(&self, id: &str, of: &Path) -> Result<Created>;
    /// Everything the worker changed in `path` (new files included) as one patch.
    fn diff(&self, path: &Path) -> Result<String>;
    /// Apply `patch` to the MAIN working tree. On failure the tree is left as it was.
    fn apply(&self, patch: &str) -> Result<()>;
    /// Take an applied `patch` back out of the MAIN working tree. On failure nothing changes.
    fn unapply(&self, patch: &str) -> Result<()>;
    /// Delete a worktree checkout.
    fn remove(&self, path: &Path) -> Result<()>;
    /// Forget the bookkeeping of worktrees whose directory is gone (`git worktree prune`).
    fn prune(&self, repo: &Path) -> Result<()>;
    /// When a file the worker changed in `path` was last written (ms since the epoch); `None`
    /// when it changed nothing yet or that cannot be told. What `wait` shows of a running worker.
    fn last_change_ms(&self, _path: &Path) -> Option<u64> {
        None
    }
}

/// Who is running. Real: [`ProcLiveness`]; tests inject a fake, so no test needs real pids.
pub trait Liveness: Send + Sync {
    /// This process.
    fn me(&self) -> Owner;
    /// Is that process still running? Unsure counts as yes: nothing of a live server may
    /// be touched, and a dead one's records only wait longer.
    fn alive(&self, owner: &Owner) -> bool;
}

/// Where worker records live. Every method blocks on disk: the [`Delegator`] calls them
/// only off the async threads and never under its registry lock. Real: [`Store`].
pub trait Records: Send + Sync {
    fn save(&self, s: &Saved);
    fn remove(&self, id: &str);
    fn load(&self) -> Vec<Saved>;
    /// The worker just began a tool call (`summary`), the `count`th. Kept beside its record
    /// so a screen can show what a running worker is doing; nothing depends on it.
    fn note_activity(&self, _id: &str, _count: usize, _summary: &str) {}
    /// One step of the worker's run, for a screen that watches it ([`crate::domain::worker_step`]).
    fn note_step(&self, _id: &str, _step: &crate::domain::worker_step::WorkerStep) {}
    /// The number for `conversation`'s next worker: `at_least`, or past every number the
    /// conversation has used if that is higher, so `w3` names one worker in a conversation
    /// even after the server that made `w1` and `w2` stopped. Remembered from then on.
    fn take_number(&self, _conversation: &str, at_least: u64) -> u64 {
        at_least
    }
    /// How many of `conversation`'s delegated pieces still run and how many ended and wait to
    /// be collected, started by `planner` (`provider:model`). Kael reads it to call the planner
    /// back once they have ended ([`crate::infrastructure::worker_tasks_file`]).
    fn note_tasks(&self, _conversation: &str, _tasks: &crate::domain::open_tasks::OpenTasks) {}
    /// Whether the person asked, since the last call, for everything handed out in
    /// `conversation` to stop ([`crate::infrastructure::worker_tasks_file::stop`]).
    fn take_stop(&self, _conversation: &str) -> bool {
        false
    }
    /// How far the workers of `conversation` may go now, by the mode the person picked. Kael writes
    /// it down before a planner starts, so a conversation without one asks.
    fn leave(&self, _conversation: &str) -> Leave {
        Leave::Usual
    }
    /// Persist a finished worker's full report so `show_report` can read past the summary limit.
    fn save_report(&self, _id: &str, _report: &str) {}
    /// Read a persisted worker report, if present.
    fn read_report(&self, _id: &str) -> Option<String> {
        None
    }
}

/// The person's line to a running worker, from Kael's worker view: what they send it, and
/// the questions it puts to them while they watch. The delegate server holds one per state
/// directory; [`crate::infrastructure::worker_pilot_file`] keeps it in files.
pub trait Pilot: Send + Sync {
    /// What the person sent worker `id` since the last call, oldest first.
    fn take(&self, id: &str) -> Vec<crate::domain::worker_pilot::PilotMessage>;
    /// Whether the person has worker `id` open in Kael right now.
    fn watched(&self, id: &str) -> bool;
    /// Put `question` to the person watching worker `id`, in place of any earlier one.
    fn ask(&self, id: &str, question: &crate::domain::worker_pilot::PilotQuestion);
    /// The question to worker `id`'s watcher was answered or withdrawn.
    fn clear_question(&self, id: &str);
    /// Worker `id`'s run has begun: from now on it takes what the person sends.
    fn open(&self, _id: &str) {}
    /// Worker `id`'s run is over: what was sent it and any question go, and it takes no more.
    fn finish(&self, id: &str);
}

/// Where the work on a step of the plan beside the chat ended up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StepEnd {
    /// It is in the working tree, or reported when there was nothing to change.
    Done,
    /// It is finished, and waits for the planner's review.
    ToMerge,
    Failed(String),
    /// Nothing of it stays: discarded, undone, or no change was made.
    Open,
}

/// The plan beside the chat of one conversation, as far as workers carry out its steps.
/// Every method blocks.
pub trait StepBoard: Send + Sync {
    /// Worker `worker` starts on step `step`.
    fn given(&self, step: &str, worker: &str);
    /// What became of `worker`'s work, when it has a step.
    fn ended(&self, worker: &str, end: &StepEnd);
}

/// What Kael and the delegate server tell each other about grilling, per conversation: whether
/// the person wants it, the work that ran out of rounds and what to do with it, what each
/// grilling came to, and the workers' calls that auto mode skipped. In auto mode nobody is asked, and
/// the planner reviews what would have waited. Kael shows the questions, so it says it is there ([`GrillDesk::attend`]);
/// the server waits for an answer only while it is. Real:
/// [`crate::infrastructure::grill_desk_file::DeskFiles`]. Every method is a small file or two.
pub trait GrillDesk: Send + Sync {
    /// Kael is there to ask the person of `conversation`, now; `asking` are the keys of the
    /// questions whether to grill that it is putting to them.
    fn attend(&self, conversation: &str, asking: &[&str]);
    /// Whether Kael said so in the last few seconds.
    fn attended(&self, conversation: &str) -> bool;
    /// Whether it did, and is putting the question under `key` to the person.
    fn asking(&self, conversation: &str, key: &str) -> bool;
    /// `worker` started on work whose merge waits for the answer under `key`.
    fn ask(&self, conversation: &str, worker: &str, key: &str);
    /// `worker` waits for no such answer any more.
    fn unask(&self, conversation: &str, worker: &str);
    /// The workers of `conversation` whose work waits for an answer nobody gave yet, each with
    /// its key.
    fn unanswered(&self, conversation: &str) -> Vec<(String, String)>;
    /// The person's answer to the question under `key`: grill the work, or not.
    fn decide(&self, conversation: &str, key: &str, grill: bool);
    fn decision(&self, conversation: &str, key: &str) -> Option<bool>;
    /// Put `stuck` to the person, in place of an earlier one of the same worker.
    fn put(&self, conversation: &str, stuck: &crate::domain::grilling::Stuck);
    /// The work waiting for the person, by worker.
    fn waiting(&self, conversation: &str) -> Vec<crate::domain::grilling::Stuck>;
    /// What the person does with `worker`'s work.
    fn answer(&self, conversation: &str, worker: &str, answer: crate::domain::grilling::StuckAnswer);
    /// The person's answer for `worker`, taken: the question goes with it.
    fn take_answer(&self, conversation: &str, worker: &str) -> Option<crate::domain::grilling::StuckAnswer>;
    /// Take `worker`'s question away unanswered.
    fn withdraw(&self, conversation: &str, worker: &str);
    /// What a grilling came to, for the person to read.
    fn tell(&self, conversation: &str, news: &str);
    /// What was told since the last call, oldest first.
    fn take_news(&self, conversation: &str) -> Vec<String>;
    /// Auto mode skipped a call of a worker, for the person to read.
    fn skipped(&self, conversation: &str, skipped: &Skipped);
    /// What was skipped since the last call, oldest first.
    fn take_skipped(&self, conversation: &str) -> Vec<Skipped>;
}

/// The messages between the planner and the workers of one conversation. The delegate
/// server holds one per state directory; [`crate::infrastructure::worker_mailbox_file`]
/// keeps it in files. Every message sent is kept in a log the planner can read.
pub trait Mailbox: Send + Sync {
    /// Keep `message` for its recipient and in the log. Refuses what
    /// [`crate::domain::worker_mailbox::check`] refuses; `known` names the workers there are.
    fn send(&self, message: &crate::domain::worker_mailbox::Envelope, known: &[String]) -> Result<(), crate::domain::worker_mailbox::Refused>;
    /// Keep a message of a grilling: what a reviewer sends back and what the builder answers.
    /// The rounds bound them, so the caps on what agents send each other do not count them.
    fn post(&self, message: &crate::domain::worker_mailbox::Envelope);
    /// What was sent `to` since the last call, oldest first.
    fn take(&self, to: &str) -> Vec<crate::domain::worker_mailbox::Envelope>;
    /// Every message sent so far, oldest first, whoever it was for.
    fn log(&self) -> Vec<crate::domain::worker_mailbox::Envelope>;
}

/// The messaging tools the MCP server offers beside [`DelegateApi`]: `send_message`,
/// `read_messages` and `peers`. Each says who is asking (`me`: `planner` or a worker id).
pub trait MailboxApi: Send + Sync {
    fn send_message(&self, me: String, to: String, text: String) -> BoxFut<'_, Result<String, String>>;
    fn read_messages(&self, me: String) -> BoxFut<'_, Result<String, String>>;
    fn peers(&self, me: String) -> BoxFut<'_, Result<String, String>>;
}

/// What the MCP server calls. Implemented by [`Delegator`]; tests use a fake.
pub trait DelegateApi: Send + Sync {
    /// List usable provider/model options currently available for delegation.
    fn list_models(&self) -> BoxFut<'_, Result<String, String>>;
    /// Start a delegation in the background; its task id, or why delegation is unavailable.
    fn start(&self, req: DelegateRequest) -> BoxFut<'_, Result<String, String>>;
    /// Collect background tasks (`task_ids`, or all), waiting at most `timeout` when given.
    /// When `any` is true, returns as soon as at least one task finishes.
    fn wait(&self, task_ids: Option<Vec<String>>, timeout: Option<Duration>, any: bool) -> BoxFut<'_, Result<String, String>>;
    /// Collect the background tasks (`task_ids`, or all) that have ended, without waiting for
    /// the others: for a planner that Kael calls back once they have.
    fn collect(&self, task_ids: Option<Vec<String>>) -> BoxFut<'_, Result<String, String>>;
    /// One page of a worker's diff, a single file's when `file` is given, from character
    /// `offset`. What it shows in full counts as seen for `merge`.
    fn show_diff(&self, worker_id: String, file: Option<String>, offset: usize) -> BoxFut<'_, Result<String, String>>;
    /// One page of a finished worker's full report, from character `offset`.
    fn show_report(&self, worker_id: String, offset: usize) -> BoxFut<'_, Result<String, String>>;
    /// Apply the worker's diff (only `files` when given) to the main tree, refusing any
    /// file not shown in full; remove its worktree once nothing is left.
    fn merge(&self, worker_id: String, files: Option<Vec<String>>) -> BoxFut<'_, Result<String, String>>;
    /// Remove the worker's worktree without applying anything.
    fn discard(&self, worker_id: String) -> BoxFut<'_, Result<String, String>>;
    /// Take an auto-merged worker's changes back out of the main tree.
    fn undo(&self, worker_id: String) -> BoxFut<'_, Result<String, String>>;
    /// Stop one running background task: its worker and grilling end, nothing of it is kept.
    fn stop(&self, task_id: String) -> BoxFut<'_, Result<String, String>>;
}

/// Jev's judgment of a brief: the same single batched request routing uses.
pub type Judge = Box<dyn Fn(String) -> BoxFut<'static, Option<ProviderWant>> + Send + Sync>;

/// A [`Judge`] that asks `router` (`Router::provider_want`, one HTTP request).
pub fn router_judge(router: Arc<Router>) -> Judge {
    Box::new(move |brief| {
        let router = router.clone();
        Box::pin(async move { router.provider_want(&brief, "", None, false).await })
    })
}

/// How one test run ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CheckRun {
    Passed,
    /// It exited non-zero or was killed by a signal; the end of its output.
    Failed { output: String },
    /// It ran past the timeout and was killed.
    TimedOut { after: Duration },
    /// The delegation was cancelled while it ran; it was killed.
    Stopped,
    /// It could not be started at all.
    CouldNotStart { error: String },
}

/// Finds and runs a project's tests. Real: [`ProjectChecks`]; tests use a fake.
pub trait Checks: Send + Sync {
    /// The command that tests the project at `dir`, or `None` when there is none.
    fn test_command(&self, dir: &Path) -> Option<String>;
    /// Run `command` in `dir` until it ends, the timeout passes, or `stop()` says to give up.
    /// Blocks: the caller runs it off the async threads.
    fn run(&self, dir: &Path, command: &str, stop: &dyn Fn() -> bool) -> CheckRun;
}

/// Finds the cheap check of a project (a compile check, a fail-early test run), the one run
/// after a turn when verification is `auto`. Run it with [`Checks::run`].
pub trait QuickChecks: Send + Sync {
    /// The command, or `None` when the project at `dir` has no cheap check.
    fn quick_command(&self, dir: &Path) -> Option<String>;
}

/// Everything one log row needs.
pub struct AttemptLog<'a> {
    pub spec: &'static ModelSpec,
    pub id: &'a str,
    /// The part of the plan the worker carried.
    pub part: &'a str,
    pub task: TaskType,
    pub attempt: u32,
    pub read_only: bool,
    pub jev: &'a Value,
    pub result: &'a Result<TurnOutcome, TurnError>,
    pub wall_ms: u64,
    /// Unix ms when the backend turn began.
    pub started_ms: u64,
    pub files: &'a [String],
    pub tools: &'a [String],
    /// Where the work went (`Landing::tag`, or `Verdict::tag` before it lands); `None`
    /// for a failed attempt.
    pub landing: Option<&'static str>,
    /// A read-only worker that ran in the user's folder instead of a worktree.
    pub in_place: bool,
    /// The conversation whose planner asked for the worker.
    pub conversation: Option<&'a str>,
}

/// Where worker attempts are logged. Real: `delegation_log::JsonlLog`.
pub trait DelegationLog: Send + Sync {
    /// Append the row for one attempt to the log at `path`; `repo` is the repository the
    /// worker was cut from.
    fn append(&self, path: &str, planner: &str, repo: &Path, a: &AttemptLog);
    /// Write down in the record at `path` that `conversation` changed `files` (absolute) in
    /// the main tree just now (see [`kael_shared::application::claimed_changes`]), so another
    /// conversation's turn in the same folder does not count them as its own.
    fn claim(&self, _path: &Path, _conversation: &str, _files: &[std::path::PathBuf]) {}
}

/// What the privacy policy says about a brief.
pub struct Screen {
    /// Providers the brief may go to.
    pub permitted: Vec<ProviderId>,
    /// Why nothing may take it (used when `permitted` is empty).
    pub refusal: String,
    /// What Jev's judge may be sent (secrets blanked), or `None` when no cloud provider may
    /// have the brief, so Jev is not asked.
    pub judge_prompt: Option<String>,
}

/// The rules a worker's prompt and request answer to, as the planner's own turns do: the
/// privacy policy with its audit log, and the permission mode and trust of a worker's turn.
/// Real: built by the composition root.
pub trait WorkerPolicy: Send + Sync {
    /// Which providers may have `outgoing` (the worker prompt for `brief`).
    fn screen(&self, repo: &Path, outgoing: &str, brief: &str) -> Screen;
    /// Whether this model may be picked, in addition to privacy screening. `attempts`
    /// counts prior attempts in this delegation (zero for the first). Checked afresh at each
    /// pick. The default adds no model restrictions.
    fn admits(&self, _provider: ProviderId, _model: &str, _attempts: u32) -> bool {
        true
    }
    /// The prompt as it may leave for `provider`, secrets blanked; the audit log is told.
    fn outgoing(&self, prompt: &str, provider: ProviderId, model: &str, now_ms: u64) -> String;
    /// The request that runs a worker in `dir`: plan mode when `read_only`, and with
    /// [`Leave::All`] auto mode, in which every CLI that can asks Kael about its commands.
    fn request(&self, dir: &Path, model: &str, prompt: String, read_only: bool, leave: Leave) -> TurnRequest;
    /// Who answers the tool calls a worker's CLI asks Kael about, for a worker in `dir`.
    /// The rule; while the person watches the worker in Kael, what it refuses is put to them
    /// instead (see [`Pilot`]), but not with [`Leave::All`]: then its own answer stands, and
    /// `on_skip` hears of each call it refuses. `leave` is asked at each call, since the person may
    /// change the mode meanwhile, and `repo` is their own folder, where a worker never writes.
    fn approver(&self, dir: &Path, read_only: bool, repo: &Path, leave: LeaveNow, on_skip: OnSkip) -> Arc<dyn Approver>;
}

/// Hears of each call that auto mode skipped, as it is refused.
pub type OnSkip = Arc<dyn Fn(Skipped) + Send + Sync>;

/// How far a worker may go at this moment.
pub type LeaveNow = Arc<dyn Fn() -> Leave + Send + Sync>;

/// Reads everything recovery needs from disk in one blocking step.
pub type Scanner = Arc<dyn Fn(&dyn Records, &dyn Liveness, &Path) -> Scan + Send + Sync>;

/// The adapters a delegator cannot build itself (they live in outer layers or other
/// contexts); the composition root passes them to `Delegator::new`.
pub struct Adapters {
    pub liveness: Arc<dyn Liveness>,
    pub checks: Arc<dyn Checks>,
    pub backend_factory: BackendFactory,
    pub idle_timeout: Duration,
    pub log: Arc<dyn DelegationLog>,
    pub scan: Scanner,
    pub policy: Arc<dyn WorkerPolicy>,
    /// Unix time in milliseconds.
    pub now: Box<dyn Fn() -> u64 + Send + Sync>,
}

/// How one `kael party` chat inspects and orchestrates the other chats on the board.
/// Implemented by `PartyHost` in `kael-turn` so `kael-orchestration` never depends on it.
pub trait PartyControl: Send + Sync {
    /// List all party tasks (key, title, group, status, folder, summary, open question, workers)
    /// and recurring schedules.
    fn list(&self) -> BoxFut<'_, Result<String, String>>;
    /// Read a task's status, plan todos, open question, active workers, and recent transcript.
    fn read(&self, task: String, limit: usize) -> BoxFut<'_, Result<String, String>>;
    /// Start a new background party chat in `dir` (default: caller's folder) inheriting the
    /// caller's permission mode.
    fn start(&self, prompt: String, dir: Option<String>, title: Option<String>) -> BoxFut<'_, Result<String, String>>;
    /// Queue a follow-up message onto another party chat (reopening it if resolved).
    fn send(&self, task: String, text: String) -> BoxFut<'_, Result<String, String>>;
    /// Wait until the named tasks (or all other running tasks when `None`) finish their turn
    /// or reach `waiting for you` / `failed` / `stopped`, up to `timeout`.
    fn wait(&self, tasks: Option<Vec<String>>, timeout: Option<Duration>, any: bool) -> BoxFut<'_, Result<String, String>>;
    /// Stop a running turn in another party chat.
    fn stop(&self, task: String) -> BoxFut<'_, Result<String, String>>;
    /// Mark another party chat resolved (stopping its running turn and withdrawing open questions).
    fn resolve(&self, task: String) -> BoxFut<'_, Result<String, String>>;
}
