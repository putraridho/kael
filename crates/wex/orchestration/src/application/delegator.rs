//! The worker side of cross-provider orchestration: a planner model calls a
//! `delegate` tool with a brief, and a cheaper WORKER model, possibly from another
//! provider, does that piece in its own git worktree. The planner then reviews the
//! returned diff and decides what to merge.
//!
//! **Jev makes every model decision.** Nothing here takes a model from the caller: the
//! tool has no model parameter and [`DelegateRequest`] has no model field, so anything a
//! planner says about models cannot reach this code. Code only
//! 1. filters to the models that are really usable (logged in, not cooling down, billing
//!    allowed: [`kael_providers::application::provider_registry::Runtime`], [`kael_catalog::domain::model_table::Usable`]),
//! 2. applies hard safety rules ([`pick_worker`]: never Top tier, never Fable/Astra/
//!    Carbon, security work never to DeepSeek, Grok or OpenCode Go, code-writing work never below
//!    Everyday), and
//! 3. maps Jev's judgment of the brief (its task type, via the catalog's chains) to the
//!    first model that passes.
//!
//! A worktree starts from a commit of the main tree as it is when the piece is delegated
//! (uncommitted edits and untracked files included), so a worker sees the work in progress,
//! and its diff, taken against that commit, holds only its own changes.
//!
//! Layout: [`pick_worker`] and the text helpers are pure; [`Worktrees`] is the only git
//! door ([`GitWorktrees`] real, tests fake it); [`Delegator`] sequences judge, pick,
//! worktree, run, retry, log; [`DelegateApi`] is what the MCP server sees.
//!
//! **Where a worker runs and how its work lands** ([`Landing`]). A read-only worker runs in
//! the user's own folder in plan mode, when its provider enforces plan mode
//! ([`plan_mode_enforced`]), and returns only a report; on a provider that does not, it runs
//! in a worktree that is thrown away after. An editing worker gets its own worktree; when it
//! finishes, jev runs the project's tests there ([`crate::infrastructure::worker_check`]) and, if they pass and
//! the changes apply cleanly, merges them itself: the planner gets the report and the file
//! list, not the diff, and `undo` takes them back out. When there is no test command, the
//! tests fail, the patch conflicts, or the planner asked to review, it falls back to review.
//!
//! **Delegations run in the background.** [`Delegator::start`] returns a task id at once and
//! runs the worker (and its tests) on its own task; [`Delegator::wait`] collects it and only
//! then lands it ([`Delegator::settle`]), so nothing reaches the main tree while the planner
//! may be editing it. [`Delegator::delegate`] does both in one blocking call.
//!
//! **In review, the planner merges only what it saw.** The delegate result lists every changed file
//! with its +/- counts and carries whole-file diffs up to a size budget; `show_diff` pages
//! the rest. The registry records which files were shown in full and `merge` refuses any
//! other. The registry is saved to `<state>/workers` so a restarted server still knows
//! its workers, and [`Delegator::recover`] removes abandoned checkouts. Git calls and
//! record IO are blocking, so the delegator runs them on the blocking pool
//! ([`Delegator::off_thread`]) and never under the registry lock.
//!
//! **Servers share the state directory.** Every record carries its owner (pid plus process
//! start time, [`Liveness`]); `recover` never touches a record whose owner is alive, and
//! adopts or ages out only a dead server's. Worker ids carry a per-server tag, so two
//! servers never produce the same id. A delegation dropped mid-flight (a blocking call
//! cancelled, or a background task dropped when the server shuts down) removes its
//! placeholder, record and worktree ([`Reservation`]). A path read from a record is
//! deleted only if it proves to be inside the worktrees root ([`checked_inside`]).

mod attempt;
mod background;
mod grill;
pub use background::TaskCounts;
mod land;
mod mailbox;
pub use mailbox::McpWriter;
mod outcome;
mod piloted;
mod recover;
mod reservation;
mod review;
mod run;
mod skips;
mod steps;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use anyhow::{anyhow, Result};

