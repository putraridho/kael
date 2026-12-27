//! Delegations that run in the background: `start` returns a task id at once, `wait` collects.

use std::collections::{BTreeSet, HashSet};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::outcome::Finished;
use super::{lock, Delegator};
use crate::domain::delegation::{DelegateRequest, DelegateResult};
use crate::domain::grilling::GrillMode;
use crate::domain::open_tasks::OpenTasks;
use crate::domain::worker::Saved;

/// What [`Delegator::wait`] says when nothing is left to collect.
const NOTHING_TO_WAIT_FOR: &str = "no delegated tasks to wait for: every task has been collected";

/// The same for a planner that was called back, whose tasks may be gone with their server.
const NOTHING_LEFT: &str = "every task has been collected, and no finished worker's changes wait to be merged: what was handed out is merged, was \
discarded, or was lost with its background process. Look at the working tree to see which, tell the user, and do a piece again only if it is missing \
there and the request still needs it";

/// The same when finished work is there that this server cannot reach.
const KEPT_ELSEWHERE: &str = "finished work of this conversation is kept, not merged, by another background process of Kael that is still busy with it. \
Do not do that work again: tell the user that it is safe and to ask for it again in a few minutes";

/// What a planner that waits is told to do about the tasks that still run.
const WAIT_AGAIN: &str = "Call wait again to collect them.";
/// The same for one that Kael calls back.
const END_YOUR_TURN: &str = "Do not wait for them: tell the user in a line what is running, then end your turn. Kael starts your next turn \
once every task has ended, and you collect the results then.";

/// How often a running task looks whether the person stopped it.
const STOP_LOOK: Duration = Duration::from_millis(300);
/// How much of the idle timeout a `wait` without a limit lasts.
const WAIT_SHARE: f64 = 2.0 / 3.0;

/// Resolves when all of `tasks` ended, or one of them when `any`. A task whose sender is gone
/// has ended too.
async fn ended(tasks: Vec<tokio::sync::watch::Receiver<bool>>, any: bool) {
    let mut waiting = tokio::task::JoinSet::new();
    for mut rx in tasks {
        waiting.spawn(async move {
            let _ = rx.wait_for(|done| *done).await;
        });
    }
    while waiting.join_next().await.is_some() {
        if any {
            return;
        }
    }
}

/// A delegation running in the background ([`Delegator::start`]).
pub(super) struct Task {
    pub(super) started_ms: u64,
    /// Turns `true` once `outcome` is set. A sender dropped before that means the task died.
    pub(super) done: tokio::sync::watch::Receiver<bool>,
    pub(super) outcome: Arc<Mutex<Option<Finished>>>,
    /// Ends the run early, which takes its worktree with it.
    pub(super) run: tokio::task::AbortHandle,
    /// What the message it is for asked not to use ([`OpenTasks::asked`]).
    pub(super) asked: Vec<String>,
    /// Whether it is grilled ([`OpenTasks::grill`]).
    pub(super) grill: GrillMode,
}

impl Task {
    pub(super) fn ended(&self) -> bool {
        *self.done.borrow() || self.done.has_changed().is_err()
    }

    /// The outcome of an ended task; a task that died without one is a failure.
    pub(super) fn into_finished(self) -> Finished {
        lock(&self.outcome).take().unwrap_or_else(|| Finished::done(DelegateResult::failed("the delegated task stopped unexpectedly".into(), vec![])))
    }
}

/// Background tasks by state ([`Delegator::task_counts`]).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TaskCounts {
    pub running: usize,
    /// Ended, and not yet collected by a `wait`.
    pub uncollected: usize,
}

/// What `wait` found for one task it was asked about.
pub(super) enum Collected {
    Ended(Task),
    Running { started_ms: u64 },
    /// Another `wait` collected it meanwhile.
    Gone,
}

pub(super) fn task_id(n: u64) -> String {
    format!("t{n}")
}

pub(super) fn task_number(id: &str) -> Option<u64> {
    id.strip_prefix('t')?.parse().ok()
}

