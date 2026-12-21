//! The [`Pilot`] kept in files under `<state dir>/workers/pilot`, so Kael and the delegate
//! server (separate processes, on any platform) need nothing but the state directory:
//!
//! - `<id>.in`: what the person sent the worker, one [`PilotMessage`] a line. Kael
//!   appends; the server reads on from where it stopped.
//! - `<id>.ask`: the question the worker has for the person, while there is one.
//! - `<id>.watch`: touched by Kael every second while the person has the worker open.

use std::collections::HashMap;
use std::fs;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

use serde_json::{json, Value};

use crate::application::ports::Pilot;
use crate::domain::worker_pilot::{PilotMessage, PilotQuestion, UNWATCHED_GRACE};
use crate::infrastructure::worker_file::plain_id;

/// A worker counts as watched while Kael touched its watch file this recently.
pub const WATCH_FRESH: Duration = Duration::from_secs(5);
/// The most of an inbox read at one look. A line longer than this (nothing a person types
/// comes near it) is skipped, so what was sent after it still arrives.
const READ_AT_MOST: u64 = 256 * 1024;

/// Where the pilot files of the workers under `state_dir` live.
#[must_use]
pub fn pilot_dir(state_dir: &Path) -> PathBuf {
    state_dir.join("workers").join("pilot")
}

fn file(dir: &Path, id: &str, ext: &str) -> Option<PathBuf> {
    plain_id(id).then(|| dir.join(format!("{id}.{ext}")))
}

/// One line of the inbox (without the newline).
#[must_use]
pub fn encode_message(message: &PilotMessage) -> String {
    match message {
        PilotMessage::Say(text) => json!({ "say": text }),
        PilotMessage::Stop => json!({ "stop": true }),
        PilotMessage::Restart => json!({ "restart": true }),
        PilotMessage::Answer { question, allow } => json!({ "answer": question, "allow": allow }),
    }
    .to_string()
}

/// A line of the inbox; `None` for a line that is not a message (torn, or from a later
/// version), which is skipped.
#[must_use]
pub fn decode_message(line: &str) -> Option<PilotMessage> {
    let v: Value = serde_json::from_str(line.trim()).ok()?;
    if let Some(text) = v.get("say").and_then(Value::as_str) {
        return (!text.trim().is_empty()).then(|| PilotMessage::Say(text.to_string()));
    }
    if v.get("stop").and_then(Value::as_bool) == Some(true) {
        return Some(PilotMessage::Stop);
    }
    if v.get("restart").and_then(Value::as_bool) == Some(true) {
        return Some(PilotMessage::Restart);
    }
    let question = v.get("answer")?.as_u64()?;
    let allow = v.get("allow")?.as_bool()?;
    Some(PilotMessage::Answer { question, allow })
}

fn encode_question(q: &PilotQuestion) -> String {
    json!({ "n": q.number, "tool": q.tool, "detail": q.detail }).to_string()
}

fn decode_question(text: &str) -> Option<PilotQuestion> {
    let v: Value = serde_json::from_str(text.trim()).ok()?;
    Some(PilotQuestion {
        number: v.get("n")?.as_u64()?,
        tool: v.get("tool")?.as_str()?.to_string(),
        detail: v.get("detail").and_then(Value::as_str).unwrap_or_default().to_string(),
    })
}

/// The server's side.
pub struct FilePilot {
    dir: PathBuf,
    /// How far each worker's inbox has been read.
    read: Mutex<HashMap<String, u64>>,
}

impl FilePilot {
    #[must_use]
    pub fn new(state_dir: &Path) -> Self {
        Self { dir: pilot_dir(state_dir), read: Mutex::new(HashMap::new()) }
    }
}

