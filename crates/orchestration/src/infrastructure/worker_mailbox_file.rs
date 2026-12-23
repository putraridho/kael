//! The [`Mailbox`] kept in files under `<state dir>/workers/mailbox/<conversation>`, so Kael and
//! the delegate servers (separate processes, on any platform) need nothing but the state
//! directory. Each conversation has its own folder: its planner reads only its own workers'
//! messages, and another conversation's messages never count toward its caps.
//!
//! - `log.jsonl`: every [`Envelope`] sent, one JSON line each, appended and never rewritten.
//! - `<name>.cursor`: how many bytes of the log `<name>` has taken, so a read returns only
//!   what is new to that recipient.

use std::fs;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{json, Value};

use crate::application::ports::Mailbox;
use crate::domain::worker_mailbox::{check, Envelope, Refused};
use crate::infrastructure::worker_file::{conversation_folder, plain_id};

/// The most of the log read at one look. A line longer than this (the domain caps a message
/// far below it) is skipped, so what was sent after it still arrives.
const READ_AT_MOST: u64 = 256 * 1024;

/// The most of the log [`Mailbox::log`] and a sender's count read.
const LOG_AT_MOST: u64 = 16 * 1024 * 1024;

/// How long a conversation's messages are kept after its last one: 30 days.
const KEPT: Duration = Duration::from_secs(30 * 24 * 3600);

/// Where the mailboxes of the conversations under `state_dir` live.
#[must_use]
pub fn mailbox_dir(state_dir: &Path) -> PathBuf {
    state_dir.join("workers").join("mailbox")
}

/// Remove from `root` what was last written longer ago than `kept`: the folders of old
/// conversations, and the files from before each conversation had its own.
pub(crate) fn prune_old(root: &Path, kept: Duration) {
    let Ok(entries) = fs::read_dir(root) else { return };
    let old = |path: &Path| {
        let written = |p: &Path| fs::metadata(p).and_then(|m| m.modified()).ok();
        let newest = fs::read_dir(path).into_iter().flatten().flatten().filter_map(|e| written(&e.path())).chain(written(path)).max();
        newest.and_then(|at| at.elapsed().ok()).is_some_and(|age| age > kept)
    };
    for path in entries.flatten().map(|e| e.path()).filter(|p| old(p)) {
        let _ = if path.is_dir() { fs::remove_dir_all(&path) } else { fs::remove_file(&path) };
    }
}

/// The mailbox of one conversation.
pub struct MailboxFiles {
    pub dir: PathBuf,
}

impl MailboxFiles {
    /// The mailbox of `conversation` (its saved session's key) under `state_dir`.
    #[must_use]
    pub fn new(state_dir: &Path, conversation: Option<&str>) -> Self {
        Self { dir: mailbox_dir(state_dir).join(conversation_folder(conversation)) }
    }

    fn log_file(&self) -> PathBuf {
        self.dir.join("log.jsonl")
    }

    fn cursor_file(&self, name: &str) -> Option<PathBuf> {
        plain_id(name).then(|| self.dir.join(format!("{name}.cursor")))
    }

    fn cursor(&self, name: &str, len: u64) -> u64 {
        let at = self.cursor_file(name).and_then(|path| fs::read_to_string(path).ok()).and_then(|text| text.trim().parse::<u64>().ok());
        at.filter(|&at| at <= len).unwrap_or(0)
    }

    fn set_cursor(&self, name: &str, at: u64) {
        let Some(path) = self.cursor_file(name) else { return };
        let tmp = path.with_extension("cursor.tmp");
        if fs::write(&tmp, at.to_string()).is_ok() && fs::rename(&tmp, &path).is_err() {
            let _ = fs::remove_file(&tmp);
        }
    }

    fn append(&self, message: &Envelope) {
        if !self.dir.is_dir() {
            if let Some(root) = self.dir.parent() {
                prune_old(root, KEPT);
            }
        }
        if fs::create_dir_all(&self.dir).is_err() {
            return;
        }
        let Ok(mut f) = fs::OpenOptions::new().read(true).append(true).create(true).open(self.log_file()) else { return };
        let mut line = String::new();
        if !ends_a_line(&mut f) {
            line.push('\n');
        }
        line.push_str(&encode(message));
        line.push('\n');
        let _ = f.write_all(line.as_bytes());
    }
}

