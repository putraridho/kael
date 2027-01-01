//! A worker in the registry, the server that owns it, and the plain record it is saved as.

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use kael_backend::ProviderId;
use kael_catalog::domain::model_table::ModelSpec;

use super::worker_part::Part;

/// What a person calls a worker: `w3f2a_1b_0-2` is `w2` (every worker of one run shares the tag
/// between them, so it is left out). Any other id is kept whole.
pub fn short_name(id: &str) -> String {
    match id.strip_prefix('w').and_then(|r| r.split_once('-')) {
        Some((tag, n)) if !tag.is_empty() && !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()) => format!("w{n}"),
        _ => id.to_string(),
    }
}

/// A worker started by this server and not yet merged or discarded.
#[derive(Debug, Clone)]
pub struct Worker {
    pub provider: ProviderId,
    pub model: String,
    /// The repository the worker was cut from.
    pub repo: PathBuf,
    pub created_ms: u64,
    /// `None` while the slot is reserved and the worktree is still being made.
    pub path: Option<PathBuf>,
    /// Still running; a finished worker awaiting merge or discard is not load.
    pub running: bool,
    /// It has finished its changes, and they are being tested and grilled: they are kept when the
    /// server dies meanwhile.
    pub grilling: bool,
    /// Files the planner has seen IN FULL: only these may be merged.
    pub shown: BTreeSet<String>,
    /// Files being read page by page: how many leading characters were seen.
    pub covered: BTreeMap<String, usize>,
    /// Files already merged by an earlier `merge` with `files`.
    pub merged: BTreeSet<String>,
    /// The part of the plan it carries and which try this is.
    pub part: Part,
    /// How many words its brief had and which files it named, for the merge-time slop check;
    /// empty for a worker recovered from disk, which turns the size and scope checks off.
    pub brief_words: usize,
    pub hinted: Vec<String>,
    /// The planner has been shown this worker's slop findings, so the next `merge` goes through.
    pub slop_warned: bool,
}

impl Worker {
    /// A slot claimed before the worktree exists, so parallel picks see it as load.
    pub fn reserved(spec: &ModelSpec, repo: PathBuf, now_ms: u64, part: Part) -> Self {
        Self {
            provider: spec.provider,
            model: spec.id.to_string(),
            repo,
            created_ms: now_ms,
            path: None,
            running: true,
            grilling: false,
            shown: BTreeSet::new(),
            covered: BTreeMap::new(),
            merged: BTreeSet::new(),
            part,
            brief_words: 0,
            hinted: Vec::new(),
            slop_warned: false,
        }
    }

    /// Characters `from..to` of `file`'s diff (`total` long) were shown. The file counts as
    /// shown in full once its leading characters were seen without a gap.
    pub fn cover(&mut self, file: &str, from: usize, to: usize, total: usize) {
        if self.shown.contains(file) {
            return;
        }
        let seen = self.covered.get(file).copied().unwrap_or(0);
        if from > seen {
            return;
        }
        if seen.max(to) >= total {
            self.covered.remove(file);
            self.shown.insert(file.to_string());
        } else {
            self.covered.insert(file.to_string(), seen.max(to));
        }
    }
}

/// A server process: its pid plus a start-time token that survives pid reuse (a new
/// process with a recycled pid has a different start time). `start` is `None` where the
/// platform cannot say, and the pid alone is compared then.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Owner {
    pub pid: u32,
    pub start: Option<u64>,
}

/// A worker as written to disk. Plain data: provider as its name.
#[derive(Debug, Clone)]
pub struct Saved {
    pub worker_id: String,
    pub path: PathBuf,
    pub repo: PathBuf,
    pub provider: String,
    pub model: String,
    pub created_ms: u64,
    pub running: bool,
    pub grilling: bool,
    pub shown: BTreeSet<String>,
    pub covered: BTreeMap<String, usize>,
    pub merged: BTreeSet<String>,
    /// The server that owns the worker. A record without one (written before owners were
    /// stamped) counts as owned by a dead server.
    pub owner: Option<Owner>,
    /// The conversation whose planner started the worker (its saved session's key). Only
    /// that conversation lists and adopts it. `None` for a record written before workers
    /// were tied to a conversation, or by a server that was given none.
    pub conversation: Option<String>,
    pub part: Part,
    pub brief_words: usize,
    pub hinted: Vec<String>,
}

impl Saved {
    /// `None` for a slot with no worktree yet: there is nothing on disk to keep track of.
    pub fn of(id: &str, w: &Worker, owner: &Owner, conversation: Option<&str>) -> Option<Self> {
        Some(Self {
            owner: Some(owner.clone()),
            conversation: conversation.map(str::to_string),
            worker_id: id.to_string(),
            path: w.path.clone()?,
            repo: w.repo.clone(),
            provider: w.provider.to_string(),
            model: w.model.clone(),
            created_ms: w.created_ms,
            running: w.running,
            grilling: w.grilling,
            shown: w.shown.clone(),
            covered: w.covered.clone(),
            merged: w.merged.clone(),
            part: w.part.clone(),
            brief_words: w.brief_words,
            hinted: w.hinted.clone(),
        })
    }

    pub fn into_worker(self) -> Option<(String, Worker)> {
        let provider = self.provider.parse().ok()?;
        let w = Worker {
            provider,
            model: self.model,
            repo: self.repo,
            created_ms: self.created_ms,
            path: Some(self.path),
            running: false,
            grilling: self.grilling,
            shown: self.shown,
            covered: self.covered,
            merged: self.merged,
            part: self.part,
            brief_words: self.brief_words,
            hinted: self.hinted,
            slop_warned: false,
        };
        Some((self.worker_id, w))
    }
}