impl Delegator {
    /// Start a delegation in the background and return its task id at once, so the planner
    /// keeps working meanwhile. The worker runs and is tested; nothing lands in the main tree
    /// until [`Delegator::wait`] collects it.
    pub fn start(self: &Arc<Self>, req: DelegateRequest) -> String {
        self.stop_if_asked();
        let asked = lock(&self.asked).clone();
        let req = DelegateRequest { avoid: lock(&self.avoided).clone(), asked: asked.clone(), ..req };
        let n = self.next_task.fetch_add(1, Ordering::SeqCst);
        let (tx, done) = tokio::sync::watch::channel(false);
        let outcome = Arc::new(Mutex::new(None));
        let me = Arc::clone(self);
        let req = self.planned(req);
        let grill = req.grill.clone();
        let left = outcome.clone();
        let mut tasks = lock(&self.tasks);
        let run = tokio::spawn(async move {
            let finished = tokio::select! {
                finished = me.run(req) => finished,
                () = me.look_for_stop() => return,
            };
            *lock(&left) = Some(finished);
            let _ = tx.send(true);
            me.note_tasks();
        });
        tasks.insert(n, Task { started_ms: (self.now)(), done, outcome, run: run.abort_handle(), asked, grill });
        drop(tasks);
        self.note_tasks();
        task_id(n)
    }

    /// Ends once the person asked for everything to stop, which it then did.
    async fn look_for_stop(&self) {
        loop {
            tokio::time::sleep(STOP_LOOK).await;
            if self.stop_if_asked() {
                return;
            }
        }
    }

    /// Stop every task when the person asked for it ([`crate::application::ports::Records::take_stop`]):
    /// a running one ends and nothing of it is kept, and one that ended is not collected any
    /// more, though its worker still takes a `merge` or a `discard`.
    fn stop_if_asked(&self) -> bool {
        let asked = matches!((&self.records, &self.conversation), (Some(records), Some(conversation)) if records.take_stop(conversation));
        if asked {
            for task in std::mem::take(&mut *lock(&self.tasks)).into_values() {
                task.run.abort();
            }
            self.note_tasks();
        }
        asked
    }

    /// Stop one running task (`id`, as `delegate` returned it): its worker and grilling end and
    /// its worktree goes with them, so the piece can be handed out again. A task that ended is
    /// left for `wait` to collect.
    pub fn stop(&self, id: &str) -> Result<String, String> {
        let n = task_number(id).ok_or_else(|| format!("`{id}` is not a task id: pass one `delegate` returned, such as t3"))?;
        let task = {
            let mut tasks = lock(&self.tasks);
            match tasks.get(&n) {
                None => return Err(format!("unknown task `{id}` (already collected or stopped?)")),
                Some(t) if t.ended() => return Err(format!("task {id} has ended: collect it with wait, then merge or discard its worker")),
                Some(_) => tasks.remove(&n),
            }
        };
        if let Some(task) = task {
            task.run.abort();
        }
        self.note_tasks();
        Ok(format!("stopped task {id}: its worker and any grilling of it ended, and nothing of it is kept. Delegate the piece again if it is still needed."))
    }

    /// How many background tasks are still running, and how many ended and wait to be
    /// collected: what a host that outlives its planner needs to know before it exits.
    pub fn task_counts(&self) -> TaskCounts {
        let tasks = lock(&self.tasks);
        let ended = tasks.values().filter(|t| t.ended()).count();
        TaskCounts { running: tasks.len() - ended, uncollected: ended }
    }