fn ends_a_line(f: &mut fs::File) -> bool {
    let len = f.metadata().map_or(0, |m| m.len());
    let mut last = [b'\n'];
    len == 0 || (f.seek(SeekFrom::Start(len - 1)).is_ok() && f.read_exact(&mut last).is_ok() && last[0] == b'\n')
}

/// One line of the log (without the newline).
#[must_use]
pub fn encode(message: &Envelope) -> String {
    let mut line = json!({ "from": message.from, "to": message.to, "text": message.text, "sent_ms": message.sent_ms });
    if message.grilling {
        line["grilling"] = json!(true);
    }
    line.to_string()
}

/// A line of the log; `None` for a line that is not a message (torn, or from a later
/// version), which is skipped.
#[must_use]
pub fn decode(line: &str) -> Option<Envelope> {
    let v: Value = serde_json::from_str(line.trim()).ok()?;
    let text = |key: &str| v.get(key).and_then(Value::as_str).map(str::to_string);
    Some(Envelope { from: text("from")?, to: text("to")?, text: text("text")?, sent_ms: v.get("sent_ms")?.as_u64()?, grilling: v.get("grilling").and_then(Value::as_bool).unwrap_or(false) })
}

fn read_from(path: &Path, from: u64, at_most: u64) -> Option<(u64, Vec<u8>)> {
    let mut f = fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    let from = from.min(len);
    f.seek(SeekFrom::Start(from)).ok()?;
    let mut bytes = Vec::new();
    f.take(at_most).read_to_end(&mut bytes).ok()?;
    Some((from, bytes))
}

fn decode_all(bytes: &[u8]) -> Vec<Envelope> {
    String::from_utf8_lossy(bytes).lines().filter_map(decode).collect()
}

impl Mailbox for MailboxFiles {
    fn send(&self, message: &Envelope, known: &[String]) -> Result<(), Refused> {
        let log: Vec<Envelope> = self.log().into_iter().filter(|sent| !sent.grilling).collect();
        let sent = log.iter().filter(|sent| sent.from == message.from).count();
        check(&message.from, &message.to, &message.text, sent, log.len(), known)?;
        if !plain_id(&message.to) {
            return Err(Refused::UnknownRecipient);
        }
        self.append(message);
        Ok(())
    }

    fn post(&self, message: &Envelope) {
        self.append(message);
    }

    fn take(&self, to: &str) -> Vec<Envelope> {
        let Some(len) = fs::metadata(self.log_file()).ok().map(|m| m.len()) else { return Vec::new() };
        if self.cursor_file(to).is_none() {
            return Vec::new();
        }
        let from = self.cursor(to, len);
        let Some((from, bytes)) = read_from(&self.log_file(), from, READ_AT_MOST) else { return Vec::new() };
        let Some(end) = bytes.iter().rposition(|&b| b == b'\n') else {
            if bytes.len() as u64 >= READ_AT_MOST {
                self.set_cursor(to, from + bytes.len() as u64);
            }
            return Vec::new();
        };
        self.set_cursor(to, from + end as u64 + 1);
        decode_all(&bytes[..end]).into_iter().filter(|message| message.to == to).collect()
    }

