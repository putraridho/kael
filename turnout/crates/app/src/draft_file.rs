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
        Some(Self {
            pid: own.get("pid")?.as_u64()?.try_into().ok()?,
            written_ms: own.get("written_ms")?.as_u64()?,
            closed: own.get("closed").and_then(Value::as_bool).unwrap_or(false),
            messages: messages.iter().filter_map(message).collect(),
        })
    }

    fn value(&self) -> Value {
        let messages = self.messages.iter().map(|(slot, draft)| {
            let (key, folder) = match slot {
                Slot::Saved(key) => (Some(key), None),
                Slot::New(folder) => (None, Some(folder)),
            };
            json!({
                "key": key,
                "folder": folder,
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
        (None, folder) => Slot::New(folder?),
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
fn read(file: &Path) -> std::io::Result<Vec<Own>> {
    let text = match std::fs::read_to_string(file) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let Ok(all) = serde_json::from_str::<Value>(&text) else {
        // Put aside, for whoever wants to look for their words in it.
        std::fs::rename(file, file.with_extension("broken"))?;
        return Ok(Vec::new());
    };
    let windows = all.get("windows").and_then(Value::as_array);
    Ok(windows.into_iter().flatten().filter_map(Own::parse).collect())
}

/// Puts `windows` in place of what `file` holds, whole, so it is never read half written.
fn replace(file: &Path, windows: &[Own]) -> std::io::Result<()> {
    use std::io::Write;
    let new = file.with_extension("new");
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let windows: Vec<Value> = windows.iter().map(Own::value).collect();
    let mut to = options.open(&new)?;
    to.write_all(json!({ "windows": windows }).to_string().as_bytes())?;
    std::fs::rename(new, file)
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
fn change(file: &Path, f: impl FnOnce(&mut Vec<Own>)) -> std::io::Result<()> {
    if let Some(folder) = file.parent() {
        std::fs::create_dir_all(folder)?;
    }
    let lock = std::fs::File::create(file.with_extension("lock"))?;
    wait_for(&lock)?;
    let was = read(file)?;
    let mut windows = was.clone();
    f(&mut windows);
    if windows == was {
        return Ok(());
    }
    replace(file, &windows)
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
/// Whether it did: `false` when it gave way.
fn write(file: &Path, pid: u32, written_ms: u64, write: Write) -> std::io::Result<bool> {
    let mut wrote = false;
    change(file, |windows| {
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
    Ok(wrote)
}

/// The messages of the windows that no longer `run`, which are the window's of process `pid` from
/// now on.
fn take_over(
    file: &Path,
    pid: u32,
    written_ms: u64,
    runs: impl Fn(&Own) -> bool,
) -> std::io::Result<Messages> {
    // Asked before the file is locked, as it takes a moment. A window that comes in between runs.
    let mut gone = read(file)?;
    gone.retain(|own| own.pid == pid || own.closed || !runs(own));
    if gone.is_empty() {
        return Ok(Vec::new());
    }
    let mut ours = Vec::new();
    change(file, |windows| {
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
    Ok(ours)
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
}

/// What the window knows of its messages on file.
pub(crate) struct DraftFile {
    file: Option<PathBuf>,
    /// The ones written last.
    written: Messages,
    writing: bool,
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
            Ok(ours) => ours,
            Err(e) => {
                self.notice = Some(format!("Couldn't bring back the messages you hadn't sent: {e}."));
                return;
            }
        };
        self.draft_file.written.clone_from(&ours);
        for (slot, mut draft) in ours {
            // A picture pasted long ago may be gone.
            draft.files.retain(|file| Path::new(file).exists());
            self.drafts.keep(slot, draft);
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

    /// Writes the messages not sent yet down, off the UI thread, when they changed.
    pub(crate) fn keep_drafts(&mut self, cx: &mut Context<Self>) {
        let Some(file) = self.draft_file.file.clone().filter(|_| !self.draft_file.writing) else {
            return;
        };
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
            let _ = this.update(cx, |this, _| {
                this.draft_file.writing = false;
                // One that failed is tried again within a second.
                if matches!(written, Ok(true)) {
                    this.draft_file.written = messages;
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
        let wrote = matches!(wrote, Ok(Ok(true)));
        if wrote {
            self.draft_file.written.clone_from(&messages);
        }
        wrote || messages.is_empty()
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
        let ours = take_over(&file, 9, 40, |own| own.pid == 3)?;
        let both = Draft {
            text: "from one\n\nfrom two".into(),
            files: vec!["/a b.png".into(), "/a b.png".into()],
            mode: Some(Mode::Ask),
        };
        assert_eq!(ours, vec![saved("k", "to k"), (Slot::New("/r".into()), both)]);
        let open = |own: &Own| own.pid == 3 || own.pid == 9;
        assert_eq!(take_over(&file, 8, 50, open)?, vec![], "they are the window's of 9 now");
        assert_eq!(take_over(&file, 8, 60, |_| false)?.len(), 2, "which may crash too");
        let last = Write {
            closed: true,
            ..DraftFile::new(None).next(vec![saved("k", "closed")])
        };
        assert!(write(&file, 4, 70, last)?);
        assert_eq!(take_over(&file, 5, 80, |_| true)?, vec![saved("k", "closed")], "its process is only ending");
        done(&file);
        Ok(())
    }

    #[test]
    fn a_window_writes_only_its_own_and_none_once_they_are_sent() -> Result<()> {
        let file = at("own");
        put(&file, 1, vec![saved("a", "one")])?;
        put(&file, 2, vec![saved("a", "two"), saved("b", "b")])?;
        put(&file, 1, vec![])?;
        let left = read(&file)?;
        let messages: Vec<&Messages> = left.iter().map(|own| &own.messages).collect();
        assert_eq!(messages, [&vec![saved("a", "two"), saved("b", "b")]]);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&file)?.permissions().mode();
            assert_eq!(mode & 0o777, 0o600, "nobody else reads what was typed");
        }
        forget(&file, &["a".into()])?;
        assert_eq!(read(&file)?.first().map(|own| own.messages.len()), Some(1), "a deleted chat's go");
        done(&file);
        Ok(())
    }

    #[test]
    fn a_write_that_comes_late_changes_nothing() -> Result<()> {
        let file = at("late");
        let own = DraftFile::new(None);
        let (old, last) = (own.next(vec![saved("a", "ol")]), own.next(vec![saved("a", "old and new")]));
        assert!(write(&file, 1, 1, last)?);
        assert!(!write(&file, 1, 1, old)?, "it is not to be taken for written");
        assert_eq!(read(&file)?.first().map(|own| own.messages.clone()), Some(vec![saved("a", "old and new")]));
        done(&file);
        Ok(())
    }

    #[test]
    fn a_file_that_cant_be_read_is_left_as_it_is_or_put_aside() -> Result<()> {
        let file = at("broken");
        assert_eq!(take_over(&file, 1, 1, |_| false)?, vec![]);
        assert!(!file.exists(), "nothing is made for nothing");
        std::fs::create_dir_all(&file)?;
        assert!(put(&file, 1, vec![saved("a", "one")]).is_err(), "it is no file");
        std::fs::remove_dir(&file)?;
        std::fs::write(&file, "{\"windows\": [{\"pid\": -1}, 7")?;
        assert_eq!(take_over(&file, 1, 1, |_| false)?, vec![]);
        assert!(file.with_extension("broken").exists());
        done(&file);
        Ok(())
    }
}
