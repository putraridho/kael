//! Rewind, restore, undo, redo and fork of the front chat: the engine puts the files back and
//! the conversation goes back with them; the transcript follows.

use std::sync::{Arc, PoisonError};
use std::time::Duration;

use jev_chat_core::ipc::{ChatMessage, ChatSessionState};

use super::{ChatServiceHandle, OpenChat};
use crate::engine_bridge::{
    session_path, transcript_logged, EngineHandle, Logged, RewindPreview, RewindRefused, RewindReport,
};

/// How long a rewind waits for the turn it stopped to end.
const STOPPING: Duration = Duration::from_secs(15);

/// What the front chat can take back now.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct RewindFlags {
    /// The last turn's file edits can be undone.
    pub undo: bool,
    /// The last undo can be taken back.
    pub redo: bool,
    /// The last rewind can be taken back.
    pub restore: bool,
}

/// Why a rewind, a restore, an undo, a redo or a fork was not done. Nothing changed.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum RewindFailed {
    /// The chat has no such message.
    NoSuchTurn,
    /// The chat's engine is not running.
    NoEngine,
    /// The turn running did not stop in time.
    StillRunning,
    /// The engine said no.
    Refused(RewindRefused),
    /// The last turn's edits could not be undone (git's or the file system's words).
    Undo(String),
}

impl std::fmt::Display for RewindFailed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoSuchTurn => f.write_str("There is no such turn."),
            Self::NoEngine => f.write_str("The chat's agent is not running yet. Try again in a moment."),
            Self::StillRunning => f.write_str("The running turn did not stop, so nothing changed. Stop it and try again."),
            Self::Refused(why) => write!(f, "{why}"),
            Self::Undo(why) => write!(f, "Nothing changed: {why}."),
        }
    }
}

/// The front chat's rewind state, beside its transcript. Locked after the chat's state.
#[derive(Default)]
pub(super) struct Rewinding {
    /// Where each message you sent starts in the engine's log.
    logged: Vec<Logged>,
    /// What rewinding to before each of those messages would do, as of the last time the
    /// engine was free.
    previews: Vec<(u64, Result<RewindPreview, RewindRefused>)>,
    /// What the last rewind took out of the transcript, until the next send.
    taken: Option<(Vec<ChatMessage>, Vec<Logged>)>,
    flags: RewindFlags,
}

impl Rewinding {
    /// A conversation read from the engine whole (opened, forked): where its messages start.
    pub(super) fn reset(&mut self, logged: Vec<Logged>) {
        *self = Self { logged, ..Self::default() };
    }

    /// A message you sent, about to run from logged turn `from`. A rewind before it can no
    /// longer be restored.
    pub(super) fn sent(&mut self, message: u64, from: usize) {
        self.logged.push(Logged { message, from });
        self.taken = None;
        self.flags = RewindFlags::default();
    }

    /// What `eng` can do now, for every message; called whenever the engine is free.
    pub(super) fn read(&mut self, eng: &EngineHandle) {
        self.previews = self.logged.iter().map(|l| (l.message, eng.rewind_preview(l.from))).collect();
        self.flags = RewindFlags {
            undo: eng.last_changes().is_some_and(|c| !c.files.is_empty()),
            redo: eng.can_redo(),
            restore: eng.can_restore() && self.taken.is_some(),
        };
    }

    fn from(&self, message: u64) -> Option<usize> {
        self.logged.iter().find(|l| l.message == message).map(|l| l.from)
    }
}