use kael_backend::{BackendFactory, ProviderId};
use kael_catalog::domain::model_table::ModelSpec;
use kael_checks::domain::diff_slop::{added_free_fn_names, format_findings, scan_duplicate_helpers, scan_unified_diff, DiffScope, SlopFinding};
use crate::domain::brief_signals::BriefSignals;
use crate::domain::delegation::{DelegateRequest, ReviewReason};
use crate::domain::grilling::{GrillMode, DEFAULT_GRILL_POOL, MAX_GRILL_REVIEWERS};
use crate::domain::worker::{Owner, Saved, Worker};
use crate::domain::worker_part::Part;
use crate::domain::worker_pick::{available_models, pick_worker, render_available_models, NoWorker, WorkerView};
use kael_providers::application::provider_registry::Runtime;

use super::ports::{Adapters, BoxFut, Checks, DelegateApi, DelegationLog, GrillDesk, Judge, Liveness, Mailbox, Pilot, Records, Scanner, StepBoard, WorkerPolicy, Worktrees};
use background::Task;

type Clock = Box<dyn Fn() -> u64 + Send + Sync>;

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn unknown_worker(id: &str) -> String {
    format!("unknown worker id `{id}` (already merged or discarded?)")
}

/// A tag unique to one [`Delegator`]: the pid and the nanosecond clock tell servers apart
/// (ids are also record file names in a state directory servers share), the instance
/// count tells apart two made in one process at the same instant. Short and filename-safe.
fn run_tag(pid: u32, nanos: u128, instance: u64) -> String {
    format!("{pid:x}_{:x}_{instance:x}", nanos & 0xFF_FFFF_FFFF)
}

