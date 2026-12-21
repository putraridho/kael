//! Which conversation changed which files, shared by every Kael process on the machine.
//!
//! Two conversations open in the same folder (two terminals, or one terminal and the
//! workers a daemon lands for another) change the same working tree. A turn tells its own
//! changes from the rest by snapshots taken around it, and a turn that ran a shell command
//! cannot tell them apart at all. So each conversation writes down the files it changed
//! (its edits, the workers it merged, what its undo put back), and a turn leaves out the
//! files another conversation claimed while it ran: they are shown as changed outside the
//! turn and `/undo` never touches them.
//!
//! The record is `<state>/claimed-changes.jsonl`, one line per claim:
//! `{"ts_ms": 1765500000000, "conversation": "1765500000000-4242", "files": ["/abs/a.rs"]}`.
//! It is advisory: a claim lost or never written only makes a turn list a file it did not
//! change, as it did before claims existed.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::application::host::Host;

/// The record's file name inside the state directory.
pub const FILE: &str = "claimed-changes.jsonl";
/// Past this size the record keeps only the last [`KEEP_MS`] of claims.
const COMPACT_BYTES: usize = 256 * 1024;
/// How long a claim matters: longer than any turn runs.
const KEEP_MS: u64 = 24 * 60 * 60 * 1000;

#[derive(Debug, Serialize, Deserialize)]
struct Claim {
    ts_ms: u64,
    conversation: String,
    files: Vec<PathBuf>,
}

/// Where the record is; `None` when there is no state directory.
pub fn path(host: &dyn Host) -> Option<PathBuf> {
    Some(host.state_dir()?.join(FILE))
}

/// Write down in `record` that `conversation` changed `files` (absolute paths) just now.
/// Nothing is written for no files or no conversation; never fails the caller.
pub fn claim(host: &dyn Host, record: &Path, conversation: &str, files: &[PathBuf]) {
    if files.is_empty() || conversation.is_empty() {
        return;
    }
    let now = host.now_ms();
    compact(host, record, now);
    let row = Claim { ts_ms: now, conversation: conversation.to_string(), files: files.to_vec() };
    if let Ok(line) = serde_json::to_string(&row) {
        host.append_line(&record.to_string_lossy(), &line);
    }
}

/// The files conversations other than `except` claimed in `record` at `since_ms` or later,
/// each once, in the order first claimed.
pub fn claimed_since(host: &dyn Host, record: &Path, since_ms: u64, except: &str) -> Vec<PathBuf> {
    let Ok(text) = host.read_text(record) else { return Vec::new() };
    let mut out: Vec<PathBuf> = Vec::new();
    for claim in text.lines().filter_map(|l| serde_json::from_str::<Claim>(l).ok()) {
        if claim.ts_ms < since_ms || claim.conversation == except {
            continue;
        }
        for file in claim.files {
            if !out.contains(&file) {
                out.push(file);
            }
        }
    }
    out
}

