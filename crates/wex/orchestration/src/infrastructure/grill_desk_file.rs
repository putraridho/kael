//! The [`GrillDesk`] kept in files under `<state dir>/workers/desk/<conversation>`, so Kael and
//! the delegate server (separate processes, on any platform) need nothing but the state
//! directory:
//!
//! - `kael.attended`: written by Kael while it is there to ask the person: the keys of
//!   the questions it is asking, one to a line.
//! - `<worker>.asks`: the key of the question that worker's merge waits for.
//! - `<key>.decision`: `yes` or `no`, the person's answer to whether to grill. What a key has
//!   after a `-` says more about the question, and is no part of the name.
//! - `<worker>.stuck` and `<worker>.answer`: work that ran out of rounds, and what to do with it.
//! - `<time>-<n>.news`: what one grilling came to, removed once read.
//! - `<time>-<n>.skipped`: a worker's call that auto mode skipped. It stays when it is read, since
//!   each window open on the conversation lists it.
//! - `kael.read`: the last of those that some window has read, where a new window begins.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use kael_backend::auto_skip::{Skipped, Why};
use serde_json::{json, Value};

use crate::application::ports::GrillDesk;
use crate::domain::grilling::{Stuck, StuckAnswer};
use crate::infrastructure::worker_file::{conversation_folder, plain_id};
use crate::infrastructure::worker_mailbox_file::prune_old;

/// Kael counts as there while it touched its file this recently.
const FRESH: Duration = Duration::from_secs(5);
/// How long a conversation's folder is kept after its last file: 30 days.
const KEPT: Duration = Duration::from_secs(30 * 24 * 3600);

/// How many skipped calls a conversation keeps: the newest ones.
const SKIPPED_KEPT: usize = 200;

/// The desk of every conversation under one state directory, as one window of Kael sees it.
pub struct DeskFiles {
    root: PathBuf,
    /// By conversation: the skipped calls this window has read.
    read: Mutex<HashMap<String, HashSet<PathBuf>>>,
}

impl DeskFiles {
    #[must_use]
    pub fn new(state_dir: &Path) -> Self {
        Self { root: state_dir.join("workers").join("desk"), read: Mutex::default() }
    }

    fn dir(&self, conversation: &str) -> PathBuf {
        self.root.join(conversation_folder(Some(conversation)))
    }

    fn file(&self, conversation: &str, name: &str, ext: &str) -> Option<PathBuf> {
        plain_id(name).then(|| self.dir(conversation).join(format!("{name}.{ext}")))
    }

    fn write(&self, conversation: &str, name: &str, ext: &str, text: &str) {
        let Some(path) = self.file(conversation, name, ext) else { return };
        let dir = self.dir(conversation);
        if !dir.is_dir() {
            prune_old(&self.root, KEPT);
            if fs::create_dir_all(&dir).is_err() {
                return;
            }
        }
        let tmp = path.with_extension(format!("{ext}.tmp"));
        if fs::write(&tmp, text).is_ok() && fs::rename(&tmp, &path).is_err() {
            let _ = fs::remove_file(&tmp);
        }
    }

    fn read(&self, conversation: &str, name: &str, ext: &str) -> Option<String> {
        fs::read_to_string(self.file(conversation, name, ext)?).ok()
    }

    fn drop_file(&self, conversation: &str, name: &str, ext: &str) {
        if let Some(path) = self.file(conversation, name, ext) {
            let _ = fs::remove_file(path);
        }
    }

    /// Keep `text` under a name of its own, so that what is kept with `ext` sorts by age.
    fn append(&self, conversation: &str, ext: &str, text: &str) {
        static NTH: AtomicU64 = AtomicU64::new(0);
        let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos());
        let name = format!("{nanos:024}-{}-{:06}", std::process::id(), NTH.fetch_add(1, Ordering::SeqCst));
        self.write(conversation, &name, ext, text);
    }

    /// What was kept with `ext`, oldest first, taken.
    fn drain(&self, conversation: &str, ext: &str) -> Vec<String> {
        let take = |path: &PathBuf| {
            let text = fs::read_to_string(path).ok()?;
            fs::remove_file(path).ok()?;
            Some(text)
        };
        self.list(conversation, ext).iter().filter_map(take).collect()
    }

    /// The files of `conversation` with the extension `ext`, by name.
    fn list(&self, conversation: &str, ext: &str) -> Vec<PathBuf> {
        let entries = fs::read_dir(self.dir(conversation)).into_iter().flatten().flatten();
        let mut paths: Vec<PathBuf> = entries.map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == ext)).collect();
        paths.sort();
        paths
    }
}