pub struct Delegator {
    runtime: Mutex<Runtime>,
    judge: Judge,
    worktrees: Arc<dyn Worktrees>,
    backend_factory: BackendFactory,
    /// The registry. Never held across IO or an await.
    live: Mutex<HashMap<String, Worker>>,
    records: Option<Arc<dyn Records>>,
    /// The person's line to each running worker from Kael; `None` runs workers alone.
    pilot: Option<Arc<dyn Pilot>>,
    /// How long a worker's question to the person stands once nobody watches it.
    pilot_grace: Duration,
    /// How long the person is quiet before held messages restart a worker ([`piloted::QUIET`]).
    pilot_quiet: Duration,
    /// The plan beside the chat, whose steps workers carry out; `None` when there is none.
    steps: Option<Arc<dyn StepBoard>>,
    /// The messages between the planner and the workers; `None` gives workers no messaging.
    mailbox: Option<Arc<dyn Mailbox>>,
    /// Where the person is asked about grilling and told what it came to; without one nobody can
    /// be asked, so the planner reviews what would wait for them.
    desk: Option<Arc<dyn GrillDesk>>,
    /// Whether the workers started from now on are grilled: the latest planner's turn says.
    grill: Mutex<GrillMode>,
    /// How many workers wait for the person's answer now.
    held: std::sync::atomic::AtomicUsize,
    /// Shared M-to-N reviewer pool bounding concurrent grill reviewers across all workers.
    grill_pool: Arc<tokio::sync::Semaphore>,
    grill_pool_limit: usize,
    /// Optional explicit reviewer count override (`0` = adaptive by diff size/risk).
    grill_reviewers: Arc<std::sync::atomic::AtomicUsize>,
    /// The server and config directory a worker's messaging tools are attached from.
    worker_mcp: Option<mailbox::WorkerMcp>,
    /// How the config file of that server is written.
    mcp_writer: Option<McpWriter>,
    /// Messages for the planner that `wait` counted, kept until `read_messages` hands them over.
    planner_inbox: Mutex<Vec<crate::domain::worker_mailbox::Envelope>>,
    /// One record write at a time. Each takes a fresh snapshot of the registry when its turn
    /// comes, so the file always ends up as the registry is, whatever the order of writers.
    gate: Arc<tokio::sync::Mutex<()>>,
    liveness: Arc<dyn Liveness>,
    /// This server, stamped on every record it writes.
    owner: Owner,
    /// The conversation this server plans for, stamped on every record it writes.
    conversation: Option<String>,
    counter: AtomicU64,
    /// Held while a worker's number is taken, so two workers started at once never share one.
    numbering: Mutex<()>,
    /// Makes worker ids unique across servers that share a state directory.
    run_tag: String,
    now: Clock,
    idle_timeout: Duration,
    log_path: Option<String>,
    /// The record of which conversation changed which files; `None` writes nothing there.
    claims_path: Option<std::path::PathBuf>,
    /// The planner's `provider:model` and the models no worker may use (what the person
    /// ruled out for the planner's turn): the latest planner's, since a host that outlives
    /// planners serves the next turn's planner too ([`Delegator::replan`]).
    planner: Mutex<String>,
    avoided: Mutex<HashSet<(ProviderId, String)>>,
    /// What the latest planner's message asked not to use, in routing's words.
    asked: Mutex<Vec<String>>,
    /// The privacy policy (and audit log) briefs answer to, as the planner's own turns do,
    /// and the permission mode a worker's turn runs under.
    policy: Arc<dyn WorkerPolicy>,
    log: Arc<dyn DelegationLog>,
    scan: Scanner,
    /// Runs a finished worker's tests before its work may merge on its own.
    checks: Arc<dyn Checks>,
    /// One worker test suite at a time: test runners already parallelize across CPU cores, so
    /// overlapping suites across parallel worktrees multiply RAM and thrash the machine.
    verify_gate: Arc<tokio::sync::Semaphore>,
    /// Work whose tests pass merges without the planner's review (`JEV_AUTO_MERGE=0` turns it off).
    auto_merge: bool,
    /// One change to the main tree at a time: applies and undos share its index and the
    /// snapshot a failed apply restores, so two at once could undo each other's rollback.
    main_tree: tokio::sync::Mutex<()>,
    /// What each auto-merged worker applied, so `undo` can take exactly that back out.
    /// Kept for this server's life only.
    merged: Arc<Mutex<HashMap<String, Applied>>>,
    /// Top-level helper function names added by merged workers per repository, for catching
    /// cross-worker duplicate helpers.
    merged_helpers: Mutex<HashMap<PathBuf, BTreeSet<String>>>,
    /// Full reports of finished workers in this server, backed by `<state>/workers/reports`
    /// when a store is attached.
    reports: Mutex<HashMap<String, String>>,
    /// Delegations started in the background and not yet collected by `wait`, by number.
    tasks: Mutex<BTreeMap<u64, Task>>,
    next_task: AtomicU64,
    /// One note of the tasks at a time, each a fresh count, so the file ends up as they are.
    noting: Mutex<()>,
}

/// An auto-merge, as `undo` needs it.
#[derive(Debug, Clone)]
struct Applied {
    patch: String,
    files: Vec<String>,
}

impl Delegator {
    /// The given adapters (clock and idle timeout included); no log, unknown planner, workers not saved.
    pub fn new(runtime: Runtime, judge: Judge, worktrees: Box<dyn Worktrees>, adapters: Adapters) -> Self {
        static INSTANCES: AtomicU64 = AtomicU64::new(0);
        let Adapters { liveness, checks, backend_factory, idle_timeout, log, scan, policy, now } = adapters;
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        Self {
            runtime: Mutex::new(runtime),
            judge,
            worktrees: Arc::from(worktrees),
            backend_factory,
            live: Mutex::new(HashMap::new()),
            records: None,
            pilot: None,
            pilot_grace: piloted::UNWATCHED_GRACE,
            pilot_quiet: piloted::QUIET,
            steps: None,
            mailbox: None,
            desk: None,
            grill: Mutex::default(),
            held: std::sync::atomic::AtomicUsize::new(0),
            grill_pool: Arc::new(tokio::sync::Semaphore::new(DEFAULT_GRILL_POOL)),
            grill_pool_limit: DEFAULT_GRILL_POOL,
            grill_reviewers: Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            worker_mcp: None,
            mcp_writer: None,
            planner_inbox: Mutex::new(Vec::new()),
            gate: Arc::new(tokio::sync::Mutex::new(())),
            owner: liveness.me(),
            conversation: None,
            liveness,
            counter: AtomicU64::new(1),
            numbering: Mutex::new(()),
            run_tag: run_tag(std::process::id(), nanos, INSTANCES.fetch_add(1, Ordering::SeqCst)),
            now,
            idle_timeout,
            log_path: None,
            claims_path: None,
            planner: Mutex::default(),
            avoided: Mutex::default(),
            asked: Mutex::default(),
            policy,
            log,
            scan,
            checks,
            verify_gate: Arc::new(tokio::sync::Semaphore::new(1)),
            auto_merge: true,
            main_tree: tokio::sync::Mutex::new(()),
            merged: Arc::default(),
            merged_helpers: Mutex::default(),
            reports: Mutex::default(),
            tasks: Mutex::new(BTreeMap::new()),
            next_task: AtomicU64::new(1),
            noting: Mutex::new(()),
        }
    }

