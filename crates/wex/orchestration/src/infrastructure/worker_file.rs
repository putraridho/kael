//! The worker registry on disk: one JSON file per worker under `<state dir>/workers`, what
//! `/workflows` and `/agents` read from it, and the scan startup recovery makes.

use std::path::{Path, PathBuf};

use crate::application::ports::Worktrees;
use crate::domain::file_patch::{split_patch, FileDiff};
use crate::infrastructure::git_worktrees::GitWorktrees;
use crate::domain::leave::{conversation_file_name, mode_file, Leave};
use crate::application::ports::{Liveness, Records};
use crate::domain::recovery::{Found, Scan};
use crate::domain::worker::Saved;
use crate::domain::worker_part::{Part, WorkerState};
use crate::domain::worker_step::WorkerStep;

use super::delegation_log::handoff_key;
use super::process_liveness::ProcLiveness;
use super::worker_wire::SavedWire;

/// One JSON file per worker under `<state dir>/workers`, so two servers sharing a state
/// directory never overwrite each other's records. Writes are atomic (temp file, then
/// rename); a missing, unreadable or corrupt file is skipped, never an error.
pub struct Store {
    pub dir: PathBuf,
}

/// How long a worker's step log is kept: a day.
pub const LOG_KEEP_MS: u64 = 24 * 60 * 60 * 1000;
/// A log stops growing past this size (a runaway worker cannot fill the disk).
const LOG_MAX_BYTES: u64 = 2 * 1024 * 1024;

fn encode_step(step: &WorkerStep) -> String {
    let (kind, ok, text) = match step {
        WorkerStep::Tool(t) => ("tool", None, t),
        WorkerStep::Result { ok, text } => ("result", Some(*ok), text),
        WorkerStep::Said(t) => ("said", None, t),
        WorkerStep::Thought(t) => ("thought", None, t),
        WorkerStep::You(t) => ("you", None, t),
        WorkerStep::Note(t) => ("note", None, t),
    };
    serde_json::json!({ "k": kind, "ok": ok, "t": text }).to_string()
}

fn decode_step(line: &str) -> Option<WorkerStep> {
    let v: serde_json::Value = serde_json::from_str(line).ok()?;
    let text = v.get("t")?.as_str()?.to_string();
    Some(match v.get("k")?.as_str()? {
        "tool" => WorkerStep::Tool(text),
        "result" => WorkerStep::Result { ok: v.get("ok").and_then(serde_json::Value::as_bool).unwrap_or(true), text },
        "said" => WorkerStep::Said(text),
        "thought" => WorkerStep::Thought(text),
        "you" => WorkerStep::You(text),
        "note" => WorkerStep::Note(text),
        _ => return None,
    })
}

/// The steps worker `id` has logged under `state_dir`, oldest first.
pub fn worker_steps(state_dir: &Path, id: &str) -> Vec<WorkerStep> {
    Store { dir: state_dir.join("workers") }.steps(id)
}