    /// Leave word of how many tasks run and how many wait to be collected
    /// ([`crate::application::ports::Records::note_tasks`]).
    fn note_tasks(&self) {
        let (Some(records), Some(conversation)) = (&self.records, &self.conversation) else { return };
        let _one_at_a_time = lock(&self.noting);
        let TaskCounts { running, uncollected } = self.task_counts();
        let asked: BTreeSet<String> = lock(&self.tasks).values().flat_map(|t| t.asked.iter().cloned()).collect();
        let grill = lock(&self.tasks).values().fold(GrillMode::Off, |all, t| all.stricter(t.grill.clone()));
        let tasks = OpenTasks {
            running,
            ended: uncollected,
            planner: lock(&self.planner).clone(),
            asked: asked.into_iter().collect(),
            grill,
            noted_ms: (self.now)(),
            server: self.owner.clone(),
            cut_off: false,
        };
        records.note_tasks(conversation, &tasks);
    }

    /// Wait for background tasks (`ids`, or every one not yet collected) to end, at most
    /// `timeout` when given, then land and report each that ended. When `any` is true, returns
    /// as soon as at least one wanted task has ended. Each task is collected once; the ones
    /// still running are listed.
    pub async fn wait(&self, ids: Option<Vec<String>>, timeout: Option<Duration>, any: bool) -> Result<String, String> {
        match self.wait_for(ids, timeout, any).await? {
            Some(wanted) => Ok(self.collect(wanted, timeout, WAIT_AGAIN).await),
            None => Ok(self.nothing_open(NOTHING_TO_WAIT_FOR)),
        }
    }

    /// [`Self::wait`], with the collecting done apart from the caller: a caller dropped
    /// while it waits (its planner left) takes nothing, and one dropped while the results
    /// are collected cannot stop a worker's patch halfway onto the main tree.
    pub async fn wait_detached(self: Arc<Self>, ids: Option<Vec<String>>, timeout: Option<Duration>, any: bool) -> Result<String, String> {
        let Some(wanted) = self.wait_for(ids, timeout, any).await? else { return Ok(self.nothing_open(NOTHING_TO_WAIT_FOR)) };
        tokio::spawn(async move { self.collect(wanted, timeout, WAIT_AGAIN).await }).await.map_err(|e| format!("collecting the results failed: {e}"))
    }

    /// Collect the tasks (`ids`, or every one not yet collected) that have ended and leave the
    /// others running, as [`Self::wait_detached`] does for the caller that waited: what a
    /// planner uses that ends its turn meanwhile and is called back.
    pub async fn collect_ended(self: &Arc<Self>, ids: Option<Vec<String>>) -> Result<String, String> {
        let wanted = self.wanted_tasks(ids)?;
        if wanted.is_empty() {
            return Ok(self.nothing_open(NOTHING_LEFT));
        }
        let me = Arc::clone(self);
        let collected = tokio::spawn(async move { me.collect(wanted, None, END_YOUR_TURN).await }).await.map_err(|e| format!("collecting the results failed: {e}"))?;
        let earlier = if self.task_counts() == TaskCounts::default() { self.kept_for_review(&collected) } else { None };
        Ok(earlier.map_or(collected.clone(), |earlier| format!("{collected}\n\n{earlier}")))
    }

    /// The answer when no task is left to collect: the finished work that is still kept, here or
    /// by another server that has not let go of it, or `nothing`.
    fn nothing_open(&self, nothing: &str) -> String {
        self.note_tasks();
        let elsewhere = || self.kept_elsewhere().then(|| KEPT_ELSEWHERE.to_string());
        self.kept_for_review("").or_else(elsewhere).unwrap_or_else(|| nothing.into())
    }

    /// Whether another server has finished work of this conversation.
    fn kept_elsewhere(&self) -> bool {
        let (Some(records), Some(conversation)) = (&self.records, &self.conversation) else { return false };
        let saved = records.load();
        let live = lock(&self.live);
        saved.iter().any(|s| !s.running && s.conversation.as_ref() == Some(conversation) && !live.contains_key(&s.worker_id))
    }