    /// Runs the deterministic diff slop scan plus cross-worker duplicate helper detection for `repo`.
    pub(super) fn check_slop(&self, repo: &Path, patch: &str, scope: &DiffScope) -> Vec<SlopFinding> {
        let mut findings = scan_unified_diff(patch, scope);
        if let Some(existing) = lock(&self.merged_helpers).get(repo) {
            findings.extend(scan_duplicate_helpers(patch, existing));
        }
        findings
    }

    /// Returns `ReviewReason::SlopCheck` when `check_slop` flags `patch`.
    pub(super) fn slop_block(&self, repo: &Path, patch: &str, scope: &DiffScope) -> Option<ReviewReason> {
        let findings = self.check_slop(repo, patch, scope);
        (!findings.is_empty()).then(|| ReviewReason::SlopCheck(format_findings(&findings)))
    }

    /// Records newly added top-level helper function names from a merged patch for `repo`.
    pub(super) fn record_merged_helpers(&self, repo: &Path, patch: &str) {
        let names = added_free_fn_names(patch);
        if !names.is_empty() {
            lock(&self.merged_helpers)
                .entry(repo.to_path_buf())
                .or_default()
                .extend(names.into_iter().map(|(_, _, name)| name));
        }
    }

    /// Checks whether any currently running worker in the same repo already owns one of `files`.
    pub(super) fn overlapping_live_worker(&self, files: &[String]) -> Option<(String, String)> {
        let repo = self.worktrees.repo();
        let wanted: BTreeSet<&str> = files.iter().map(|f| f.trim_start_matches("./")).filter(|f| !f.is_empty()).collect();
        if wanted.is_empty() {
            return None;
        }
        lock(&self.live).iter().find_map(|(id, w)| {
            (w.running && w.repo == repo).then(|| {
                w.hinted
                    .iter()
                    .map(|f| f.trim_start_matches("./"))
                    .find(|f| wanted.contains(f))
                    .map(|f| (id.clone(), f.to_string()))
            })?
        })
    }

    /// Bounds total concurrent grill reviewers across all workers (M-to-N pool).
    pub fn with_grill_pool(mut self, limit: usize) -> Self {
        let cap = limit.clamp(1, MAX_GRILL_REVIEWERS);
        self.grill_pool_limit = cap;
        self.grill_pool = Arc::new(tokio::sync::Semaphore::new(cap));
        self
    }

    /// Sets or clears an explicit reviewer count override for grilling (`None` = adaptive).
    pub fn set_grill_reviewers(&self, count: Option<usize>) {
        let value = count.map_or(0, |n| n.clamp(1, self.grill_pool_limit.min(MAX_GRILL_REVIEWERS)));
        self.grill_reviewers.store(value, Ordering::Relaxed);
    }

    /// How a finished worker's tests are found and run.
    pub fn with_checks(mut self, checks: Box<dyn Checks>) -> Self {
        self.checks = Arc::from(checks);
        self
    }

    /// Share a verification gate across delegators (for example, every conversation in the
    /// delegate daemon) so heavy test suites do not overlap across conversations either.
    pub fn with_verify_gate(mut self, gate: Arc<tokio::sync::Semaphore>) -> Self {
        self.verify_gate = gate;
        self
    }