/// Drop claims older than [`KEEP_MS`] once the record has grown past [`COMPACT_BYTES`].
/// A claim another process appends while this one rewrites may be lost, which only costs
/// the advisory record one line.
fn compact(host: &dyn Host, record: &Path, now: u64) {
    let Ok(text) = host.read_text(record) else { return };
    if text.len() < COMPACT_BYTES {
        return;
    }
    let since = now.saturating_sub(KEEP_MS);
    let kept: String = text
        .lines()
        .filter(|l| serde_json::from_str::<Claim>(l).is_ok_and(|c| c.ts_ms >= since))
        .flat_map(|l| [l, "\n"])
        .collect();
    let _ = host.write_private(record, &kept);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    /// A host whose state directory lives in memory and whose clock is set by hand.
    #[derive(Default)]
    struct TestHost {
        disk: Mutex<std::collections::HashMap<PathBuf, String>>,
        now: Mutex<u64>,
    }

    impl TestHost {
        fn new() -> Self {
            Self::default()
        }
        fn at(&self, ms: u64) -> &Self {
            *self.now.lock().unwrap() = ms;
            self
        }
    }

    impl Host for TestHost {
        fn env(&self, _: &str) -> Option<String> {
            None
        }
        fn home(&self) -> Option<String> {
            None
        }
        fn process_id(&self) -> u32 {
            1
        }
        fn temp_dir(&self) -> PathBuf {
            PathBuf::from("/tmp")
        }
        fn now_ms(&self) -> u64 {
            *self.now.lock().unwrap()
        }
        fn state_dir(&self) -> Option<PathBuf> {
            Some(PathBuf::from("/state"))
        }
        fn read_text(&self, path: &Path) -> std::io::Result<String> {
            self.disk.lock().unwrap().get(path).cloned().ok_or_else(|| std::io::ErrorKind::NotFound.into())
        }
        fn exists(&self, path: &Path) -> bool {
            self.disk.lock().unwrap().keys().any(|p| p.starts_with(path))
        }
        fn write_private(&self, path: &Path, text: &str) -> std::io::Result<()> {
            self.disk.lock().unwrap().insert(path.to_path_buf(), text.to_string());
            Ok(())
        }
        fn write_private_under(&self, root: &Path, _: &[&str], name: &str, text: &str) -> std::io::Result<PathBuf> {
            let p = root.join(name);
            self.write_private(&p, text).map(|()| p)
        }
        fn append_line(&self, path: &str, text: &str) {
            let mut disk = self.disk.lock().unwrap();
            let file = disk.entry(PathBuf::from(path)).or_default();
            file.push_str(text);
            file.push('\n');
        }
        fn no_repo_programs(&self, _: &Path) -> Vec<String> {
            Vec::new()
        }
    }

    fn record() -> PathBuf {
        PathBuf::from("/state").join(FILE)
    }

    fn claim_at(host: &TestHost, ms: u64, conversation: &str, files: &[PathBuf]) {
        claim(host.at(ms), &record(), conversation, files);
    }

    fn files(names: &[&str]) -> Vec<PathBuf> {
        names.iter().map(PathBuf::from).collect()
    }

    #[test]
    fn a_turn_sees_only_other_conversations_claims_made_since_it_started() {
        let host = TestHost::new();
        claim_at(&host, 100, "a", &files(&["/r/old.rs"]));
        claim_at(&host, 200, "a", &files(&["/r/x.rs", "/r/y.rs"]));
        claim_at(&host, 250, "mine", &files(&["/r/mine.rs"]));
        claim_at(&host, 300, "b", &files(&["/r/y.rs", "/r/z.rs"]));
        assert_eq!(claimed_since(&host, &record(), 150, "mine"), files(&["/r/x.rs", "/r/y.rs", "/r/z.rs"]));
        assert!(claimed_since(&host, &record(), 301, "mine").is_empty());
    }

    #[test]
    fn nothing_is_written_for_no_files_or_no_conversation_and_a_broken_line_is_skipped() {
        let host = TestHost::new();
        claim_at(&host, 0, "a", &[]);
        claim_at(&host, 0, "", &files(&["/r/a.rs"]));
        assert!(host.read_text(&record()).is_err(), "no record was started");
        host.append_line(&record().to_string_lossy(), "{not json");
        claim_at(&host, 0, "a", &files(&["/r/a.rs"]));
        assert_eq!(claimed_since(&host, &record(), 0, "b"), files(&["/r/a.rs"]));
    }

    #[test]
    fn a_large_record_keeps_only_the_last_day() {
        let host = TestHost::new();
        let long: Vec<PathBuf> = (0..40).map(|i| PathBuf::from(format!("/r/{}/{i}.rs", "d".repeat(100)))).collect();
        for i in 0..60 {
            claim_at(&host, i, "old", &long);
        }
        claim_at(&host, KEEP_MS + 1_000, "new", &files(&["/r/fresh.rs"]));
        claim_at(&host, KEEP_MS + 2_000, "new", &files(&["/r/second.rs"]));
        let text = host.read_text(&record()).unwrap();
        assert!(text.len() < COMPACT_BYTES, "old claims were dropped");
        assert_eq!(claimed_since(&host, &record(), 0, "x"), files(&["/r/fresh.rs", "/r/second.rs"]));
    }
}