pub fn plain_id(id: &str) -> bool {
    !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

impl Store {
    pub fn file(&self, id: &str) -> PathBuf {
        self.dir.join(format!("{id}.json"))
    }

    pub fn activity_file(&self, id: &str) -> PathBuf {
        self.dir.join(format!("{id}.activity"))
    }

    /// A worker's step log. Kept after the worker is merged or discarded (so a finished
    /// worker can still be looked at), and removed after [`LOG_KEEP_MS`].
    pub fn log_file(&self, id: &str) -> PathBuf {
        self.dir.join("logs").join(format!("{id}.jsonl"))
    }

    /// A finished worker's full report, kept so `show_report` can read past the 4,000-character
    /// summary limit even after the worktree is merged or discarded; pruned after [`LOG_KEEP_MS`].
    pub fn report_file(&self, id: &str) -> PathBuf {
        self.dir.join("reports").join(format!("{id}.md"))
    }

    /// The steps the worker has logged, oldest first; none when it has no log.
    pub fn steps(&self, id: &str) -> Vec<WorkerStep> {
        if !plain_id(id) {
            return Vec::new();
        }
        std::fs::read_to_string(self.log_file(id)).map(|t| t.lines().filter_map(decode_step).collect()).unwrap_or_default()
    }

    fn prune_dir(&self, subdir: &str, max_age_ms: u64) {
        let Ok(entries) = std::fs::read_dir(self.dir.join(subdir)) else { return };
        let now = std::time::SystemTime::now();
        for e in entries.flatten() {
            let old = e.metadata().and_then(|m| m.modified()).ok().and_then(|t| now.duration_since(t).ok()).is_some_and(|d| d.as_millis() > u128::from(max_age_ms));
            if old {
                let _ = std::fs::remove_file(e.path());
            }
        }
    }

    /// Forget the counts of conversations with no new worker for [`NUMBERS_KEPT_MS`]: a
    /// conversation picked up after that counts on from its open workers' numbers.
    fn prune_numbers(&self) {
        self.prune_dir("numbers", NUMBERS_KEPT_MS);
    }

    fn prune_logs(&self) {
        self.prune_dir("logs", LOG_KEEP_MS);
    }

    fn prune_reports(&self) {
        self.prune_dir("reports", LOG_KEEP_MS);
    }

    /// How many tool calls the worker has made and the latest one, if it has made any.
    pub fn activity(&self, id: &str) -> Option<(usize, String)> {
        let text = std::fs::read_to_string(self.activity_file(id)).ok()?;
        let (count, summary) = text.split_once('\n')?;
        Some((count.parse().ok()?, summary.to_string()))
    }
}

impl Records for Store {
    fn save(&self, s: &Saved) {
        if !plain_id(&s.worker_id) || std::fs::create_dir_all(&self.dir).is_err() {
            return;
        }
        let tmp = self.dir.join(format!("{}.json.tmp", s.worker_id));
        let Ok(text) = serde_json::to_string(&SavedWire::from(s)) else { return };
        if std::fs::write(&tmp, text).is_ok() && std::fs::rename(&tmp, self.file(&s.worker_id)).is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
    }

    fn remove(&self, id: &str) {
        if plain_id(id) {
            let _ = std::fs::remove_file(self.file(id));
            let _ = std::fs::remove_file(self.activity_file(id));
        }
    }

    fn note_activity(&self, id: &str, count: usize, summary: &str) {
        if plain_id(id) && self.dir.is_dir() {
            let one_line: String = summary.split_whitespace().collect::<Vec<_>>().join(" ");
            let _ = std::fs::write(self.activity_file(id), format!("{count}\n{one_line}"));
        }
    }

    fn note_step(&self, id: &str, step: &WorkerStep) {
        use std::io::Write;
        if !plain_id(id) {
            return;
        }
        let path = self.log_file(id);
        let new = !path.exists();
        if new {
            if std::fs::create_dir_all(self.dir.join("logs")).is_err() {
                return;
            }
            self.prune_logs();
        }
        if std::fs::metadata(&path).is_ok_and(|m| m.len() > LOG_MAX_BYTES) {
            return;
        }
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
            let _ = writeln!(f, "{}", encode_step(step));
        }
    }

    fn take_number(&self, conversation: &str, at_least: u64) -> u64 {
        if conversation.is_empty() {
            return at_least;
        }
        let file = self.dir.join("numbers").join(conversation_file_name(conversation));
        let last = std::fs::read_to_string(&file).ok().and_then(|t| t.trim().parse::<u64>().ok()).unwrap_or(0);
        let used = self.load().iter().filter(|s| s.conversation.as_deref() == Some(conversation)).filter_map(|s| worker_number(&s.worker_id)).max().unwrap_or(0);
        let n = at_least.max(last.saturating_add(1)).max(used.saturating_add(1));
        if !file.exists() {
            self.prune_numbers();
        }
        if std::fs::create_dir_all(self.dir.join("numbers")).is_ok() {
            let tmp = file.with_extension("tmp");
            if std::fs::write(&tmp, n.to_string()).is_ok() && std::fs::rename(&tmp, &file).is_err() {
                let _ = std::fs::remove_file(&tmp);
            }
        }
        n
    }

    fn note_tasks(&self, conversation: &str, tasks: &crate::domain::open_tasks::OpenTasks) {
        super::worker_tasks_file::note(&self.dir, conversation, tasks);
    }

    fn take_stop(&self, conversation: &str) -> bool {
        super::worker_tasks_file::take_stop(&self.dir, conversation)
    }

    fn leave(&self, conversation: &str) -> Leave {
        let written = self.dir.parent().and_then(|state| std::fs::read_to_string(mode_file(state, conversation)).ok());
        written.map_or(Leave::Asks, |mode| Leave::of_mode(&mode))
    }

    fn save_report(&self, id: &str, report: &str) {
        if !plain_id(id) {
            return;
        }
        let path = self.report_file(id);
        if !path.exists() {
            self.prune_reports();
        }
        let _ = kael_shared::infrastructure::private_file::write_atomic(&path, report);
    }

    fn read_report(&self, id: &str) -> Option<String> {
        if !plain_id(id) {
            return None;
        }
        std::fs::read_to_string(self.report_file(id)).ok()
    }

    fn load(&self) -> Vec<Saved> {
        let Ok(entries) = std::fs::read_dir(&self.dir) else { return vec![] };
        let mut out: Vec<Saved> = entries
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x == "json"))
            .filter_map(|p| serde_json::from_slice::<SavedWire>(&std::fs::read(p).ok()?).ok().map(Saved::from))
            .filter(|s| plain_id(&s.worker_id))
            .map(|s| Saved { running: s.running && (!s.grilling || s.owner.as_ref().is_some_and(|o| ProcLiveness.alive(o))), ..s })
            .collect();
        out.sort_by(|a, b| a.worker_id.cmp(&b.worker_id));
        out
    }
}