    /// `false` sends every editing worker's diff to the planner for review.
    pub fn with_auto_merge(mut self, on: bool) -> Self {
        self.auto_merge = on;
        self
    }

    pub fn with_backend_factory(mut self, f: BackendFactory) -> Self {
        self.backend_factory = f;
        self
    }

    pub fn with_clock(mut self, f: Clock) -> Self {
        self.now = f;
        self
    }

    pub fn with_idle_timeout(mut self, d: Duration) -> Self {
        self.idle_timeout = d;
        self
    }

    /// Append one row per worker attempt to this file (`orchestration.jsonl`).
    pub fn with_log(mut self, path: Option<String>) -> Self {
        self.log_path = path;
        self
    }

    /// Write down the files this conversation's workers land in the main tree in the
    /// record at `path` (see [`DelegationLog::claim`]).
    pub fn with_claims(mut self, path: Option<std::path::PathBuf>) -> Self {
        self.claims_path = path;
        self
    }

    /// Write down that this conversation changed `files` (relative to the main tree).
    fn claim(&self, files: &[String]) {
        let (Some(path), Some(conversation)) = (&self.claims_path, &self.conversation) else { return };
        let repo = self.worktrees.repo();
        let files: Vec<std::path::PathBuf> = files.iter().map(|f| repo.join(f)).collect();
        self.log.claim(path, conversation, &files);
    }

    /// Models no worker may use: what the person ruled out for the planner's turn.
    pub fn with_avoided(self, avoided: HashSet<(ProviderId, String)>) -> Self {
        *lock(&self.avoided) = avoided;
        self
    }

    /// The planner's `provider:model`, for the log.
    pub fn with_planner(self, planner: String) -> Self {
        *lock(&self.planner) = planner;
        self
    }

    /// A new planner of the same conversation took over (its next turn): log under its name
    /// and keep its workers off the models it rules out; `grill` says whether they are grilled.
    /// Workers already running keep theirs.
    pub fn replan(&self, planner: String, avoided: HashSet<(ProviderId, String)>, asked: Vec<String>, grill: GrillMode) {
        *lock(&self.planner) = planner;
        *lock(&self.asked) = asked;
        *lock(&self.grill) = grill;
        *lock(&self.avoided) = avoided;
    }

    /// The conversation this server plans for: its workers carry it, and only its own
    /// workers are adopted at startup.
    pub fn with_session(mut self, conversation: Option<String>) -> Self {
        self.conversation = conversation;
        self
    }

    /// Keep the worker registry in these records (the composition root passes the
    /// `<state_dir>/workers` store), so a restarted server still knows its unmerged
    /// workers. Call [`Delegator::recover`] after.
    pub fn with_records(mut self, records: Arc<dyn Records>) -> Self {
        self.records = Some(records);
        self
    }

    /// Let the person steer, stop and restart running workers from Kael, and answer the
    /// tool calls a worker's rules would refuse while they watch it.
    pub fn with_pilot(mut self, pilot: Arc<dyn Pilot>) -> Self {
        self.pilot = Some(pilot);
        self
    }

    /// Ask the person about grilling, and tell them what each came to, through `desk`.
    pub fn with_desk(mut self, desk: Arc<dyn GrillDesk>) -> Self {
        self.desk = Some(desk);
        self
    }

    /// Whether workers are grilled before their work merges ([`Delegator::replan`] changes it).
    pub fn with_grill(self, grill: GrillMode) -> Self {
        *lock(&self.grill) = grill;
        self
    }

    /// `req` as this planner's turn runs it: whether it is grilled is Kael's say, fixed when it
    /// is started.
    fn planned(&self, req: DelegateRequest) -> DelegateRequest {
        DelegateRequest { grill: lock(&self.grill).clone(), ..req }
    }

    /// Who is running, for stamping records and for telling live servers from dead ones.
    #[cfg(test)]
    fn with_liveness(mut self, liveness: Arc<dyn Liveness>) -> Self {
        self.owner = liveness.me();
        self.liveness = liveness;
        self
    }