impl Pilot for FilePilot {
    fn take(&self, id: &str) -> Vec<PilotMessage> {
        let Some(path) = file(&self.dir, id, "in") else { return Vec::new() };
        let Ok(mut f) = fs::File::open(&path) else { return Vec::new() };
        let mut read = self.read.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let len = f.metadata().map_or(0, |m| m.len());
        let from = read.get(id).copied().filter(|&at| at <= len).unwrap_or(0);
        if from == len || f.seek(SeekFrom::Start(from)).is_err() {
            return Vec::new();
        }
        let mut bytes = Vec::new();
        if (&mut f).take(READ_AT_MOST).read_to_end(&mut bytes).is_err() {
            return Vec::new();
        }
        let Some(end) = bytes.iter().rposition(|&b| b == b'\n') else {
            if bytes.len() as u64 >= READ_AT_MOST {
                read.insert(id.to_string(), from + bytes.len() as u64);
            }
            return Vec::new();
        };
        read.insert(id.to_string(), from + end as u64 + 1);
        String::from_utf8_lossy(&bytes[..end]).lines().filter_map(decode_message).collect()
    }

    fn watched(&self, id: &str) -> bool {
        file(&self.dir, id, "watch").is_some_and(|p| fresh(&p))
    }

    fn ask(&self, id: &str, question: &PilotQuestion) {
        let Some(path) = file(&self.dir, id, "ask") else { return };
        let _ = fs::create_dir_all(&self.dir);
        let tmp = path.with_extension("ask.tmp");
        if fs::write(&tmp, encode_question(question)).is_ok() {
            let _ = fs::rename(&tmp, &path);
        }
    }

    fn clear_question(&self, id: &str) {
        if let Some(p) = file(&self.dir, id, "ask") {
            let _ = fs::remove_file(p);
        }
    }

    fn open(&self, id: &str) {
        if let Some(p) = file(&self.dir, id, "open") {
            let _ = fs::create_dir_all(&self.dir);
            let _ = fs::write(p, b"");
        }
    }

    fn finish(&self, id: &str) {
        for ext in ["open", "in", "ask", "watch"] {
            if let Some(p) = file(&self.dir, id, ext) {
                let _ = fs::remove_file(p);
            }
        }
        self.read.lock().unwrap_or_else(std::sync::PoisonError::into_inner).remove(id);
    }
}

fn fresh(path: &Path) -> bool {
    let Ok(at) = fs::metadata(path).and_then(|m| m.modified()) else { return false };
    SystemTime::now().duration_since(at).map_or(true, |age| age <= WATCH_FRESH)
}

/// Kael's side: send worker `id` (under `state_dir`) a message.
///
/// # Errors
/// When the inbox cannot be written, and [`std::io::ErrorKind::NotConnected`] when the worker's
/// run is not taking messages (not begun, or over): then nothing is left behind.
pub fn send(state_dir: &Path, id: &str, message: &PilotMessage) -> std::io::Result<()> {
    let dir = pilot_dir(state_dir);
    let (Some(path), Some(open)) = (file(&dir, id, "in"), file(&dir, id, "open")) else { return Err(std::io::Error::other("not a worker id")) };
    let closed = || std::io::Error::new(std::io::ErrorKind::NotConnected, "its run is not taking messages");
    if !open.exists() {
        return Err(closed());
    }
    let mut f = fs::OpenOptions::new().create(true).append(true).open(&path)?;
    f.write_all(format!("{}\n", encode_message(message)).as_bytes())?;
    if !open.exists() {
        let _ = fs::remove_file(&path);
        return Err(closed());
    }
    Ok(())
}

/// Kael's side: the question worker `id` has for the person, if any.
#[must_use]
pub fn question(state_dir: &Path, id: &str) -> Option<PilotQuestion> {
    let path = file(&pilot_dir(state_dir), id, "ask")?;
    decode_question(&fs::read_to_string(path).ok()?)
}

/// Kael's side: how long until worker `id`'s rules answer its question if nobody opens
/// it: [`WATCH_FRESH`] and then [`UNWATCHED_GRACE`] after Kael last watched it. `None`
/// when it was never watched (it cannot have asked then).
#[must_use]
pub fn answers_in(state_dir: &Path, id: &str) -> Option<Duration> {
    let path = file(&pilot_dir(state_dir), id, "watch")?;
    let at = fs::metadata(path).and_then(|m| m.modified()).ok()?;
    let since = SystemTime::now().duration_since(at).unwrap_or_default();
    Some((WATCH_FRESH + UNWATCHED_GRACE).saturating_sub(since))
}