/// How long a conversation's worker count is kept after its last new worker: 90 days.
const NUMBERS_KEPT_MS: u64 = 90 * 24 * 3_600_000;

/// The number at the end of a worker id (`w<tag>-<n>`).
fn worker_number(id: &str) -> Option<u64> {
    id.rsplit_once('-').and_then(|(_, n)| n.parse().ok())
}

/// The folder under the state directory's per-conversation stores that belongs to `conversation`
/// alone; servers that were given none share one.
pub(crate) fn conversation_folder(conversation: Option<&str>) -> String {
    match conversation.filter(|c| !c.is_empty()) {
        Some(c) => format!("c-{}", conversation_file_name(c)),
        None => "none".into(),
    }
}

/// True when `state` holds worker records or worktrees a previous run left, so a server
/// that never delegates can skip the cleanup.
pub fn has_leftovers(state: &Path) -> bool {
    let any = |d: PathBuf| std::fs::read_dir(d).is_ok_and(|mut e| e.next().is_some());
    any(state.join("workers")) || any(state.join("worktrees"))
}

/// A worker record as `/agents` shows it: plain facts, read from `<state>/workers`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredWorker {
    pub id: String,
    pub provider: String,
    pub model: String,
    /// Still working (its server has not seen it finish).
    pub running: bool,
    pub created_ms: u64,
    /// Files the planner has already merged back.
    pub merged: Vec<String>,
}

/// The workers recorded under `state` that the conversation keyed `conversation` started, by id: the
/// unmerged ones its planner can still merge or discard. Another conversation's workers,
/// in this terminal or another, are not listed.
pub fn stored_workers(state: &Path, conversation: &str) -> Vec<StoredWorker> {
    Store { dir: state.join("workers") }
        .load()
        .into_iter()
        .filter(|s| s.conversation.as_deref() == Some(conversation))
        .map(|s| StoredWorker { id: s.worker_id, provider: s.provider, model: s.model, running: s.running, created_ms: s.created_ms, merged: s.merged.into_iter().collect() })
        .collect()
}