    /// A new worker's id. Its number carries on from the conversation's earlier workers,
    /// whichever server made them, so its short name (`w3`) is its own in the conversation.
    fn next_id(&self) -> String {
        let _one_at_a_time = lock(&self.numbering);
        let local = self.counter.load(Ordering::SeqCst);
        let n = match (&self.records, &self.conversation) {
            (Some(records), Some(conversation)) => records.take_number(conversation, local),
            _ => local,
        };
        self.counter.store(n.max(local) + 1, Ordering::SeqCst);
        format!("w{}-{n}", self.run_tag)
    }

    /// The ONE place blocking work leaves the async threads: `f` runs on the blocking pool,
    /// so slow disk and git work of parallel workers overlaps instead of queueing up.
    async fn off_thread<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Result<T> {
        tokio::task::spawn_blocking(f).await.map_err(|e| anyhow!("blocking task failed: {e}"))
    }

    /// Git work, through [`Worktrees`], via [`Delegator::off_thread`].
    async fn blocking<T: Send + 'static>(&self, f: impl FnOnce(&dyn Worktrees) -> Result<T> + Send + 'static) -> Result<T> {
        let worktrees = self.worktrees.clone();
        Self::off_thread(move || f(&*worktrees)).await?
    }


    /// Write the worker's record as the registry now has it: saved when it has a worktree,
    /// removed when it is gone, nothing while it is only a reserved slot. The registry
    /// lock is held just to copy the entry; the IO runs on the blocking pool, in turn.
    async fn persist(&self, id: &str) {
        let Some(records) = self.records.clone() else { return };
        let _turn = self.gate.lock().await;
        let id = id.to_string();
        let snapshot = lock(&self.live).get(&id).map(|w| Saved::of(&id, w, &self.owner, self.conversation.as_deref()));
        let _ = Self::off_thread(move || match snapshot {
            Some(Some(saved)) => records.save(&saved),
            Some(None) => {}
            None => records.remove(&id),
        })
        .await;
    }

    /// Change a worker's entry and save it. `None` when the id is unknown.
    async fn update<R: Send>(&self, id: &str, f: impl FnOnce(&mut Worker) -> R) -> Option<R> {
        let r = f(lock(&self.live).get_mut(id)?);
        self.persist(id).await;
        Some(r)
    }

    fn lookup(&self, id: &str) -> Result<Worker, String> {
        lock(&self.live).get(id).cloned().ok_or_else(|| unknown_worker(id))
    }

    /// Persist a finished worker's full report in memory and, when a record store is attached,
    /// under `<state>/workers/reports/<worker_id>.md`.
    pub(super) async fn save_report(&self, id: &str, text: &str) {
        lock(&self.reports).insert(id.to_string(), text.to_string());
        let Some(records) = self.records.clone() else { return };
        let (id, text) = (id.to_string(), text.to_string());
        let _ = Self::off_thread(move || records.save_report(&id, &text)).await;
    }

    /// Forget a worker (and its saved record), returning its entry.
    async fn take(&self, id: &str) -> Option<Worker> {
        let w = lock(&self.live).remove(id)?;
        self.persist(id).await;
        Some(w)
    }

    /// Pick a worker for a brief AND claim its slot under one lock, so parallel delegations
    /// see each other and fan out. Lock order is runtime, then the registry.
    fn reserve(
        &self,
        signals: &BriefSignals,
        excluded: &HashSet<(ProviderId, String)>,
        brief_len: usize,
        id: &str,
        attempts: u32,
        part: &Part,
    ) -> Result<&'static ModelSpec, NoWorker> {
        let avoided = lock(&self.avoided).clone();
        let mut runtime = lock(&self.runtime);
        let mut live = lock(&self.live);
        let spec = {
            let usable = runtime.usable((self.now)()).without(excluded).without(&avoided).filter(|p, m| self.policy.admits(p, m, attempts));
            let running = |p: ProviderId| live.values().filter(|w| w.running && w.provider == p).count();
            let utilization = |p: ProviderId| runtime.plan_utilization(p);
            pick_worker(
                signals,
                &WorkerView {
                    usable: &usable,
                    allow: &runtime.allow,
                    overrides: &runtime.overrides,
                    plan_utilization: &utilization,
                    live: &running,
                    context_tokens: (brief_len / 4) as u64,
                },
            )?
        };
        runtime.begin_attempt(spec.provider, (self.now)());
        live.insert(id.to_string(), Worker::reserved(spec, self.worktrees.repo(), (self.now)(), part.clone()));
        Ok(spec)
    }

    /// List the models currently usable for delegation (ready, not cooling down, plan not spent,
    /// not avoided, billing allowed). Lock order is runtime, then the registry.
    pub fn list_models(&self) -> String {
        let avoided = lock(&self.avoided).clone();
        let runtime = lock(&self.runtime);
        let live = lock(&self.live);
        let usable = runtime.usable((self.now)()).without(&avoided).filter(|p, m| self.policy.admits(p, m, 0));
        let running = |p: ProviderId| live.values().filter(|w| w.running && w.provider == p).count();
        let utilization = |p: ProviderId| runtime.plan_utilization(p);
        let list = available_models(&WorkerView {
            usable: &usable,
            allow: &runtime.allow,
            overrides: &runtime.overrides,
            plan_utilization: &utilization,
            live: &running,
            context_tokens: 0,
        });
        render_available_models(&list)
    }

    /// Remove a worker's worktree and forget it. A failed removal is reported but the
    /// worker is forgotten anyway: a worktree that cannot be removed is a leftover to
    /// clean by hand (`git worktree prune`), not a reason to keep tracking it.
    async fn forget(&self, id: &str) -> Result<(), String> {
        let worker = self.take(id).await.ok_or_else(|| unknown_worker(id))?;
        let Some(path) = worker.path else { return Ok(()) };
        let shown = path.clone();
        self.blocking(move |w| w.remove(&path)).await.map_err(|e| format!("worker {id} forgotten, but its worktree {} was not removed: {e}", shown.display()))
    }
}