impl OpenChat {
    pub(super) fn rewinding(&self) -> std::sync::MutexGuard<'_, Rewinding> {
        self.rewind.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl ChatServiceHandle {
    /// What the front chat can take back now. Nothing while a turn runs.
    pub fn rewind_flags(&self) -> RewindFlags {
        let chat = self.front_chat();
        if chat.busy() {
            return RewindFlags::default();
        }
        let flags = chat.rewinding().flags;
        flags
    }

    /// What rewinding the front chat to just before `message` would do, as of when its engine
    /// was last free; `None` for the message whose turn is running.
    pub fn rewind_preview(&self, message: u64) -> Option<Result<RewindPreview, RewindRefused>> {
        let chat = self.front_chat();
        let preview = chat.rewinding().previews.iter().find(|(m, _)| *m == message).map(|(_, preview)| preview.clone());
        preview
    }

    /// Rewinds the front chat to just before `message`: the files that turn and the later
    /// ones changed go back, and those turns leave the chat. A running turn is stopped first,
    /// and the messages waiting behind it are dropped.
    pub async fn rewind(&self, message: u64) -> Result<RewindReport, RewindFailed> {
        let chat = self.front_chat();
        self.stop_for_rewind(&chat).await?;
        let mut guard = self.lock_engine_of(&chat).await;
        let eng = guard.as_mut().ok_or(RewindFailed::NoEngine)?;
        let from = chat.rewinding().from(message).ok_or(RewindFailed::NoSuchTurn)?;
        let report = eng.rewind(from).map_err(RewindFailed::Refused)?;
        {
            let mut st = chat.state.lock().unwrap_or_else(PoisonError::into_inner);
            let at = st.messages.iter().position(|m| m.id == message).unwrap_or(st.messages.len());
            let messages = st.messages.split_off(at);
            st.session_path = session_path(eng);
            let mut rewinding = chat.rewinding();
            let kept = rewinding.logged.iter().position(|l| l.message == message).unwrap_or(rewinding.logged.len());
            let logged = rewinding.logged.split_off(kept);
            rewinding.taken = report.restorable.then_some((messages, logged));
            rewinding.read(eng);
        }
        drop(guard);
        self.emit_full_state();
        Ok(report)
    }

    /// Brings back what the front chat's last rewind took: the turns, and their files.
    pub async fn restore_rewound(&self) -> Result<(), RewindFailed> {
        let chat = self.front_chat();
        let mut guard = self.lock_engine_of(&chat).await;
        let eng = guard.as_mut().ok_or(RewindFailed::NoEngine)?;
        if chat.rewinding().taken.is_none() {
            return Err(RewindFailed::Refused(RewindRefused::Nothing));
        }
        eng.restore_rewound().map_err(RewindFailed::Refused)?;
        {
            let mut st = chat.state.lock().unwrap_or_else(PoisonError::into_inner);
            let mut rewinding = chat.rewinding();
            if let Some((mut messages, mut logged)) = rewinding.taken.take() {
                st.messages.append(&mut messages);
                rewinding.logged.append(&mut logged);
            }
            st.session_path = session_path(eng);
            rewinding.read(eng);
        }
        drop(guard);
        self.emit_full_state();
        Ok(())
    }

    /// Undoes the front chat's last turn's file edits; the conversation stays. Returns the
    /// files put back.
    pub async fn undo_last_turn(&self) -> Result<Vec<String>, RewindFailed> {
        let chat = self.front_chat();
        let mut guard = self.lock_engine_of(&chat).await;
        let eng = guard.as_mut().ok_or(RewindFailed::NoEngine)?;
        let report = eng.undo_last().map_err(|e| RewindFailed::Undo(e.to_string()))?;
        chat.rewinding().read(eng);
        drop(guard);
        self.emit_full_state();
        Ok(report.restored.into_iter().chain(report.removed).chain(report.recreated).collect())
    }

    /// Takes the front chat's last undo back.
    pub async fn redo_last_turn(&self) -> Result<(), RewindFailed> {
        let chat = self.front_chat();
        let mut guard = self.lock_engine_of(&chat).await;
        let eng = guard.as_mut().ok_or(RewindFailed::NoEngine)?;
        eng.redo_last().map_err(RewindFailed::Refused)?;
        chat.rewinding().read(eng);
        drop(guard);
        self.emit_full_state();
        Ok(())
    }

    /// Forks the front chat's conversation from just before `message` (after its last turn
    /// with `None`) into a new session named `name`, which the chat then shows. The session
    /// it came from stays saved as it was, and no file changes.
    pub async fn fork(&self, message: Option<u64>, name: &str) -> Result<ChatSessionState, RewindFailed> {
        let chat = self.front_chat();
        self.stop_for_rewind(&chat).await?;
        let from = match message {
            Some(message) => Some(chat.rewinding().from(message).ok_or(RewindFailed::NoSuchTurn)?),
            None => None,
        };
        self.fork_with(&chat, name, |eng| eng.fork(from, Some(name))).await
    }

    /// Forks the turns the front chat's last rewind took out into a new session named `name`,
    /// which the chat then shows. The rewound session stays as it is, and no file changes.
    pub async fn fork_rewound(&self, name: &str) -> Result<ChatSessionState, RewindFailed> {
        let chat = self.front_chat();
        self.fork_with(&chat, name, |eng| eng.fork_rewound(Some(name))).await
    }

    /// Runs `fork` on `chat`'s engine, then shows the new session in it.
    async fn fork_with(
        &self,
        chat: &Arc<OpenChat>,
        name: &str,
        fork: impl FnOnce(&mut EngineHandle) -> Result<(), RewindRefused>,
    ) -> Result<ChatSessionState, RewindFailed> {
        let mut guard = self.lock_engine_of(chat).await;
        let eng = guard.as_mut().ok_or(RewindFailed::NoEngine)?;
        fork(eng).map_err(RewindFailed::Refused)?;
        let (messages, logged) = transcript_logged(eng, || self.next_id());
        {
            let mut st = chat.state.lock().unwrap_or_else(PoisonError::into_inner);
            st.title = Some(name.to_owned());
            st.messages = messages;
            st.session_path = session_path(eng);
            let mut rewinding = chat.rewinding();
            rewinding.reset(logged);
            rewinding.read(eng);
        }
        drop(guard);
        self.emit_full_state();
        Ok(self.state())
    }

    /// Stops `chat`'s running turn, if one runs, drops the messages waiting behind it, and
    /// waits until it has ended and its reply is in the transcript.
    async fn stop_for_rewind(&self, chat: &Arc<OpenChat>) -> Result<(), RewindFailed> {
        if !chat.busy() {
            return Ok(());
        }
        chat.state.lock().unwrap_or_else(PoisonError::into_inner).queued.clear();
        if let Some(token) = chat.cancel.lock().unwrap_or_else(PoisonError::into_inner).clone() {
            token.cancel();
        }
        let waited = tokio::time::timeout(STOPPING, async {
            while chat.busy() {
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await;
        waited.map_err(|_| RewindFailed::StillRunning)
    }
}

#[cfg(test)]
#[allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::as_conversions,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]
mod tests {
    use super::*;

    #[test]
    fn a_rewind_goes_to_where_its_message_starts_and_a_send_ends_the_restore() {
        let mut rewinding = Rewinding::default();
        rewinding.reset(vec![Logged { message: 2, from: 0 }, Logged { message: 5, from: 1 }]);
        rewinding.sent(9, 3);
        assert_eq!((rewinding.from(5), rewinding.from(9), rewinding.from(7)), (Some(1), Some(3), None));
        rewinding.taken = Some((Vec::new(), Vec::new()));
        rewinding.flags.restore = true;
        rewinding.sent(11, 4);
        assert!(rewinding.taken.is_none() && rewinding.flags == RewindFlags::default());
    }

    #[test]
    fn a_rewind_with_nothing_said_changes_nothing() {
        super::super::tests::isolate_state();
        let tmp = tempfile::tempdir().unwrap();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let handle = super::super::tests::start_in(tmp.path(), &rt);
        rt.block_on(async {
            handle.ensure_engine_of(&handle.front_chat()).await.unwrap();
            assert_eq!(handle.rewind(42).await, Err(RewindFailed::NoSuchTurn));
            assert_eq!(handle.restore_rewound().await, Err(RewindFailed::Refused(RewindRefused::Nothing)));
            assert_eq!(handle.rewind_flags(), RewindFlags::default());
            assert!(handle.rewind_preview(42).is_none());
            assert!(handle.undo_last_turn().await.is_err());
        });
    }
}