/// A worker that is still open (running, or done and waiting for the planner to merge or
/// discard it), as `/workflows` lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenWorker {
    pub worker_id: String,
    /// The project it works on.
    pub repo: PathBuf,
    pub provider: String,
    pub model: String,
    pub created_ms: u64,
    pub running: bool,
    /// Its changes are currently being tested and grilled before merge.
    pub grilling: bool,
    /// Files the planner has seen in full, and files already merged.
    pub shown: usize,
    pub merged: usize,
    /// Tool calls made so far, and the latest one (`Bash cargo test`).
    pub tools: usize,
    pub activity: Option<String>,
    /// The part of the plan it carries.
    pub part: Part,
    /// Starting, running, done, or stopped (its server is gone while it ran).
    pub state: WorkerState,
    /// When it last logged a step: about when a finished worker finished.
    pub last_step_ms: Option<u64>,
}

/// The open workers the conversation keyed `conversation` started in the project `repo`, from the
/// registry in `<state_dir>/workers`, oldest first. Read only: nothing is adopted, changed
/// or removed.
pub fn open_workers(state_dir: &Path, repo: &Path, conversation: &str) -> Vec<OpenWorker> {
    open_workers_with(state_dir, repo, conversation, &super::process_liveness::ProcLiveness)
}

/// [`open_workers`], asking `liveness` whether each worker's server still runs.
pub fn open_workers_with(state_dir: &Path, repo: &Path, conversation: &str, liveness: &dyn Liveness) -> Vec<OpenWorker> {
    let key = handoff_key(repo);
    open_workers_where(state_dir, liveness, &|s| handoff_key(&s.repo) == key && s.conversation.as_deref() == Some(conversation))
}

/// What a yes to `merge` would put in the person's files: the worker's title and the changes of
/// each file that is not merged yet, or only of those in `only` when it names some and all of them
/// are there. `None` when the worker is not on record or its worktree cannot be read.
pub fn work_to_merge(state_dir: &Path, worker_id: &str, only: &[&str]) -> Option<(String, Vec<FileDiff>)> {
    let worker = Store { dir: state_dir.join("workers") }.load().into_iter().find(|s| s.worker_id == worker_id)?;
    let patch = GitWorktrees::new(&worker.repo, state_dir.join("worktrees")).ok()?.diff(&worker.path).ok()?;
    let mut files = split_patch(&patch);
    files.retain(|f| !worker.merged.contains(&f.path));
    if only.iter().all(|name| files.iter().any(|f| f.path == *name)) {
        files.retain(|f| only.is_empty() || only.contains(&f.path.as_str()));
    }
    Some((worker.part.title, files))
}

/// Every open worker on record, of any project and conversation, oldest first: what
/// `kael agents` lists from any terminal. Read only.
pub fn every_open_worker(state_dir: &Path) -> Vec<OpenWorker> {
    every_open_worker_with(state_dir, &super::process_liveness::ProcLiveness)
}

/// [`every_open_worker`], asking `liveness` whether each worker's server still runs.
pub fn every_open_worker_with(state_dir: &Path, liveness: &dyn Liveness) -> Vec<OpenWorker> {
    open_workers_where(state_dir, liveness, &|_| true)
}

fn open_workers_where(state_dir: &Path, liveness: &dyn Liveness, keep: &dyn Fn(&Saved) -> bool) -> Vec<OpenWorker> {
    let store = Store { dir: state_dir.join("workers") };
    let mut out: Vec<OpenWorker> = store
        .load()
        .into_iter()
        .filter(|s| keep(s))
        .map(|s| {
            let (tools, activity) = store.activity(&s.worker_id).map_or((0, None), |(n, a)| (n, Some(a)));
            let owner_alive = s.owner.as_ref().is_some_and(|o| liveness.alive(o));
            let state = WorkerState::of_record(s.running, owner_alive, tools.max(usize::from(activity.is_some())));
            let last_step_ms = modified_ms(&store.log_file(&s.worker_id));
            OpenWorker { worker_id: s.worker_id, repo: s.repo, provider: s.provider, model: s.model, created_ms: s.created_ms, running: s.running, grilling: s.grilling, shown: s.shown.len(), merged: s.merged.len(), tools, activity, part: s.part, state, last_step_ms }
        })
        .collect();
    out.sort_by_key(|w| w.created_ms);
    out
}