    fn log(&self) -> Vec<Envelope> {
        read_from(&self.log_file(), 0, LOG_AT_MOST).map(|(_, bytes)| decode_all(&bytes)).unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::worker_mailbox::{MAX_SENT_IN_TOTAL, MAX_SENT_PER_SENDER, PLANNER};
    use kael_testkit::scratch_dir::unique_scratch_dir;

    fn mailbox(name: &str) -> (MailboxFiles, PathBuf) {
        let state = unique_scratch_dir("mailbox", name);
        (MailboxFiles::new(&state, Some("conv-a")), state)
    }

    fn known() -> Vec<String> {
        vec!["w1".into(), "w2".into()]
    }

    fn envelope(from: &str, to: &str, text: &str, sent_ms: u64) -> Envelope {
        Envelope { from: from.into(), to: to.into(), text: text.into(), sent_ms, grilling: false }
    }

    #[test]
    fn a_message_is_taken_once_with_its_words_intact() {
        let (mail, state) = mailbox("once");
        assert!(mail.take("w2").is_empty(), "no log yet");
        let message = envelope("w1", "w2", "use \"the id\"\nfield", 7);
        mail.send(&message, &known()).unwrap();
        assert_eq!(mail.take("w2"), vec![message]);
        assert!(mail.take("w2").is_empty(), "taken once");
        mail.send(&envelope("w1", "w2", "and one more", 8), &known()).unwrap();
        assert_eq!(mail.take("w2").len(), 1, "only what is new");
        let _ = fs::remove_dir_all(&state);
    }

    #[test]
    fn each_recipient_has_its_own_cursor_and_the_log_keeps_everything() {
        let (mail, state) = mailbox("cursors");
        mail.send(&envelope("w1", "w2", "first", 1), &known()).unwrap();
        mail.send(&envelope("w2", "w1", "second", 2), &known()).unwrap();
        mail.send(&envelope("w1", "w2", "third", 3), &known()).unwrap();
        let texts = |messages: Vec<Envelope>| messages.into_iter().map(|m| m.text).collect::<Vec<_>>();
        assert_eq!(texts(mail.take("w2")), ["first", "third"]);
        assert_eq!(texts(mail.take("w1")), ["second"], "w2's read did not move w1's");
        assert!(mail.take("w1").is_empty());
        assert_eq!(texts(mail.log()), ["first", "second", "third"], "reading takes nothing from the log");
        let _ = fs::remove_dir_all(&state);
    }

    #[test]
    fn a_second_handle_on_the_same_directory_shares_the_cursors() {
        let (mail, state) = mailbox("shared");
        mail.send(&envelope("w1", PLANNER, "done early", 1), &known()).unwrap();
        let other = MailboxFiles::new(&state, Some("conv-a"));
        assert_eq!(other.take(PLANNER).len(), 1);
        assert!(mail.take(PLANNER).is_empty(), "the other process already took it");
        let _ = fs::remove_dir_all(&state);
    }

    #[test]
    fn each_conversation_has_its_own_messages_and_its_own_caps() {
        let (mail, state) = mailbox("conversations");
        let other = MailboxFiles::new(&state, Some("conv-b"));
        mail.send(&envelope("w1", PLANNER, "a's news", 1), &known()).unwrap();
        assert!(other.take(PLANNER).is_empty(), "another conversation's planner does not read it");
        for n in 0..MAX_SENT_IN_TOTAL {
            let from = format!("w{}", n % 4 + 1);
            other.send(&envelope(&from, PLANNER, "ping", n as u64), &known()).unwrap();
        }
        assert_eq!(other.send(&envelope("w5", PLANNER, "ping", 99), &known()), Err(Refused::TeamCapReached));
        assert_eq!(mail.send(&envelope("w1", PLANNER, "still fine", 100), &known()), Ok(()), "b's messages do not use up a's");
        assert_eq!(mail.take(PLANNER).len(), 2);
        let odd = MailboxFiles::new(&state, Some("../../x"));
        assert!(odd.dir.starts_with(mailbox_dir(&state)) && odd.dir.parent() == Some(mailbox_dir(&state).as_path()), "{}", odd.dir.display());
        let _ = fs::remove_dir_all(&state);
    }

    #[test]
    fn a_grillings_messages_are_kept_and_never_use_up_the_caps() {
        let (mail, state) = mailbox("grilling");
        for n in 0..MAX_SENT_IN_TOTAL {
            mail.post(&Envelope { grilling: true, ..envelope("w2", "w1", "page 0 crashes", n as u64) });
        }
        assert_eq!(mail.send(&envelope("w2", "w1", "a question", 99), &known()), Ok(()));
        let got = mail.take("w1");
        assert_eq!(got.len(), MAX_SENT_IN_TOTAL + 1);
        assert!(got[0].grilling && !got[MAX_SENT_IN_TOTAL].grilling);
        let _ = fs::remove_dir_all(&state);
    }

    #[test]
    fn only_what_is_older_than_it_is_kept_goes() {
        let (mail, state) = mailbox("prune");
        mail.send(&envelope("w1", "w2", "hi", 1), &known()).unwrap();
        let root = mailbox_dir(&state);
        fs::write(root.join("log.jsonl"), "from before folders").unwrap();
        prune_old(&root, Duration::from_secs(3600));
        assert!(root.join("log.jsonl").exists() && mail.dir.exists());
        std::thread::sleep(Duration::from_millis(20));
        prune_old(&root, Duration::from_millis(1));
        assert!(!root.join("log.jsonl").exists() && !mail.dir.exists());
        let _ = fs::remove_dir_all(&state);
    }

    #[test]
    fn a_sender_past_the_cap_is_refused_and_others_are_not() {
        let (mail, state) = mailbox("cap");
        for n in 0..MAX_SENT_PER_SENDER {
            mail.send(&envelope("w1", "w2", "ping", n as u64), &known()).unwrap();
        }
        assert_eq!(mail.send(&envelope("w1", "w2", "ping", 99), &known()), Err(Refused::CapReached));
        assert_eq!(mail.log().len(), MAX_SENT_PER_SENDER, "the refused message is not kept");
        assert_eq!(mail.send(&envelope("w2", "w1", "ping", 100), &known()), Ok(()));
        let _ = fs::remove_dir_all(&state);
    }

    #[test]
    fn the_team_cap_stops_every_sender_and_keeps_the_log_at_the_cap() {
        let (mail, state) = mailbox("team-cap");
        let names: Vec<String> = (1..=4).map(|n| format!("w{n}")).collect();
        let mut sent = 0;
        'fill: for round in 0..MAX_SENT_PER_SENDER {
            for pair in names.windows(2) {
                if sent == MAX_SENT_IN_TOTAL {
                    break 'fill;
                }
                mail.send(&envelope(&pair[0], &pair[1], "ping", round as u64), &names).unwrap();
                sent += 1;
            }
        }
        assert_eq!(mail.log().len(), MAX_SENT_IN_TOTAL);
        assert_eq!(mail.send(&envelope("w4", "w1", "one more", 999), &names), Err(Refused::TeamCapReached));
        assert_eq!(mail.log().len(), MAX_SENT_IN_TOTAL, "the refused message is not kept");
        let _ = fs::remove_dir_all(&state);
    }