/// Kael's side: the person has worker `id` open (call about every second).
pub fn watching(state_dir: &Path, id: &str) {
    let dir = pilot_dir(state_dir);
    let Some(path) = file(&dir, id, "watch") else { return };
    let touch = || fs::OpenOptions::new().create(true).truncate(false).write(true).open(&path).and_then(|f| f.set_modified(SystemTime::now()));
    if touch().is_err() && fs::create_dir_all(&dir).is_ok() {
        let _ = touch();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("jev-pilot-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn every_message_survives_its_line_and_junk_is_skipped() {
        for m in [PilotMessage::Say("use \"the old\" parser\nplease".into()), PilotMessage::Stop, PilotMessage::Restart, PilotMessage::Answer { question: 3, allow: true }] {
            let line = encode_message(&m);
            assert!(!line.contains('\n'), "{line}");
            assert_eq!(decode_message(&line), Some(m));
        }
        for junk in ["", "{", r#"{"say":"  "}"#, r#"{"stop":false}"#, r#"{"answer":"x","allow":true}"#, r#"{"later":1}"#] {
            assert_eq!(decode_message(junk), None, "{junk}");
        }
    }

    #[test]
    fn messages_are_read_once_in_order_and_a_torn_line_waits() {
        let st = state("inbox");
        let pilot = FilePilot::new(&st);
        pilot.open("w1-1");
        assert!(pilot.take("w1-1").is_empty(), "no inbox yet");
        send(&st, "w1-1", &PilotMessage::Say("use the old parser".into())).unwrap();
        send(&st, "w1-1", &PilotMessage::Stop).unwrap();
        assert_eq!(pilot.take("w1-1"), vec![PilotMessage::Say("use the old parser".into()), PilotMessage::Stop]);
        assert!(pilot.take("w1-1").is_empty(), "read once");
        let mut f = fs::OpenOptions::new().append(true).open(pilot_dir(&st).join("w1-1.in")).unwrap();
        f.write_all(b"{\"restart\":tr").unwrap();
        assert!(pilot.take("w1-1").is_empty(), "half a line waits");
        f.write_all(b"ue}\n").unwrap();
        assert_eq!(pilot.take("w1-1"), vec![PilotMessage::Restart]);
        pilot.finish("w1-1");
        assert!(!pilot_dir(&st).join("w1-1.in").exists());
        assert!(send(&st, "../x", &PilotMessage::Stop).is_err());
        let late = send(&st, "w1-1", &PilotMessage::Say("too late".into())).unwrap_err();
        assert_eq!(late.kind(), std::io::ErrorKind::NotConnected, "a finished run takes nothing");
        assert!(!pilot_dir(&st).join("w1-1.in").exists(), "and nothing is left behind");
        let _ = fs::remove_dir_all(&st);
    }

    #[test]
    fn a_run_not_begun_takes_nothing_and_leaves_nothing() {
        let st = state("unopened");
        let err = send(&st, "w1-7", &PilotMessage::Stop).unwrap_err();
        assert_eq!(err.kind(), std::io::ErrorKind::NotConnected);
        assert!(!pilot_dir(&st).join("w1-7.in").exists());
        let _ = fs::remove_dir_all(&st);
    }

    #[test]
    fn a_question_shows_until_cleared_and_watching_is_fresh() {
        let st = state("ask");
        let pilot = FilePilot::new(&st);
        assert!(!pilot.watched("w1-2"));
        watching(&st, "w1-2");
        assert!(pilot.watched("w1-2"));
        let q = PilotQuestion { number: 1, tool: "Bash".into(), detail: "rm -rf target".into() };
        pilot.ask("w1-2", &q);
        assert_eq!(question(&st, "w1-2"), Some(q));
        pilot.clear_question("w1-2");
        assert_eq!(question(&st, "w1-2"), None);
        let _ = fs::remove_dir_all(&st);
    }

    #[test]
    fn an_overlong_line_is_skipped_and_what_follows_still_arrives() {
        let st = state("long");
        let pilot = FilePilot::new(&st);
        pilot.open("w1-3");
        send(&st, "w1-3", &PilotMessage::Say("first".into())).unwrap();
        assert_eq!(pilot.take("w1-3").len(), 1);
        let path = pilot_dir(&st).join("w1-3.in");
        let mut f = fs::OpenOptions::new().append(true).open(&path).unwrap();
        f.write_all(&vec![b'x'; READ_AT_MOST as usize + 10]).unwrap();
        f.write_all(b"\n").unwrap();
        drop(f);
        send(&st, "w1-3", &PilotMessage::Stop).unwrap();
        let mut got = Vec::new();
        for _ in 0..4 {
            got.extend(pilot.take("w1-3"));
        }
        assert_eq!(got, vec![PilotMessage::Stop], "the junk line is dropped, the stop is not");
        let _ = fs::remove_dir_all(&st);
    }

    #[test]
    fn a_big_inbox_is_read_a_piece_at_a_time_and_nothing_is_lost() {
        let st = state("big");
        let pilot = FilePilot::new(&st);
        pilot.open("w1-4");
        let say = "a".repeat(1000);
        for _ in 0..600 {
            send(&st, "w1-4", &PilotMessage::Say(say.clone())).unwrap();
        }
        let mut got = 0;
        let mut looks = 0;
        while got < 600 && looks < 10 {
            got += pilot.take("w1-4").len();
            looks += 1;
        }
        assert_eq!(got, 600, "past the old 1 MB stop, every message arrives");
        assert!(looks > 1, "more than one look for ~600 KB");
        let _ = fs::remove_dir_all(&st);
    }

    #[test]
    fn an_inbox_written_again_from_empty_is_read_from_its_start() {
        let st = state("again");
        let pilot = FilePilot::new(&st);
        pilot.open("w1-5");
        send(&st, "w1-5", &PilotMessage::Say("a long first message, read".into())).unwrap();
        assert_eq!(pilot.take("w1-5").len(), 1);
        fs::remove_file(pilot_dir(&st).join("w1-5.in")).unwrap();
        send(&st, "w1-5", &PilotMessage::Stop).unwrap();
        assert_eq!(pilot.take("w1-5"), vec![PilotMessage::Stop]);
        let _ = fs::remove_dir_all(&st);
    }

    #[test]
    fn watching_moves_the_watch_files_time_each_call() {
        let st = state("touch");
        watching(&st, "w1-6");
        let path = pilot_dir(&st).join("w1-6.watch");
        let old = SystemTime::now() - Duration::from_secs(60);
        fs::File::options().write(true).open(&path).unwrap().set_modified(old).unwrap();
        assert!(!FilePilot::new(&st).watched("w1-6"), "a minute old is stale");
        watching(&st, "w1-6");
        assert!(FilePilot::new(&st).watched("w1-6"));
        let _ = fs::remove_dir_all(&st);
    }

    #[test]
    fn a_question_is_answered_by_the_rules_a_grace_after_the_last_watch() {
        let st = state("grace");
        assert_eq!(answers_in(&st, "w1-8"), None, "never watched, never asked");
        watching(&st, "w1-8");
        let left = answers_in(&st, "w1-8").unwrap();
        assert!(left <= WATCH_FRESH + UNWATCHED_GRACE && left > UNWATCHED_GRACE, "{left:?}");
        let path = pilot_dir(&st).join("w1-8.watch");
        let set = |ago: u64| fs::File::options().write(true).open(&path).unwrap().set_modified(SystemTime::now() - Duration::from_secs(ago)).unwrap();
        set(20);
        let left = answers_in(&st, "w1-8").unwrap();
        assert!(left > Duration::from_secs(13) && left <= Duration::from_secs(15), "{left:?}");
        set(600);
        assert_eq!(answers_in(&st, "w1-8"), Some(Duration::ZERO), "long gone: the rules have answered");
        fs::File::options().write(true).open(&path).unwrap().set_modified(SystemTime::now() + Duration::from_secs(60)).unwrap();
        assert_eq!(answers_in(&st, "w1-8"), Some(WATCH_FRESH + UNWATCHED_GRACE), "a clock that ran ahead counts as just now");
        let _ = fs::remove_dir_all(&st);
    }
}
