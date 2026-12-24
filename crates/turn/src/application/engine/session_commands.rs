//! `/new`, saving, `/resume` and `/providers`.

use kael_approval::domain::mode::Mode;
use std::path::Path;

use kael_session::domain::saved_session::{ResumeError, SavedSession, SessionEntry, SessionInfo};
use kael_routing::domain::decide::RoutingState;
use kael_routing::domain::sticky::Sticky;
use super::Engine;

impl Engine {
    /// `/new`: forget the conversation and every provider session. The pin, the
    /// routing switch and what is known about providers stay.
    pub fn new_session(&mut self) {
        self.sessions.reset();
        self.routing = RoutingState::default();
        self.sticky = Sticky::default();
        self.previous = None;
        self.last_context_tokens = 0;
        self.last_changes = None;
        self.forget_checkpoints();
        self.runtime.forget_unusable_here();
        self.session_file = None;
        self.only_opened = false;
        self.so_far.saved(None);
        self.session_rev = None;
        self.conversation_ms = None;
        self.clear_session_asks();
        self.lifted.clear();
        self.trial.new_session();
    }

    /// `/compact`: a new session that carries on the running conversation, workers included.
    pub fn continue_session(&mut self) {
        let (conversation, lifted) = (self.conversation_key(), std::mem::take(&mut self.lifted));
        self.new_session();
        self.lifted = lifted;
        if let Some(conversation) = conversation {
            self.sessions.carry_on(conversation);
        }
    }

    /// Point a test engine at a state folder after it was built.
    #[cfg(any(test, feature = "testing"))]
    pub fn set_state_dir(&mut self, dir: Option<std::path::PathBuf>) {
        self.settings = dir.clone();
        self.persist = dir;
    }

    /// The folder sessions are saved under; `None` when persistence is off.
    pub fn state_dir(&self) -> Option<&Path> {
        self.persist.as_deref()
    }

    /// The key this conversation's workers carry, so each conversation lists and adopts only
    /// its own: its saved session's file name once saved, else the name its first save will
    /// take (`{started ms}-{pid}`, as [`kael_session::application::ports::SessionStore::new_session_file`] names it). `None`
    /// before the conversation's first turn, and after `/new`. A compacted conversation keeps
    /// the key it had: its workers go on, and it is still the same conversation to the person.
    pub fn conversation_key(&self) -> Option<String> {
        if let Some(before) = self.sessions.carries_on() {
            return Some(before.to_string());
        }
        if let Some(stem) = self.session_file.as_deref().and_then(|p| p.file_stem()?.to_str()) {
            return Some(stem.to_string());
        }
        self.conversation_ms.map(|ms| format!("{ms}-{}", self.host.process_id()))
    }

    /// [`Engine::conversation_key`], starting the conversation now if no turn has yet.
    pub fn start_conversation(&mut self) -> String {
        if self.session_file.is_none() && self.conversation_ms.is_none() {
            self.conversation_ms = Some((self.now)());
        }
        self.conversation_key().unwrap_or_default()
    }

    /// The file this session saves to; `None` until its first save, when persistence is
    /// off, and after `/new`.
    pub fn session_path(&self) -> Option<&Path> {
        self.session_file.as_deref()
    }

    /// Save the session now and say why not on failure. A session with no turns is not
    /// written. Each session has its own key (see [`kael_session::application::ports::SessionStore::new_session_file`]), so
    /// saving never touches an earlier session, and none is ever deleted to make room.
    /// A session another program saved since this one read it is not overwritten: this one
    /// continues under a new key.
    /// Turns save themselves best-effort; the binary calls this once more on exit.
    pub fn save_now(&mut self) -> std::io::Result<()> {
        let Some(state) = self.persist.clone() else { return Ok(()) };
        if self.copied || self.sessions.turns() == 0 {
            return Ok(());
        }
        let saved_ms = (self.now)();
        let path = match &self.session_file {
            Some(p) => p.clone(),
            None => self.session_store.new_session_file(&state, &self.dir, self.conversation_ms.unwrap_or(saved_ms)),
        };
        let saved = SavedSession {
            project: self.session_store.project_key(&self.dir),
            saved_ms,
            sessions: self.sessions.clone(),
            current: self.routing.current.clone(),
            mode: if self.saves_mode && !self.only_opened { Some(self.persons_mode()) } else { self.saved_mode },
        };
        let conversation = self.session_file.is_some().then(|| self.conversation_key()).flatten();
        let at = self.session_store.save_session(&state, &path, &saved, self.session_rev)?;
        if let Some(conversation) = conversation.filter(|_| at.key != path) {
            self.sessions.carry_on(conversation);
        }
        self.so_far.saved(Some(&at.key));
        self.session_file = Some(at.key);
        self.session_rev = Some(at.rev);
        self.saved_mode = saved.mode;
        Ok(())
    }

    /// [`Engine::save_now`] outside a turn: takes in what another program saved into the
    /// session first, so closing one that was only open doesn't split it in two.
    pub fn save_between_turns(&mut self) -> std::io::Result<()> {
        let _ = self.follow();
        self.save_now()
    }