fn encode(s: &Stuck) -> String {
    json!({ "worker": s.worker_id, "builder": s.builder, "part": s.part, "reviewer": s.reviewer, "rounds": s.rounds, "wrong": s.wrong }).to_string()
}

fn decode(text: &str) -> Option<Stuck> {
    let v: Value = serde_json::from_str(text).ok()?;
    let word = |key: &str| v.get(key).and_then(Value::as_str).unwrap_or_default().to_string();
    let wrong = v.get("wrong")?.as_array()?.iter().filter_map(Value::as_str).map(String::from).collect();
    Some(Stuck { worker_id: v.get("worker")?.as_str()?.to_string(), builder: word("builder"), part: word("part"), reviewer: word("reviewer"), rounds: v.get("rounds").and_then(Value::as_u64).unwrap_or(0) as u32, wrong })
}

const WHYS: [(Why, &str); 5] =
    [(Why::Secret, "secret"), (Why::RunsLater, "runs_later"), (Why::CannotUndo, "cannot_undo"), (Why::NeedsPerson, "needs_person"), (Why::LeavesCopy, "leaves_copy")];

fn encode_skipped(s: &Skipped) -> String {
    let why = WHYS.iter().find(|(why, _)| *why == s.why).map_or("", |(_, word)| word);
    json!({ "tool": s.tool, "summary": s.summary, "why": why, "what": s.what, "worker": s.worker }).to_string()
}

/// The call itself is not kept: a worker's cannot be run from the list ([`Skipped::can_run`]). A
/// reason that only a newer Kael knows still says what the call would do.
fn decode_skipped(text: &str) -> Option<Skipped> {
    let v: Value = serde_json::from_str(text).ok()?;
    let word = |key: &str| v.get(key).and_then(Value::as_str);
    let mut skipped = Skipped::request(word("tool")?, word("summary")?);
    skipped.why = WHYS.iter().find(|(_, name)| Some(*name) == word("why")).map_or(Why::CannotUndo, |(why, _)| *why);
    skipped.what = word("what")?.to_string();
    skipped.worker = word("worker").map(String::from);
    Some(skipped)
}

/// The workers' calls that auto mode skipped in `conversation` and this program has not taken yet,
/// oldest first, for the list the person sees.
#[must_use]
pub fn take_skipped(state_dir: &Path, conversation: &str) -> Vec<Skipped> {
    static WINDOW: Mutex<Option<HashMap<PathBuf, DeskFiles>>> = Mutex::new(None);
    let mut desks = WINDOW.lock().unwrap_or_else(PoisonError::into_inner);
    desks.get_or_insert_default().entry(state_dir.to_path_buf()).or_insert_with(|| DeskFiles::new(state_dir)).take_skipped(conversation)
}

/// The name an answer is kept under: one question may be put with different details.
fn question_of(key: &str) -> &str {
    key.split_once('-').map_or(key, |(question, _)| question)
}

impl GrillDesk for DeskFiles {
    fn attend(&self, conversation: &str, asking: &[&str]) {
        self.write(conversation, "kael", "attended", &asking.join("\n"));
    }

    fn attended(&self, conversation: &str) -> bool {
        let touched = self.file(conversation, "kael", "attended").and_then(|p| fs::metadata(p).ok()?.modified().ok());
        touched.is_some_and(|at| at.elapsed().unwrap_or_default() < FRESH)
    }

    fn asking(&self, conversation: &str, key: &str) -> bool {
        self.attended(conversation) && self.read(conversation, "kael", "attended").is_some_and(|asked| asked.lines().any(|asked| asked == key))
    }

    fn ask(&self, conversation: &str, worker: &str, key: &str) {
        self.write(conversation, worker, "asks", key);
    }

    fn unask(&self, conversation: &str, worker: &str) {
        self.drop_file(conversation, worker, "asks");
    }

    fn unanswered(&self, conversation: &str) -> Vec<(String, String)> {
        let read = |path: &PathBuf| Some((path.file_stem()?.to_str()?.to_string(), fs::read_to_string(path).ok()?.trim().to_string()));
        self.list(conversation, "asks").iter().filter_map(read).filter(|(_, key)| plain_id(key) && self.decision(conversation, key).is_none()).collect()
    }

