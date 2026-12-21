//! Delegations that run in the background: `start` returns a task id at once, `wait` collects.

use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::outcome::Finished;
use super::{lock, Delegator};
use crate::domain::delegation::{DelegateRequest, DelegateResult};

/// What [`Delegator::wait`] says when nothing is left to collect.
const NOTHING_TO_WAIT_FOR: &str = "no delegated tasks to wait for: every task has been collected";

/// A delegation running in the background ([`Delegator::start`]).
pub(super) struct Task {
    pub(super) started_ms: u64,
    /// Turns `true` once `outcome` is set. A sender dropped before that means the task died.
    pub(super) done: tokio::sync::watch::Receiver<bool>,
    pub(super) outcome: Arc<Mutex<Option<Finished>>>,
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
        let n = self.next_task.fetch_add(1, Ordering::SeqCst);
        let (tx, done) = tokio::sync::watch::channel(false);
        let outcome = Arc::new(Mutex::new(None));
        lock(&self.tasks).insert(n, Task { started_ms: (self.now)(), done, outcome: outcome.clone() });
        let me = Arc::clone(self);
        tokio::spawn(async move {
            let finished = me.run(req).await;
            *lock(&outcome) = Some(finished);
            let _ = tx.send(true);
        });
        task_id(n)
    }

    /// How many background tasks are still running, and how many ended and wait to be
    /// collected: what a host that outlives its planner needs to know before it exits.
    pub fn task_counts(&self) -> TaskCounts {
        let tasks = lock(&self.tasks);
        let ended = tasks.values().filter(|t| t.ended()).count();
        TaskCounts { running: tasks.len() - ended, uncollected: ended }
    }

    /// Wait for background tasks (`ids`, or every one not yet collected) to end, at most
    /// `timeout` when given, then land and report each that ended. When `any` is true, returns
    /// as soon as at least one wanted task has ended. Each task is collected once; the ones
    /// still running are listed.
    pub async fn wait(&self, ids: Option<Vec<String>>, timeout: Option<Duration>, any: bool) -> Result<String, String> {
        match self.wait_for(ids, timeout, any).await? {
            Some(wanted) => Ok(self.collect(wanted, timeout).await),
            None => Ok(NOTHING_TO_WAIT_FOR.into()),
        }
    }

    /// [`Self::wait`], with the collecting done apart from the caller: a caller dropped
    /// while it waits (its planner left) takes nothing, and one dropped while the results
    /// are collected cannot stop a worker's patch halfway onto the main tree.
    pub async fn wait_detached(self: Arc<Self>, ids: Option<Vec<String>>, timeout: Option<Duration>, any: bool) -> Result<String, String> {
        let Some(wanted) = self.wait_for(ids, timeout, any).await? else { return Ok(NOTHING_TO_WAIT_FOR.into()) };
        tokio::spawn(async move { self.collect(wanted, timeout).await }).await.map_err(|e| format!("collecting the results failed: {e}"))
    }

    /// Wait as [`Self::wait`] says and take nothing: the tasks to collect, or `None` when
    /// every task has been collected already.
    async fn wait_for(&self, ids: Option<Vec<String>>, timeout: Option<Duration>, any: bool) -> Result<Option<Vec<u64>>, String> {
        let wanted = self.wanted_tasks(ids)?;
        if wanted.is_empty() {
            return Ok(None);
        }
        let receivers: Vec<_> = {
            let tasks = lock(&self.tasks);
            wanted.iter().filter_map(|n| tasks.get(n)).map(|t| t.done.clone()).collect()
        };
        let deadline = timeout.map(|t| tokio::time::Instant::now() + t);
        if any {
            let already_done = receivers.iter().any(|rx| *rx.borrow() || rx.has_changed().is_err());
            if !already_done && !receivers.is_empty() {
                let mut set = tokio::task::JoinSet::new();
                for mut rx in receivers {
                    set.spawn(async move {
                        let _ = rx.wait_for(|done| *done).await;
                    });
                }
                match deadline {
                    Some(at) => {
                        let _ = tokio::time::timeout_at(at, set.join_next()).await;
                    }
                    None => {
                        let _ = set.join_next().await;
                    }
                }
            }
        } else {
            for mut rx in receivers {
                let ended = async move {
                    let _ = rx.wait_for(|done| *done).await;
                };
                let in_time = match deadline {
                    Some(at) => tokio::time::timeout_at(at, ended).await.is_ok(),
                    None => {
                        ended.await;
                        true
                    }
                };
                if !in_time {
                    break;
                }
            }
        }
        Ok(Some(wanted))
    }

    /// Take every ended task of `wanted` and report it, and say which still run.
    async fn collect(&self, wanted: Vec<u64>, timeout: Option<Duration>) -> String {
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
            blocks.push(format!("Still running{waited}: {}. Call wait again to collect them.", running.join(", ")));
        }
        if let Some(notice) = self.mail_notice().await {
            blocks.push(notice);
        }
        blocks.join("\n\n")
    }

    /// The task numbers `ids` names, each once, or every uncollected task when `None`.
    pub(super) fn wanted_tasks(&self, ids: Option<Vec<String>>) -> Result<Vec<u64>, String> {
        let tasks = lock(&self.tasks);
        let Some(ids) = ids else { return Ok(tasks.keys().copied().collect()) };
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