/// When `path` was last written, in milliseconds since the epoch; `None` when it is missing.
fn modified_ms(path: &Path) -> Option<u64> {
    let at = std::fs::metadata(path).ok()?.modified().ok()?;
    Some(at.duration_since(std::time::UNIX_EPOCH).ok()?.as_millis() as u64)
}

/// Everything recovery reads from disk, gathered in one blocking step.
pub fn gather_scan(records: &dyn Records, liveness: &dyn Liveness, root: &Path) -> Scan {
    {
        let me = liveness.me();
        let records = records
            .load()
            .into_iter()
            .map(|saved| Found {
                exists: saved.path.exists(),
                owner_alive: saved.owner.as_ref().is_some_and(|o| *o == me || liveness.alive(o)),
                saved,
            })
            .collect();
        let dirs = std::fs::read_dir(root)
            .into_iter()
            .flatten()
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| p.is_dir())
            .map(|p| {
                let modified = std::fs::metadata(&p).and_then(|m| m.modified()).ok();
                let ms = modified.and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map(|d| d.as_millis() as u64);
                (p, ms)
            })
            .collect();
        Scan { records, dirs }
    }
}

#[cfg(test)]
mod step_log_tests {
    use super::*;

    #[test]
    fn steps_are_logged_and_read_back_in_order() {
        let dir = std::env::temp_dir().join(format!("jev-steps-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = Store { dir: dir.join("workers") };
        let steps = [
            WorkerStep::Tool("Bash cargo test".into()),
            WorkerStep::Result { ok: false, text: "1 failed\nline two".into() },
            WorkerStep::Thought("look at the parser".into()),
            WorkerStep::Said("Fixed it.".into()),
            WorkerStep::You("use the old parser".into()),
            WorkerStep::Note("taken into the running turn".into()),
        ];
        for s in &steps {
            store.note_step("w1-1", s);
        }
        assert_eq!(worker_steps(&dir, "w1-1"), steps);
        store.remove("w1-1");
        assert_eq!(worker_steps(&dir, "w1-1").len(), steps.len(), "the log outlives the record");
        assert!(worker_steps(&dir, "../x").is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_conversation_lists_only_its_own_workers_with_their_part_and_state() {
        use crate::domain::worker::Owner;
        struct OnlyPid(u32);
        impl Liveness for OnlyPid {
            fn me(&self) -> Owner {
                Owner { pid: self.0, start: None }
            }
            fn alive(&self, o: &Owner) -> bool {
                o.pid == self.0
            }
        }
        let dir = std::env::temp_dir().join(format!("jev-open-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let repo = dir.join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        let store = Store { dir: dir.join("workers") };
        let saved = |id: &str, ms: u64, running: bool, pid: u32| Saved { grilling: false,
            worker_id: id.into(),
            path: dir.join(id),
            repo: repo.clone(),
            provider: "codex".into(),
            model: "m".into(),
            created_ms: ms,
            running,
            shown: Default::default(),
            covered: Default::default(),
            merged: Default::default(),
            owner: Some(Owner { pid, start: None }),
            conversation: Some("conv-a".into()),
            part: Part::first(Some("tests"), ""),
        };
        store.save(&saved("w1-0", 1, true, 7));
        store.save(&saved("w1-1", 2, true, 7));
        store.note_activity("w1-1", 2, "Bash cargo test");
        store.save(&saved("w1-2", 3, false, 7));
        store.save(&saved("w1-4", 7, true, 7));
        store.note_activity("w1-4", 0, "w1-5 is grilling it, round 1");
        store.save(&saved("w1-3", 4, true, 99));
        store.save(&Saved { conversation: Some("conv-b".into()), ..saved("w2-0", 5, true, 8) });
        store.save(&Saved { conversation: None, ..saved("w3-0", 6, true, 9) });
        let open = open_workers_with(&dir, &repo, "conv-a", &OnlyPid(7));
        let states: Vec<WorkerState> = open.iter().map(|w| w.state).collect();
        assert_eq!(states, [WorkerState::Starting, WorkerState::Running, WorkerState::Done, WorkerState::Stopped, WorkerState::Running], "one that has something to say is past starting");
        assert!(open.iter().all(|w| w.part.title == "tests"));
        let ids = |conversation: &str| stored_workers(&dir, conversation).into_iter().map(|w| w.id).collect::<Vec<_>>();
        assert_eq!(ids("conv-a"), ["w1-0", "w1-1", "w1-2", "w1-3", "w1-4"], "another conversation's workers and unclaimed ones are not listed");
        assert_eq!(ids("conv-b"), ["w2-0"]);
        assert!(ids("conv-c").is_empty());
        assert_eq!(open_workers_with(&dir, &repo, "conv-b", &OnlyPid(7)).len(), 1);
        let every: Vec<(String, WorkerState)> = every_open_worker_with(&dir, &OnlyPid(7)).into_iter().map(|w| (w.worker_id, w.state)).collect();
        assert_eq!(every.len(), 7, "agents lists every conversation's workers and unclaimed ones too");
        assert_eq!(every[4], ("w2-0".to_string(), WorkerState::Stopped), "its server, pid 8, is gone");
        assert!(every_open_worker_with(&dir, &OnlyPid(7)).iter().all(|w| w.repo == repo));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn what_a_merge_would_change_is_read_from_the_worktree_without_the_files_already_merged() {
        let state = std::env::temp_dir().join(format!("jev-to-merge-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&state);
        let repo = state.join("repo");
        std::fs::create_dir_all(&repo).unwrap();
        kael_testkit::git_repo::init_with_commit(&repo, &[("a.txt", "a\n"), ("b.txt", "b\n")]);
        let path = GitWorktrees::new(&repo, state.join("worktrees")).unwrap().create("w1").unwrap().path;
        for file in ["a.txt", "b.txt", "new.txt"] {
            std::fs::write(path.join(file), "by the worker\n").unwrap();
        }
        let store = Store { dir: state.join("workers") };
        store.save(&Saved { grilling: false,
            worker_id: "w1".into(),
            path,
            repo,
            provider: "codex".into(),
            model: "m".into(),
            created_ms: 1,
            running: false,
            shown: Default::default(),
            covered: Default::default(),
            merged: ["b.txt".to_string()].into(),
            owner: None,
            conversation: None,
            part: Part::first(Some("tests"), ""),
        });
        let files = |only: &[&str]| work_to_merge(&state, "w1", only).unwrap().1.into_iter().map(|f| f.path).collect::<Vec<_>>();
        assert_eq!(files(&[]), ["a.txt", "new.txt"]);
        assert_eq!(files(&["new.txt"]), ["new.txt"]);
        assert_eq!(files(&["new.txt", "b.txt"]), ["a.txt", "new.txt"], "a name that is not there hides nothing");
        assert_eq!(work_to_merge(&state, "w2", &[]).map(|_| ()), None);
        let _ = std::fs::remove_dir_all(&state);
    }

    #[test]
    fn reports_are_persisted_and_outlive_the_worker_record() {
        let dir = std::env::temp_dir().join(format!("jev-reports-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = Store { dir: dir.join("workers") };
        store.save_report("w1-1", "full worker report");
        assert_eq!(store.read_report("w1-1").as_deref(), Some("full worker report"));
        let report_path = store.report_file("w1-1");
        assert!(report_path.is_file());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&report_path).unwrap().permissions().mode() & 0o777, 0o600);
        }
        store.remove("w1-1");
        assert_eq!(store.read_report("w1-1").as_deref(), Some("full worker report"));
        store.save_report("../evil", "nope");
        assert_eq!(store.read_report("../evil"), None);
        assert!(!dir.join("evil.md").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