    fn decide(&self, conversation: &str, key: &str, grill: bool) {
        self.write(conversation, question_of(key), "decision", if grill { "yes" } else { "no" });
    }

    fn decision(&self, conversation: &str, key: &str) -> Option<bool> {
        match self.read(conversation, question_of(key), "decision")?.trim() {
            "yes" => Some(true),
            "no" => Some(false),
            _ => None,
        }
    }

    fn put(&self, conversation: &str, stuck: &Stuck) {
        self.drop_file(conversation, &stuck.worker_id, "answer");
        self.write(conversation, &stuck.worker_id, "stuck", &encode(stuck));
    }

    fn waiting(&self, conversation: &str) -> Vec<Stuck> {
        let unanswered = |s: &Stuck| self.read(conversation, &s.worker_id, "answer").is_none();
        self.list(conversation, "stuck").iter().filter_map(|p| decode(&fs::read_to_string(p).ok()?)).filter(unanswered).collect()
    }

    fn answer(&self, conversation: &str, worker: &str, answer: StuckAnswer) {
        self.write(conversation, worker, "answer", answer.word());
    }

    fn take_answer(&self, conversation: &str, worker: &str) -> Option<StuckAnswer> {
        let answer = StuckAnswer::parse(&self.read(conversation, worker, "answer")?)?;
        self.withdraw(conversation, worker);
        Some(answer)
    }

    fn withdraw(&self, conversation: &str, worker: &str) {
        self.drop_file(conversation, worker, "stuck");
        self.drop_file(conversation, worker, "answer");
    }

    fn tell(&self, conversation: &str, news: &str) {
        self.append(conversation, "news", news);
    }

    fn take_news(&self, conversation: &str) -> Vec<String> {
        self.drain(conversation, "news")
    }

    fn skipped(&self, conversation: &str, skipped: &Skipped) {
        self.append(conversation, "skipped", &encode_skipped(skipped));
        let there = self.list(conversation, "skipped");
        for old in &there[..there.len().saturating_sub(SKIPPED_KEPT)] {
            let _ = fs::remove_file(old);
        }
    }

