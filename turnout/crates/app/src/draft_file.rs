//! Where messages not sent yet wait while Turnout is closed, so closing it, or a crash, never
//! throws typed text away: a small file beside the panel's, which only the person can read.
//!
//! Every Turnout window writes its own messages there, and leaves those of the others alone. A
//! window that opens takes over the ones whose window is gone.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use gpui::Context;
use serde_json::{json, Value};
use turnout_core::infrastructure::engine::{now_ms, still_runs};

use crate::choices::{mode_called, word_for};
use crate::drafts::{Draft, Slot};
use crate::window::Workspace;

/// How long the window waits, as it closes, for its messages to be written.
const AT_THE_END: Duration = Duration::from_secs(1);

/// Among how many of the newest chats one that had only begun is looked for, and how far apart the
/// window and the engine may say it was asked.
const BEGUN_AMONG: usize = 30;
const BEGUN_WITHIN_MS: u64 = 60_000;

/// How long one window waits for another that writes.
const LOCK_WAIT: Duration = Duration::from_millis(500);

type Messages = Vec<(Slot, Draft)>;

/// `messages` with those for the same chat put into one, in their order; blank ones go.
pub(crate) fn joined(messages: impl Iterator<Item = (Slot, Draft)>) -> Messages {
    let mut all: BTreeMap<Slot, Draft> = BTreeMap::new();
    for (slot, draft) in messages.filter(|(_, draft)| !draft.blank()) {
        all.entry(slot).or_default().add(draft);
    }
    all.into_iter().collect()
}

/// The messages of one window, and the process it runs in.
#[derive(Debug, Clone, PartialEq)]
struct Own {
    pid: u32,
    written_ms: u64,
    /// It wrote them as it closed: its process may still be ending.
    closed: bool,
    messages: Messages,
}

impl Own {
    fn parse(own: &Value) -> Option<Self> {
        let messages = own.get("messages")?.as_array()?;
        let messages: Option<Messages> = messages.iter().map(message).collect();
        Some(Self {
            pid: own.get("pid")?.as_u64()?.try_into().ok()?,
            written_ms: own.get("written_ms")?.as_u64()?,
            closed: own.get("closed").and_then(Value::as_bool).unwrap_or(false),
            messages: messages?,
        })
    }

    fn value(&self) -> Value {
        let messages = self.messages.iter().map(|(slot, draft)| {
            let (key, folder, begun) = match slot {
                Slot::Saved(key) => (Some(key), None, None),
                Slot::New(folder) => (None, Some(folder), None),
                Slot::Begun { folder, asked_ms, prompt } => (None, Some(folder), Some((asked_ms, prompt))),
            };
            json!({
                "key": key,
                "folder": folder,
                "asked_ms": begun.map(|(asked_ms, _)| asked_ms),
                "asked": begun.map(|(_, prompt)| prompt),
                "text": draft.text,
                "files": draft.files,
                "mode": draft.mode.map(|mode| word_for(&mode)),
            })
        });
        json!({
            "pid": self.pid,
            "written_ms": self.written_ms,
            "closed": self.closed,
            "messages": messages.collect::<Vec<_>>(),
        })
    }
}

fn message(value: &Value) -> Option<(Slot, Draft)> {
    let text = |name: &str| value.get(name).and_then(Value::as_str).map(str::to_owned);
    let slot = match (text("key"), text("folder")) {
        (Some(key), _) => Slot::Saved(key),
        (None, folder) => match (value.get("asked_ms").and_then(Value::as_u64), text("asked")) {
            (Some(asked_ms), Some(prompt)) => Slot::Begun { folder: folder?, asked_ms, prompt },
            _ => Slot::New(folder?),
        },
    };
    let files = value.get("files").and_then(Value::as_array).into_iter().flatten();
    let files = files.filter_map(Value::as_str).map(str::to_owned);
    Some((slot, Draft {
        text: text("text")?,
        files: files.collect(),
        mode: mode_called(value.get("mode")),
    }))
}

/// What `file` holds; nothing when there is none. One that is there but can't be read is an error,
/// or the next write would take the messages in it away.
///
/// Whether that was all of it, too: a damaged file, or one of a newer Turnout, holds more.
fn read(file: &Path) -> std::io::Result<(Vec<Own>, bool)> {
    let text = match std::fs::read(file) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok((Vec::new(), true)),
        Err(e) => return Err(e),
    };
    let all: Value = serde_json::from_slice(&text).unwrap_or_default();
    let windows = all.get("windows").and_then(Value::as_array);
    let own: Vec<Own> = windows.into_iter().flatten().filter_map(Own::parse).collect();
    let whole = windows.is_some_and(|windows| windows.len() == own.len());
    Ok((own, whole))
}