    /// Hand the finished work kept here to the conversation's next server, whichever it is: its
    /// records name no owner from then on. For a server that is done with the conversation.
    pub async fn let_go(&self) {
        let Some(records) = self.records.clone() else { return };
        let _turn = self.gate.lock().await;
        let kept: Vec<Saved> = {
            let mut live = lock(&self.live);
            let ids: Vec<String> = live.iter().filter(|(_, w)| !w.running && w.path.is_some()).map(|(id, _)| id.clone()).collect();
            ids.iter().filter_map(|id| Saved::of(id, &live.remove(id)?, &self.owner, self.conversation.as_deref())).collect()
        };
        let _ = Self::off_thread(move || kept.iter().for_each(|s| records.save(&Saved { owner: None, ..s.clone() }))).await;
    }

    /// Whether finished work waits here for a `merge` or a `discard`, its task collected or not.
    pub fn keeps_work(&self) -> bool {
        lock(&self.live).values().any(|w| !w.running && w.path.is_some())
    }

    /// The finished workers no task stands for any more, whose changes are still kept: their
    /// server ended before their work was collected, Kael was closed while it was, or the person
    /// stopped the rest. Without those that `reported` names.
    fn kept_for_review(&self, reported: &str) -> Option<String> {
        let named: HashSet<&str> = reported.split(|c: char| !(c.is_ascii_alphanumeric() || "-_".contains(c))).collect();
        let kept: Vec<String> = lock(&self.live)
            .iter()
            .filter(|(id, w)| !w.running && w.path.is_some() && !named.contains(id.as_str()))
            .map(|(id, w)| {
                let title = if w.part.title.is_empty() { String::new() } else { format!(": {}", w.part.title) };
                format!("- {id}{title}{}", if w.grilling { " (its grilling did not finish)" } else { "" })
            })
            .collect();
        (!kept.is_empty()).then(|| {
            format!(
                "No task is left for these workers, but they ended and their changes are kept, not merged, and may not be finished or tested. \
                 Read each with show_diff, then merge or discard it:\n{}",
                kept.join("\n")
            )
        })
    }

    /// Wait as [`Self::wait`] says and take nothing: the tasks to collect, or `None` when
    /// every task has been collected already. A silent call longer than the idle timeout would end
    /// the planner's turn, and building, grilling and the person's answer can each take that long,
    /// so without a limit it answers in time to say what still runs.
    async fn wait_for(&self, ids: Option<Vec<String>>, timeout: Option<Duration>, any: bool) -> Result<Option<Vec<u64>>, String> {
        let wanted = self.wanted_tasks(ids)?;
        if wanted.is_empty() {
            return Ok(None);
        }
        let receivers: Vec<_> = {
            let tasks = lock(&self.tasks);
            wanted.iter().filter_map(|n| tasks.get(n)).map(|t| t.done.clone()).collect()
        };
        if receivers.is_empty() {
            return Ok(Some(wanted));
        }
        let ended = ended(receivers, any);
        let _ = tokio::time::timeout(timeout.unwrap_or_else(|| self.idle_timeout.mul_f64(WAIT_SHARE)), ended).await;
        Ok(Some(wanted))
    }

    /// Take every ended task of `wanted` and report it, and say which still run and what to do
    /// about them (`meanwhile`).
    async fn collect(&self, wanted: Vec<u64>, timeout: Option<Duration>, meanwhile: &str) -> String {
        let mut blocks: Vec<String> = Vec::new();
        let mut running: Vec<String> = Vec::new();
        for n in wanted {
            let collected = {
                let mut tasks = lock(&self.tasks);
                match tasks.get(&n) {
                    None => Collected::Gone,
                    Some(t) if t.ended() => tasks.remove(&n).map_or(Collected::Gone, Collected::Ended),
                    Some(t) => Collected::Running { started_ms: t.started_ms },
                }
            };
            match collected {
                Collected::Ended(task) => {
                    let result = self.settle(task.into_finished()).await;
                    blocks.push(format!("task {}: {}", task_id(n), result.render()));
                }
                Collected::Running { started_ms } => {
                    let took = kael_shared::domain::wording::human_duration((self.now)().saturating_sub(started_ms));
                    running.push(format!("{} (running for {took})", task_id(n)));
                }
                Collected::Gone => blocks.push(format!("task {}: already collected by another wait", task_id(n))),
            }
        }
        if !running.is_empty() {
            let waited = timeout.map_or(String::new(), |t| format!(" after {}", kael_shared::domain::wording::human_duration(t.as_millis() as u64)));
            let held = match self.waits_for_person() {
                0 => "",
                _ => " Finished work waits for the person's answer to a question Kael put to them, so this can take long.",
            };
            blocks.push(format!("Still running{waited}: {}.{held} {meanwhile}", running.join(", ")));
            if let Some(at_work) = self.at_work().await {
                blocks.push(at_work);
            }
        }
        self.note_tasks();
        if let Some(notice) = self.mail_notice().await {
            blocks.push(notice);
        }
        blocks.join("\n\n")
    }

