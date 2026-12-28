//! The copy of an engine that answers commands while the engine itself runs a turn.

use kael_shared::domain::redact::without_half_key;
use std::sync::{Arc, Mutex, PoisonError};

use kael_changes::domain::snapshot::Snapshot;
use kael_changes::domain::turn_activity::TurnActivity;
use kael_routing::domain::route_intent::SessionAsks;
use crate::application::cancel::Cancel;
use crate::domain::checkpoints::Checkpoint;
use super::Engine;

/// The working tree as a running turn found it, and what its tools did since.
#[derive(Clone)]
struct Began {
    before: Snapshot,
    activity: TurnActivity,
    at_ms: u64,
}

/// What the running attempt did: the tools it called, the text it wrote, and the piece it is
/// writing.
#[derive(Clone, Default)]
struct Written {
    tools: Vec<String>,
    said: Vec<String>,
    saying: String,
    /// The messages it took that the person typed meanwhile.
    took: Vec<String>,
}

/// What the running turn did so far; nothing while none runs.
#[derive(Clone, Default)]
pub(super) struct SoFar {
    work: Arc<Mutex<Option<Began>>>,
    asks: Arc<Mutex<Option<SessionAsks>>>,
    /// Where the session was saved last. The copies of one that is left keep theirs.
    saved: Arc<Mutex<Option<std::path::PathBuf>>>,
    attempt: Arc<Mutex<Written>>,
    /// The model the person picked cannot take the running answer over.
    kept_model: Arc<std::sync::atomic::AtomicBool>,
    /// A command that only reads has the engine ([`Engine::lend_mode`]).
    read_only: Arc<std::sync::atomic::AtomicBool>,
}

impl SoFar {
    fn with<T>(&self, f: impl FnOnce(&mut Option<Began>) -> T) -> T {
        f(&mut self.work.lock().unwrap_or_else(PoisonError::into_inner))
    }

    pub(super) fn begin(&self, before: Option<Snapshot>, at_ms: u64) {
        self.with(|now| *now = before.map(|before| Began { before, activity: TurnActivity::default(), at_ms }));
    }

    pub(super) fn set_read_only(&self, on: bool) {
        self.read_only.store(on, std::sync::atomic::Ordering::SeqCst);
    }

    pub(super) fn keep_model(&self, kept: bool) {
        self.kept_model.store(kept, std::sync::atomic::Ordering::SeqCst);
    }

    pub(super) fn keeps_model(&self) -> bool {
        self.kept_model.load(std::sync::atomic::Ordering::SeqCst)
    }

    pub(super) fn start_attempt(&self) {
        self.keep_model(false);
        *self.attempt.lock().unwrap_or_else(PoisonError::into_inner) = Default::default();
    }

    /// The tools the running attempt called, and its text so far, a blank line between its pieces.
    /// A private key that it is in the middle of is masked: see [`without_half_key`].
    pub(super) fn attempt(&self) -> (Vec<String>, String) {
        let written = self.attempt.lock().unwrap_or_else(PoisonError::into_inner);
        let said: Vec<&str> = written.said.iter().map(String::as_str).chain([written.saying.trim()]).filter(|t| !t.is_empty()).collect();
        (written.tools.clone(), without_half_key(&said.join("\n\n")))
    }

    pub(super) fn said(&self, text: &str) {
        let mut written = self.attempt.lock().unwrap_or_else(PoisonError::into_inner);
        written.said.push(text.trim().to_string());
        written.saying.clear();
    }

    /// A message the person typed meanwhile, which the attempt took.
    pub(super) fn took(&self, text: &str) {
        self.attempt.lock().unwrap_or_else(PoisonError::into_inner).took.push(text.to_string());
    }

    pub(super) fn taken(&self) -> Vec<String> {
        self.attempt.lock().unwrap_or_else(PoisonError::into_inner).took.clone()
    }

    /// The next bit of a text that streams; [`SoFar::said`] follows once it is whole.
    pub(super) fn saying(&self, bit: &str) {
        self.attempt.lock().unwrap_or_else(PoisonError::into_inner).saying.push_str(bit);
    }

    pub(super) fn tool(&self, summary: &str) {
        self.attempt.lock().unwrap_or_else(PoisonError::into_inner).tools.push(summary.to_string());
        self.with(|now| {
            if let Some(began) = now {
                began.activity.add_tools(&[summary.to_string()]);
            }
        });
    }

    /// The newest message left the session asking for `asks`.
    pub(super) fn asks(&self, asks: &SessionAsks) {
        *self.asks.lock().unwrap_or_else(PoisonError::into_inner) = Some(asks.clone());
    }

    pub(super) fn saved(&self, at: Option<&std::path::Path>) {
        *self.saved.lock().unwrap_or_else(PoisonError::into_inner) = at.map(std::path::Path::to_path_buf);
    }