/// Puts `windows` in place of what `file` holds, whole, so it is never read half written.
///
/// With none left there is no file: that takes no room on a full disk.
fn replace(file: &Path, windows: &[Own]) -> std::io::Result<()> {
    use std::io::Write;
    if windows.is_empty() {
        return match std::fs::remove_file(file) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    }
    let new = file.with_extension("new");
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let windows: Vec<Value> = windows.iter().map(Own::value).collect();
    let mut to = options.open(&new)?;
    let wrote = to.write_all(json!({ "windows": windows }).to_string().as_bytes());
    let wrote = wrote.and_then(|()| to.sync_data()).and_then(|()| std::fs::rename(&new, file));
    if wrote.is_err() {
        let _ = std::fs::remove_file(new);
    }
    wrote
}

/// Waits for `lock`, a moment only: another window holds it no longer than a write takes.
fn wait_for(lock: &std::fs::File) -> std::io::Result<()> {
    let until = Instant::now() + LOCK_WAIT;
    loop {
        match lock.try_lock() {
            Ok(()) => return Ok(()),
            Err(std::fs::TryLockError::WouldBlock) if Instant::now() < until => {
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(e) => return Err(e.into()),
        }
    }
}

/// Changes what `file` holds, one window at a time, or one would write over what another did.
///
/// Of one with something in it that can't be made out, a copy is put aside first, for whoever wants
/// to look for their words in it: gives back where.
fn change(file: &Path, f: impl FnOnce(&mut Vec<Own>)) -> std::io::Result<Option<PathBuf>> {
    if let Some(folder) = file.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let lock = std::fs::File::create(file.with_extension("lock"))?;
    wait_for(&lock)?;
    let (was, whole) = read(file)?;
    let mut windows = was.clone();
    f(&mut windows);
    if whole && windows == was {
        return Ok(None);
    }
    let aside = file.with_extension(format!("broken-{}.json", now_ms()));
    if !whole {
        std::fs::copy(file, &aside)?;
    }
    let replaced = replace(file, &windows);
    if replaced.is_err() && !whole {
        // All of it is where it was.
        let _ = std::fs::remove_file(&aside);
    }
    replaced?;
    Ok((!whole).then_some(aside))
}

/// One write of a window's messages: `at` counts them, and `newest` is the count of the last one
/// asked for.
struct Write {
    at: u64,
    newest: Arc<AtomicU64>,
    closed: bool,
    messages: Messages,
}

/// Writes that the window of process `pid` has these messages now, unless newer ones were asked to
/// be written meanwhile: two writes may get here in either order.
///
/// Whether it did: `false` when it gave way. And where the file was put aside, as [`change`] has it.
fn write(file: &Path, pid: u32, written_ms: u64, write: Write) -> std::io::Result<(bool, Option<PathBuf>)> {
    let mut wrote = false;
    let aside = change(file, |windows| {
        if write.newest.load(Ordering::Acquire) != write.at {
            return;
        }
        wrote = true;
        windows.retain(|own| own.pid != pid);
        if !write.messages.is_empty() {
            windows.push(Own {
                pid,
                written_ms,
                closed: write.closed,
                messages: write.messages,
            });
        }
    })?;
    Ok((wrote, aside))
}

/// The messages of the windows that no longer `run`, which are the window's of process `pid` from
/// now on. When some of the file can't be made out, where it was put, too.
fn take_over(
    file: &Path,
    pid: u32,
    written_ms: u64,
    runs: impl Fn(&Own) -> bool,
) -> std::io::Result<(Messages, Option<PathBuf>)> {
    // Asked before the file is locked, as it takes a moment. A window that comes in between runs.
    let (mut gone, whole) = read(file)?;
    gone.retain(|own| own.pid == pid || own.closed || !runs(own));
    if whole && gone.is_empty() {
        return Ok((Vec::new(), None));
    }
    let mut ours = Vec::new();
    let aside = change(file, |windows| {
        let (left, others) = std::mem::take(windows)
            .into_iter()
            .partition(|own| gone.iter().any(|g| (g.pid, g.written_ms) == (own.pid, own.written_ms)));
        *windows = others;
        let left: Vec<Own> = left;
        ours = joined(left.into_iter().flat_map(|own| own.messages));
        if !ours.is_empty() {
            windows.push(Own {
                pid,
                written_ms,
                closed: false,
                messages: ours.clone(),
            });
        }
    })?;
    Ok((ours, aside))
}

/// Takes out what any window wrote for the chats saved under `keys`, which were deleted.
fn forget(file: &Path, keys: &[String]) -> std::io::Result<()> {
    if !file.exists() {
        return Ok(());
    }
    change(file, |windows| {
        for own in windows.iter_mut() {
            own.messages
                .retain(|(slot, _)| !matches!(slot, Slot::Saved(key) if keys.contains(key)));
        }
        windows.retain(|own| !own.messages.is_empty());
    })
    .map(drop)
}

/// Says where a file that couldn't be made out went.
fn put_aside(aside: &Path) -> String {
    format!("Some messages you hadn't sent couldn't be read. They may still be in {}.", aside.display())
}

/// What the window knows of its messages on file.
pub(crate) struct DraftFile {
    file: Option<PathBuf>,
    /// The ones written last.
    written: Messages,
    writing: bool,
    /// They changed while a write was on its way.
    changed: bool,
    /// The last try to write them failed, and that was said.
    said: bool,
    /// How many writes were asked for.
    newest: Arc<AtomicU64>,
}

impl DraftFile {
    /// The one beside Turnout's settings.
    pub(crate) fn usual() -> Self {
        Self::new(crate::settings::folder().map(|folder| folder.join("drafts.json")))
    }

    /// The one at `file`; with none, messages last as long as the window.
    pub(crate) fn new(file: Option<PathBuf>) -> Self {
        Self {
            file,
            written: Vec::new(),
            writing: false,
            changed: false,
            said: false,
            newest: Arc::default(),
        }
    }

    /// The write of `messages`, which every one before it gives way to.
    fn next(&self, messages: Messages) -> Write {
        Write {
            at: self.newest.fetch_add(1, Ordering::AcqRel).saturating_add(1),
            newest: self.newest.clone(),
            closed: false,
            messages,
        }
    }
}

impl Workspace {
    /// The window opens: the messages a window that is gone left unsent are back, the one for a
    /// new chat in this folder in the message box.
    pub(crate) fn bring_back_drafts(&mut self, cx: &mut Context<Self>) {
        let Some(file) = self.draft_file.file.clone() else {
            return;
        };
        let runs = |own: &Own| still_runs(own.pid, own.written_ms);
        let ours = match take_over(&file, std::process::id(), now_ms(), runs) {
            Ok((ours, aside)) => {
                if let Some(aside) = aside {
                    self.notice = Some(put_aside(&aside));
                }
                ours
            }
            Err(e) => {
                self.notice = Some(format!("Couldn't bring back the messages you hadn't sent: {e}."));
                return;
            }
        };
        self.draft_file.written.clone_from(&ours);
        let ours = self.each_in_its_chat(ours);
        let mut gone = Vec::new();
        for (slot, mut draft) in ours {
            // One pasted long ago may be: those are in the system's temporary folder.
            draft.files.retain(|file| {
                let there = Path::new(file).exists();
                if !there {
                    gone.push(file.rsplit(['/', '\\']).next().unwrap_or(file).to_owned());
                }
                there
            });
            self.drafts.keep(slot, draft);
        }
        if !gone.is_empty() && self.notice.is_none() {
            self.notice = Some(format!("Attached to a message you hadn't sent, but gone from this computer: {}.", gone.join(", ")));
        }
        let draft = self.drafts.take(&Slot::New(self.session.folder.clone()));
        if draft.blank() {
            return;
        }
        if let Some(mode) = draft.mode {
            self.session.set_mode(mode);
            self.session.mode_picked = true;
        }
        self.composer.update(cx, |area, cx| area.set_text(&draft.text, cx));
        self.attachments = draft.files;
    }

    /// `messages` with those for a chat that had only begun put in that chat, if it was saved, and
    /// without those for a chat that isn't there any more.
    fn each_in_its_chat(&self, messages: Messages) -> Messages {
        let rows = match messages.iter().any(|(slot, _)| !matches!(slot, Slot::New(_))) {
            true => self.history.sessions(BEGUN_AMONG),
            false => Vec::new(),
        };
        // How long after `asked_ms` the chat under `key` was asked `prompt` first, if it was.
        let after = |key: &str, asked_ms: u64, prompt: &str| {
            let turns = self.history.open(key, None)?.conversation.turns;
            let first = turns.iter().next()?;
            let files = first.prompt.trim().strip_prefix(prompt.trim())?;
            let same = files.is_empty() || files.trim_start().starts_with("Attached files:");
            Some(first.asked_ms.abs_diff(asked_ms)).filter(|apart| same && *apart < BEGUN_WITHIN_MS)
        };
        let real = |folder: &str| std::fs::canonicalize(folder).unwrap_or_else(|_| folder.into());
        let begun = |folder: &str, asked_ms: u64, prompt: &str| {
            let there = real(folder);
            let all = rows.iter().filter(|row| row.saved_ms >= asked_ms && real(&row.folder) == there);
            let its = all.filter_map(|row| Some((after(&row.key, asked_ms, prompt)?, &row.key)));
            its.min().map(|(_, key)| key.clone())
        };
        let its = messages.into_iter().filter_map(|(slot, draft)| {
            let slot = match slot {
                Slot::Begun { folder, asked_ms, prompt } => match begun(&folder, asked_ms, &prompt) {
                    Some(key) => Slot::Saved(key),
                    None => Slot::New(folder),
                },
                Slot::Saved(key) if self.history.deleted(&key) => return None,
                slot => slot,
            };
            Some((slot, draft))
        });
        joined(its)
    }

    /// Writes the messages not sent yet down, off the UI thread, when they changed.
    pub(crate) fn keep_drafts(&mut self, cx: &mut Context<Self>) {
        let Some(file) = self.draft_file.file.clone() else {
            return;
        };
        if self.draft_file.writing {
            self.draft_file.changed = true;
            return;
        }
        self.draft_file.changed = false;
        let messages = self.unsent_messages(cx);
        if messages == self.draft_file.written {
            return;
        }
        self.draft_file.writing = true;
        let next = self.draft_file.next(messages.clone());
        let written = cx
            .background_executor()
            .spawn(async move { write(&file, std::process::id(), now_ms(), next) });
        cx.spawn(async move |this, cx| {
            let written = written.await;
            let _ = this.update(cx, |this, cx| {
                this.draft_file.writing = false;
                match written {
                    Ok((wrote, aside)) => {
                        this.draft_file.said = false;
                        if wrote {
                            this.draft_file.written = messages;
                        }
                        if let Some(aside) = aside {
                            this.notice = Some(put_aside(&aside));
                            cx.notify();
                        }
                        // What was sent meanwhile must not be there for long.
                        if this.draft_file.changed {
                            this.keep_drafts(cx);
                        }
                    }
                    // Tried again within a second, and said once, when nothing else is said.
                    Err(e) => {
                        if !this.draft_file.said && this.notice.is_none() {
                            this.draft_file.said = true;
                            this.notice = Some(format!(
                                "Messages you haven't sent can't be saved now, so a crash would lose them: {e}."
                            ));
                            cx.notify();
                        }
                    }
                }
            });
        })
        .detach();
    }

    /// Writes them down now, waiting for it: `false` when what wasn't sent would be lost.
    pub(crate) fn drafts_are_safe(&mut self, cx: &mut Context<Self>) -> bool {
        self.write_drafts(false, cx)
    }

    fn write_drafts(&mut self, closed: bool, cx: &mut Context<Self>) -> bool {
        let messages = self.unsent_messages(cx);
        let same = !self.draft_file.writing && messages == self.draft_file.written;
        if same && (!closed || messages.is_empty()) {
            return true;
        }
        let Some(file) = self.draft_file.file.clone() else {
            return messages.is_empty();
        };
        let next = Write {
            closed,
            ..self.draft_file.next(messages.clone())
        };
        let write = cx
            .background_executor()
            .spawn(async move { write(&file, std::process::id(), now_ms(), next) });
        let wrote = cx.foreground_executor().block_with_timeout(AT_THE_END, write);
        let wrote = matches!(wrote, Ok(Ok((true, _))));
        if wrote {
            self.draft_file.written.clone_from(&messages);
        }
        wrote || (messages.is_empty() && self.draft_file.written.is_empty())
    }

    /// The window is closing: writes them down a last time.
    pub(crate) fn finish_drafts(&mut self, cx: &mut Context<Self>) {
        self.write_drafts(true, cx);
        self.draft_file.file = None;
    }

    /// The chats saved under `keys` were deleted: what was typed in them goes too, in every window.
    pub(crate) fn forget_drafts(&mut self, keys: &[String], cx: &mut Context<Self>) {
        for key in keys {
            self.drafts.take(&Slot::Saved(key.clone()));
        }
        if let Some(file) = self.draft_file.file.clone() {
            let keys = keys.to_vec();
            cx.background_executor()
                .spawn(async move {
                    // One that stays is only never shown.
                    let _ = forget(&file, &keys);
                })
                .detach();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Result;
    use turnout_core::domain::session::Mode;

    fn at(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("turnout-drafts-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir.join("drafts.json")
    }

    fn put(file: &Path, pid: u32, messages: Messages) -> Result<()> {
        let next = DraftFile::new(None).next(messages);
        write(file, pid, u64::from(pid) * 10, next).map(drop)
    }

    fn new(folder: &str, text: &str, mode: Mode) -> (Slot, Draft) {
        (Slot::New(folder.into()), Draft {
            text: text.into(),
            files: vec!["/a b.png".into()],
            mode: Some(mode),
        })
    }

    fn saved(key: &str, text: &str) -> (Slot, Draft) {
        (Slot::Saved(key.into()), Draft {
            text: text.into(),
            ..Draft::default()
        })
    }

    fn done(file: &Path) {
        let _ = file.parent().map(std::fs::remove_dir_all);
    }

    #[test]
    fn what_a_gone_window_left_is_taken_over_once_and_one_still_open_keeps_its_own() -> Result<()> {
        let file = at("over");
        put(&file, 1, vec![new("/r", "from one", Mode::Ask), saved("k", "to k")])?;
        put(&file, 2, vec![new("/r", "from two", Mode::Auto)])?;
        put(&file, 3, vec![new("/r", "still open", Mode::Plan)])?;
        let (ours, _) = take_over(&file, 9, 40, |own| own.pid == 3)?;
        let both = Draft {
            text: "from one\n\nfrom two".into(),
            files: vec!["/a b.png".into(), "/a b.png".into()],
            mode: Some(Mode::Ask),
        };
        assert_eq!(ours, vec![saved("k", "to k"), (Slot::New("/r".into()), both)]);
        let open = |own: &Own| own.pid == 3 || own.pid == 9;
        assert_eq!(take_over(&file, 8, 50, open)?.0, vec![], "they are the window's of 9 now");
        assert_eq!(take_over(&file, 8, 60, |_| false)?.0.len(), 2, "which may crash too");
        let last = Write {
            closed: true,
            ..DraftFile::new(None).next(vec![saved("k", "closed")])
        };
        assert!(write(&file, 4, 70, last)?.0);
        assert_eq!(take_over(&file, 5, 80, |_| true)?.0, vec![saved("k", "closed")], "its process is only ending");
        done(&file);
        Ok(())
    }

    #[test]
    fn a_window_writes_only_its_own_and_none_once_they_are_sent() -> Result<()> {
        let file = at("own");
        put(&file, 1, vec![saved("a", "one")])?;
        put(&file, 2, vec![saved("a", "two"), saved("b", "b")])?;
        put(&file, 1, vec![])?;
        let (left, _) = read(&file)?;
        let messages: Vec<&Messages> = left.iter().map(|own| &own.messages).collect();
        assert_eq!(messages, [&vec![saved("a", "two"), saved("b", "b")]]);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&file)?.permissions().mode();
            assert_eq!(mode & 0o777, 0o600, "nobody else reads what was typed");
        }
        forget(&file, &["a".into()])?;
        assert_eq!(read(&file)?.0.first().map(|own| own.messages.len()), Some(1), "a deleted chat's go");
        done(&file);
        Ok(())
    }

    #[test]
    fn a_write_that_comes_late_changes_nothing() -> Result<()> {
        let file = at("late");
        let own = DraftFile::new(None);
        let (old, last) = (own.next(vec![saved("a", "ol")]), own.next(vec![saved("a", "old and new")]));
        assert!(write(&file, 1, 1, last)?.0);
        assert!(!write(&file, 1, 1, old)?.0, "it is not to be taken for written");
        assert_eq!(read(&file)?.0.first().map(|own| own.messages.clone()), Some(vec![saved("a", "old and new")]));
        done(&file);
        Ok(())
    }

    #[test]
    fn a_file_that_cant_be_read_is_left_as_it_is_or_put_aside() -> Result<()> {
        let file = at("broken");
        assert_eq!(take_over(&file, 1, 1, |_| false)?, (vec![], None));
        assert!(!file.exists(), "nothing is made for nothing");
        std::fs::create_dir_all(&file)?;
        assert!(put(&file, 1, vec![saved("a", "one")]).is_err(), "it is no file");
        std::fs::remove_dir(&file)?;
        let newer = br#"{"windows": [{"process": 1, "messages": [{"text": "of a newer one"}]}]}"#;
        for text in [&b"{\"windows\": [{\"pid\": -1}, 7"[..], &[0xff, 0xfe], newer] {
            std::fs::write(&file, text)?;
            let (ours, aside) = take_over(&file, 1, 1, |_| false)?;
            assert_eq!(ours, vec![]);
            assert_eq!(aside.map(std::fs::read).transpose()?, Some(text.to_vec()), "all of it is kept");
            assert!(!file.exists());
        }
        done(&file);
        Ok(())
    }
}