    /// What each running worker is doing, so a stuck one shows: how long ago it started, whether
    /// it is being grilled, and when it last changed a file in its worktree. `None` when no
    /// worker runs.
    async fn at_work(&self) -> Option<String> {
        let now = (self.now)();
        let mut workers: Vec<(String, String, bool, u64, Option<std::path::PathBuf>)> = lock(&self.live)
            .iter()
            .filter(|(_, w)| w.running)
            .map(|(id, w)| (crate::domain::worker::short_name(id), w.part.title.clone(), w.grilling, w.created_ms, w.path.clone()))
            .collect();
        if workers.is_empty() {
            return None;
        }
        workers.sort_by(|a, b| a.0.cmp(&b.0));
        let worktrees = self.worktrees.clone();
        let paths: Vec<Option<std::path::PathBuf>> = workers.iter().map(|w| w.4.clone()).collect();
        let changed = Self::off_thread(move || paths.iter().map(|p| p.as_deref().and_then(|p| worktrees.last_change_ms(p))).collect::<Vec<_>>())
            .await
            .unwrap_or_default();
        let ago = |ms: u64| kael_shared::domain::wording::human_duration(now.saturating_sub(ms));
        let lines: Vec<String> = workers
            .iter()
            .enumerate()
            .map(|(i, (name, title, grilling, created, _))| {
                let what = if title.is_empty() { String::new() } else { format!(" ({title})") };
                let state = if *grilling { "its changes are being tested and grilled" } else { "at work" };
                let last = match changed.get(i).copied().flatten() {
                    Some(ms) => format!("last changed a file {} ago", ago(ms)),
                    None => "has changed no file yet".to_string(),
                };
                format!("- {name}{what}: {state}, started {} ago, {last}", ago(*created))
            })
            .collect();
        Some(format!(
            "Workers at work:\n{}\nOne that has changed nothing for long may be stuck: stop(task_id) ends its task, and you can delegate the piece again.",
            lines.join("\n")
        ))
    }

    /// The task numbers `ids` names, each once, or every uncollected task when `None`. None when
    /// no task is left and finished work is still kept: that is what the caller then hears of.
    pub(super) fn wanted_tasks(&self, ids: Option<Vec<String>>) -> Result<Vec<u64>, String> {
        self.stop_if_asked();
        let tasks = lock(&self.tasks);
        let Some(ids) = ids.filter(|_| !tasks.is_empty() || !self.keeps_work()) else { return Ok(tasks.keys().copied().collect()) };
        if ids.is_empty() {
            return Err("`task_ids` is empty: name the tasks, or leave it out to wait for every task".into());
        }
        let mut wanted: Vec<u64> = Vec::new();
        for id in &ids {
            let n = task_number(id).filter(|n| tasks.contains_key(n)).ok_or_else(|| {
                let open: Vec<String> = tasks.keys().map(|n| task_id(*n)).collect();
                let open = if open.is_empty() { "none".to_string() } else { open.join(", ") };
                format!("unknown task `{id}` (already collected?); uncollected tasks: {open}")
            })?;
            if !wanted.contains(&n) {
                wanted.push(n);
            }
        }
        Ok(wanted)
    }
}