    pub(super) fn saved_at(&self) -> Option<std::path::PathBuf> {
        self.saved.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// Another conversation is open from now on.
    pub(super) fn leave(&mut self) {
        self.saved = Arc::default();
    }

    pub(super) fn end(&self) {
        self.with(|now| *now = None);
    }
}

impl Engine {
    /// A copy that shows and changes settings while this engine runs a turn. It runs no turn of
    /// its own and never saves the conversation; what a person set on it reaches this engine
    /// through [`Engine::follow_settings`] and [`Engine::take_settings`].
    pub fn beside(&self) -> Self {
        Self {
            mcp_discovery: self.mcp_discovery.clone(),
            named_mcp: self.named_mcp.clone(),
            runtime: self.runtime.copy(),
            sessions: self.sessions.clone(),
            routing: self.routing.clone(),
            guards: self.guards.clone(),
            router: self.router.clone(),
            pin: self.pin.clone(),
            pin_origin: self.pin_origin,
            asked: self.asked.clone(),
            session_asks: self.session_asks.clone(),
            asks_dropped: self.asks_dropped,
            lent: Vec::new(),
            picks: self.picks,
            naming_spend: Vec::new(),
            dir: self.dir.clone(),
            enabled: self.enabled,
            backend_factory: self.backend_factory.clone(),
            git_status: self.git_status.clone(),
            now: self.now.clone(),
            host: self.host.clone(),
            path_facts: self.path_facts.clone(),
            remembered_rules: self.remembered_rules.clone(),
            privacy_audit: self.privacy_audit.clone(),
            session_store: self.session_store.clone(),
            idle_timeout: self.idle_timeout,
            stream_text: self.stream_text,
            turn_log: self.turn_log.clone(),
            turn_log_writer: self.turn_log_writer.clone(),
            write_mcp: self.write_mcp.clone(),
            previous: self.previous.clone(),
            last_context_tokens: self.last_context_tokens,
            cache_book: self.cache_book.clone(),
            ratios: self.ratios.clone(),
            attempt_started_ms: self.attempt_started_ms,
            turn_asked_ms: self.turn_asked_ms,
            sticky: self.sticky.clone(),
            downgrade_after: self.downgrade_after,
            orchestrate: self.orchestrate,
            uncensored_model: self.uncensored_model,
            orch_setup: self.orch_setup.clone(),
            calling_back: None,
            held_by_plan: false,
            lifted: self.lifted.clone(),
            waits_for_workers: self.waits_for_workers,
            team_words: self.team_words,
            work_grill: self.work_grill.clone(),
            grilling: self.grilling,
            open_work: None,
            track_changes: self.track_changes,
            working_tree: self.working_tree.clone(),
            last_changes: self.last_changes.clone(),
            checkpoints: self.checkpoints.clone(),
            rewound: None,
            undone: None,
            images: Vec::new(),
            session_dirs: self.session_dirs.clone(),
            next_folders: None,
            folders_told: self.folders_told.clone(),
            settings_told: self.settings_told.clone(),
            turn_activity: self.turn_activity.clone(),
            turn_started_ms: self.turn_started_ms,
            persist: self.persist.clone(),
            settings: self.settings.clone(),
            git_snapshot: None,
            session_file: self.session_file.clone(),
            compacted_from: self.compacted_from.clone(),
            opened: self.opened,
            conversation_ms: self.conversation_ms,
            session_rev: self.session_rev,
            mode: self.persons_mode(),
            skips: self.skips.clone(),
            turn_skipped: Vec::new(),
            told_alone: self.told_alone.clone(),
            saves_mode: self.saves_mode,
            only_opened: self.only_opened,
            saved_mode: self.saved_mode,
            mode_saved: self.mode_saved,
            workers_told: self.workers_told.clone(),
            effort: self.effort,
            last_effort: self.last_effort,
            persistent: self.persistent,
            show_thinking: self.show_thinking,
            hooks: self.hooks.clone(),
            allowed_tools: self.allowed_tools.clone(),
            auto_guard: self.auto_guard,
            quality: self.quality.beside(),
            trial: self.trial.clone(),
            trial_coin: self.trial_coin.clone(),
            turn_trial: self.turn_trial,
            turn_route: None,
            own_words: None,
            work: self.work.clone(),
            surface: self.surface,
            feed: None,
            so_far: self.so_far.clone(),
            copied: true,
            plans: self.plans.clone(),
            plan_starts: Vec::new(),
        }
    }

    /// Whether this engine is a copy ([`Engine::beside`]).
    pub fn is_beside(&self) -> bool {
        self.copied
    }

    /// Whether what runs now stays read-only whatever mode the person picks.
    pub fn stays_read_only(&self) -> bool {
        self.so_far.read_only.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// On a copy: what became of the session since, which the copy cannot know: what the message
    /// that runs asks of all to come ("from now on use codex"), and where the session is saved.
    pub fn hear_session(&mut self) {
        self.session_file = self.so_far.saved_at().or(self.session_file.take());
        let heard = self.so_far.asks.lock().unwrap_or_else(PoisonError::into_inner).take();
        if let Some(asks) = heard {
            self.session_asks = asks;
        }
    }

    /// On a copy: count what the running turn changed so far as the newest turn's changes, for
    /// `/diff`. `false` when no turn runs or it changed nothing yet.
    pub async fn look_at_running_turn(&mut self) -> bool {
        let Some(began) = self.so_far.with(|now| now.clone()) else { return false };
        self.turn_started_ms = began.at_ms;
        let Some(changes) = self.changes_since(Some(began.before), began.activity, &Cancel::new(), true).await else { return false };
        self.last_changes = Some(changes.clone());
        self.checkpoints.push(Checkpoint { turn: self.sessions.turns(), changes });
        true
    }
}

#[cfg(test)]
mod tests {
    use super::SoFar;

    #[test]
    fn a_text_cut_off_while_it_streams_is_kept_and_a_whole_one_counts_once() {
        let so_far = SoFar::default();
        so_far.saying("First ");
        so_far.saying("part.");
        so_far.said("First part.\n");
        so_far.saying("Then the par");
        assert_eq!(so_far.attempt().1, "First part.\n\nThen the par");
    }
}