impl DelegateApi for Arc<Delegator> {
    fn list_models(&self) -> BoxFut<'_, Result<String, String>> {
        Box::pin(async move { Ok(Delegator::list_models(self)) })
    }

    fn start(&self, req: DelegateRequest) -> BoxFut<'_, Result<String, String>> {
        Box::pin(async move { Ok(Delegator::start(self, req)) })
    }

    fn wait(&self, task_ids: Option<Vec<String>>, timeout: Option<Duration>, any: bool) -> BoxFut<'_, Result<String, String>> {
        Box::pin(async move { Delegator::wait(self, task_ids, timeout, any).await })
    }

    fn collect(&self, task_ids: Option<Vec<String>>) -> BoxFut<'_, Result<String, String>> {
        Box::pin(async move { Delegator::collect_ended(self, task_ids).await })
    }

    fn show_diff(&self, worker_id: String, file: Option<String>, offset: usize) -> BoxFut<'_, Result<String, String>> {
        Box::pin(async move { Delegator::show_diff(self, &worker_id, file.as_deref(), offset).await })
    }

    fn show_report(&self, worker_id: String, offset: usize) -> BoxFut<'_, Result<String, String>> {
        Box::pin(async move { Delegator::show_report(self, &worker_id, offset).await })
    }

    fn merge(&self, worker_id: String, files: Option<Vec<String>>) -> BoxFut<'_, Result<String, String>> {
        Box::pin(async move { Delegator::merge(self, &worker_id, files).await })
    }

    fn discard(&self, worker_id: String) -> BoxFut<'_, Result<String, String>> {
        Box::pin(async move { Delegator::discard(self, &worker_id).await })
    }

    fn undo(&self, worker_id: String) -> BoxFut<'_, Result<String, String>> {
        Box::pin(async move { Delegator::undo(self, &worker_id).await })
    }

    fn stop(&self, task_id: String) -> BoxFut<'_, Result<String, String>> {
        Box::pin(async move { Delegator::stop(self, &task_id) })
    }
}