    #[test]
    fn what_the_domain_refuses_is_neither_logged_nor_delivered() {
        let (mail, state) = mailbox("refused");
        assert_eq!(mail.send(&envelope("w1", "w9", "hi", 1), &known()), Err(Refused::UnknownRecipient));
        assert_eq!(mail.send(&envelope("w1", "w1", "hi", 1), &known()), Err(Refused::ToSelf));
        assert_eq!(mail.send(&envelope("w1", "w2", " ", 1), &known()), Err(Refused::Empty));
        assert_eq!(mail.send(&envelope("w1", "../x", "hi", 1), &["../x".to_string()]), Err(Refused::UnknownRecipient));
        assert!(mail.log().is_empty());
        assert!(mail.take("w9").is_empty());
        let _ = fs::remove_dir_all(&state);
    }

    #[test]
    fn a_torn_or_junk_line_is_skipped_and_what_follows_still_arrives() {
        let (mail, state) = mailbox("torn");
        mail.send(&envelope("w1", "w2", "before", 1), &known()).unwrap();
        let mut f = fs::OpenOptions::new().append(true).open(mail.log_file()).unwrap();
        f.write_all(b"not json\n{\"from\":\"w1\",\"to\":\"w2\",\"te").unwrap();
        drop(f);
        assert_eq!(mail.take("w2").len(), 1, "the torn tail waits");
        mail.send(&envelope("w1", "w2", "after", 2), &known()).unwrap();
        let got = mail.take("w2");
        assert_eq!(got.len(), 1, "the torn line is gone, the new message is whole");
        assert_eq!(got[0].text, "after");
        assert_eq!(mail.log().len(), 2);
        let _ = fs::remove_dir_all(&state);
    }

    #[test]
    fn the_planner_takes_what_workers_sent_it() {
        let (mail, state) = mailbox("planner");
        mail.send(&envelope("w1", PLANNER, "blocked on the schema", 1), &known()).unwrap();
        mail.send(&envelope("w2", PLANNER, "done", 2), &known()).unwrap();
        mail.send(&envelope(PLANNER, "w1", "use the old one", 3), &known()).unwrap();
        let got = mail.take(PLANNER);
        assert_eq!(got.iter().map(|m| m.from.as_str()).collect::<Vec<_>>(), ["w1", "w2"]);
        assert_eq!(mail.take("w1").len(), 1, "the planner's own message reaches the worker");
        let _ = fs::remove_dir_all(&state);
    }

    #[test]
    fn a_log_written_again_from_empty_is_read_from_its_start() {
        let (mail, state) = mailbox("again");
        mail.send(&envelope("w1", "w2", "a long first message, read", 1), &known()).unwrap();
        assert_eq!(mail.take("w2").len(), 1);
        fs::remove_file(mail.log_file()).unwrap();
        mail.send(&envelope("w1", "w2", "hi", 2), &known()).unwrap();
        assert_eq!(mail.take("w2").len(), 1);
        let _ = fs::remove_dir_all(&state);
    }
}