    fn take_skipped(&self, conversation: &str) -> Vec<Skipped> {
        let there = self.list(conversation, "skipped");
        let mut read = self.read.lock().unwrap_or_else(PoisonError::into_inner);
        let seen = read.entry(conversation.to_string()).or_insert_with(|| {
            let last = self.read(conversation, "kael", "read").unwrap_or_default();
            there.iter().filter(|path| path.file_stem().is_some_and(|name| name.to_string_lossy().as_ref() <= last.trim())).cloned().collect()
        });
        let new: Vec<&PathBuf> = there.iter().filter(|path| !seen.contains(*path)).collect();
        let taken = new.iter().filter_map(|path| decode_skipped(&fs::read_to_string(path).ok()?)).collect();
        if let Some(name) = new.last().and_then(|path| path.file_stem()) {
            self.write(conversation, "kael", "read", &name.to_string_lossy());
        }
        *seen = there.into_iter().collect();
        taken
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kael_testkit::scratch_dir::unique_scratch_dir;

    fn stuck(worker: &str) -> Stuck {
        Stuck { worker_id: worker.into(), builder: "w1".into(), part: "login".into(), reviewer: "w2".into(), rounds: 3, wrong: vec!["an empty name \"\" logs in".into()] }
    }

    #[test]
    fn a_decision_is_one_conversations_and_one_turns() {
        let state = unique_scratch_dir("desk", "decision");
        let desk = DeskFiles::new(&state);
        assert_eq!(desk.decision("a", "10"), None);
        desk.decide("a", "10", true);
        desk.decide("a", "11", false);
        assert_eq!((desk.decision("a", "10"), desk.decision("a", "11")), (Some(true), Some(false)));
        assert_eq!(desk.decision("b", "10"), None);
        desk.ask("a", "w1", "12");
        desk.ask("a", "w2", "11");
        assert_eq!(desk.unanswered("a"), [("w1".to_string(), "12".to_string())], "11 has its answer");
        assert!(desk.unanswered("b").is_empty());
        desk.ask("a", "w3", "11-low");
        assert_eq!(desk.unanswered("a").len(), 1, "the same question with more said about it has the same answer");
        desk.unask("a", "w1");
        assert!(desk.unanswered("a").is_empty());
        desk.decide("a", "../../x", true);
        assert_eq!(desk.decision("a", "../../x"), None, "a key never leaves the folder");
        let _ = fs::remove_dir_all(&state);
    }

    #[test]
    fn stuck_work_waits_until_it_is_answered_and_the_answer_is_taken_once() {
        let state = unique_scratch_dir("desk", "stuck");
        let desk = DeskFiles::new(&state);
        desk.put("a", &stuck("w1_2_3-1"));
        assert_eq!(desk.waiting("a"), [stuck("w1_2_3-1")]);
        assert_eq!(desk.take_answer("a", "w1_2_3-1"), None);
        desk.answer("a", "w1_2_3-1", StuckAnswer::KeepFixing);
        assert!(desk.waiting("a").is_empty(), "answered, so not asked again");
        assert_eq!(DeskFiles::new(&state).take_answer("a", "w1_2_3-1"), Some(StuckAnswer::KeepFixing));
        assert_eq!(desk.take_answer("a", "w1_2_3-1"), None);
        desk.answer("a", "w1_2_3-1", StuckAnswer::Drop);
        desk.put("a", &stuck("w1_2_3-1"));
        assert_eq!(desk.take_answer("a", "w1_2_3-1"), None, "an old answer is not one to the new question");
        let _ = fs::remove_dir_all(&state);
    }

    #[test]
    fn a_workers_skipped_call_reads_back_as_it_was_and_once() {
        let state = unique_scratch_dir("desk", "skipped");
        let desk = DeskFiles::new(&state);
        let skipped: Vec<Skipped> = WHYS
            .iter()
            .map(|(why, word)| {
                let mut s = Skipped::request("Bash", &format!("echo \"{word}\"")).by_worker("Release");
                (s.why, s.what) = (*why, "publishes a package".into());
                s
            })
            .collect();
        skipped.iter().for_each(|s| desk.skipped("a", s));
        assert!(take_skipped(&state, "b").is_empty() && desk.take_news("a").is_empty());
        assert_eq!(take_skipped(&state, "a"), skipped);
        assert!(take_skipped(&state, "a").is_empty());
        let _ = fs::remove_dir_all(&state);
    }

    #[test]
    fn every_window_lists_a_skipped_call_and_one_opened_later_only_what_is_new() {
        let state = unique_scratch_dir("desk", "windows");
        let (one, two) = (DeskFiles::new(&state), DeskFiles::new(&state));
        assert!(one.take_skipped("a").is_empty() && two.take_skipped("a").is_empty());
        let publish = Skipped::request("Bash", "npm publish").by_worker("Release");
        one.skipped("a", &publish);
        assert_eq!((one.take_skipped("a").len(), two.take_skipped("a").len()), (1, 1));
        assert!(one.take_skipped("a").is_empty() && two.take_skipped("a").is_empty(), "each once");
        let later = DeskFiles::new(&state);
        assert!(later.take_skipped("a").is_empty(), "the person has seen it");
        one.append("a", "skipped", r#"{"tool":"Bash","summary":"x","why":"of a newer Kael","what":"does x","worker":"W"}"#);
        let new = later.take_skipped("a");
        assert_eq!(new.iter().map(|s| (s.what.as_str(), s.can_run())).collect::<Vec<_>>(), [("does x", false)]);
        for _ in 0..SKIPPED_KEPT + 5 {
            one.skipped("a", &publish);
        }
        assert_eq!(later.take_skipped("a").len(), SKIPPED_KEPT);
        let _ = fs::remove_dir_all(&state);
    }

    #[test]
    fn news_is_read_once_in_order_and_attendance_is_fresh() {
        let state = unique_scratch_dir("desk", "news");
        let desk = DeskFiles::new(&state);
        assert!(!desk.attended("a"));
        desk.attend("a", &[]);
        assert!(desk.attended("a") && !desk.attended("b") && !desk.asking("a", "10"));
        desk.attend("a", &["10"]);
        assert!(desk.asking("a", "10") && !desk.asking("a", "11"));
        desk.tell("a", "first");
        desk.tell("a", "second");
        assert_eq!(desk.take_news("a"), ["first", "second"]);
        assert!(desk.take_news("a").is_empty());
        let _ = fs::remove_dir_all(&state);
    }
}