    /// Catch up with turns another jev-code or Turnout saved into the session this one
    /// holds, so the next save builds on them instead of splitting off under a new key.
    /// Call it between turns. Returns the turns that came in, oldest first; `None` when the
    /// session didn't change elsewhere.
    pub fn follow(&mut self) -> Option<Vec<kael_session::domain::turn_record::TurnRecord>> {
        let path = self.session_file.clone()?;
        let theirs = self.session_store.revision(&path)?;
        if self.session_rev.is_some_and(|mine| theirs <= mine) {
            return None;
        }
        let saved = self.session_store.load_path(&self.dir, &path).ok()?;
        let known = self.sessions.log().len();
        let mut current = std::mem::take(&mut self.routing);
        self.adopt(path, saved);
        current.current = self.routing.current.take();
        self.routing = current;
        Some(self.sessions.log().iter().skip(known).cloned().collect())
    }

    /// A failed save never fails a turn.
    pub(super) fn save_quietly(&mut self) {
        let _ = self.save_now();
    }

    /// Save the person's mode with the conversation and nothing else of it: another program may
    /// have added turns, or run one right now, and those are its to save.
    pub(super) fn save_mode(&mut self) {
        let (Some(state), Some(key)) = (&self.persist, &self.session_file) else { return };
        let mode = self.persons_mode();
        if self.session_store.leave_in(state, key, mode).unwrap_or(false) {
            self.saved_mode = Some(mode);
            self.mode_saved = true;
        }
    }

    /// Load the most recent saved session of this folder other than the one running: the
    /// conversation, each provider's CLI session, and where routing stood. Replaces the
    /// current conversation, and from then on saves into the file it came from. Asking
    /// again steps back to the one before.
    pub fn resume(&mut self) -> Result<SessionInfo, ResumeError> {
        let state = self.persist.as_ref().ok_or(ResumeError::Disabled)?;
        let (path, saved) = self.session_store.load_latest(state, &self.dir, (self.now)(), self.session_file.as_deref())?;
        Ok(self.adopt(path, saved))
    }

    /// The saved sessions of this folder that `/resume` can pick up, newest first, without
    /// the one that is running.
    pub fn resumable(&self) -> Result<Vec<SessionEntry>, ResumeError> {
        let state = self.persist.as_ref().ok_or(ResumeError::Disabled)?;
        Ok(self.session_store.list_sessions(state, &self.dir, (self.now)(), self.session_file.as_deref()))
    }

    /// The title of the first of [`Engine::resumable`] and when it was last saved, without
    /// reading the sessions.
    pub fn first_resumable(&self) -> Option<(String, u64)> {
        self.session_store.first_listed(self.persist.as_ref()?, &self.dir, self.session_file.as_deref())
    }

    /// Resume the session saved in `path`, one of [`Engine::resumable`].
    pub fn resume_from(&mut self, path: &std::path::Path) -> Result<SessionInfo, ResumeError> {
        let saved = self.session_store.load_path(&self.dir, path)?;
        Ok(self.adopt(path.to_path_buf(), saved))
    }

    /// Resume the session saved in `path` here although it was saved in another folder, now
    /// gone (its worktree was removed). The providers' own CLI sessions stay with the old
    /// folder, so each provider gets the conversation as a catch-up on its next turn, and
    /// saving keeps it under this folder from then on.
    pub fn resume_moved(&mut self, path: &std::path::Path) -> Result<SessionInfo, ResumeError> {
        let mut saved = self.session_store.load_moved(path)?;
        saved.sessions.moved();
        Ok(self.adopt(path.to_path_buf(), saved))
    }

    /// The mode the conversation was saved in, for whoever resumed it to go back to.
    pub fn chat_mode(&self) -> Option<Mode> {
        self.saved_mode
    }

    /// The mode another program picked for this conversation since this one last read or saved it,
    /// told once. The turn that begins next must not run what the person wants to be asked about
    /// by now.
    pub fn mode_left_elsewhere(&mut self) -> Option<Mode> {
        let mode = self.session_store.left_in(self.session_file.as_ref()?)?;
        (self.saved_mode.replace(mode) != Some(mode)).then_some(mode)
    }

    /// The conversation just resumed is opened in another mode (`--mode`): its own stays saved
    /// until a turn runs in it or the person picks one.
    pub fn leave_saved_mode(&mut self) {
        self.only_opened = true;
    }

    pub(super) fn adopt(&mut self, path: std::path::PathBuf, saved: SavedSession) -> SessionInfo {
        if self.saves_mode && !self.only_opened && !self.mode_saved && self.session_file.as_ref().is_some_and(|f| *f != path) && self.saved_mode != Some(self.persons_mode()) {
            self.save_mode();
        }
        let same = self.session_file.as_ref() == Some(&path);
        self.session_rev = self.session_store.revision(&path);
        self.conversation_ms = path.file_stem().and_then(|s| s.to_str()?.split('-').next()?.parse().ok());
        self.so_far.saved(Some(&path));
        self.session_file = Some(path);
        let info = saved.info();
        self.only_opened = false;
        self.saved_mode = saved.mode;
        self.previous = saved.sessions.last_answered().map(|(p, r)| (p.to_string(), r.to_string()));
        self.sessions = saved.sessions;
        self.routing = RoutingState::default();
        self.routing.current = saved.current;
        self.last_context_tokens = 0;
        self.last_changes = None;
        self.forget_checkpoints();
        if self.saves_mode && !same {
            self.tell_workers(false);
        }
        info
    }

    /// The text of `/providers`.
    pub fn providers_text(&self) -> String {
        self.runtime.render((self.now)())
    }

    /// The compact view printed at startup and after `/providers refresh`.
    pub fn summary_text(&self) -> String {
        self.runtime.render_summary((self.now)())
    }

    /// `/providers refresh`: probe again.
    pub async fn refresh_providers(&mut self) {
        self.runtime.refresh().await;
    }
}
