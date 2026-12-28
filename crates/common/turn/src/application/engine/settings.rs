//! What a person may change while a turn runs, and how the change reaches the turn.
//!
//! A turn holds its [`Engine`] until it ends. The front runs the person's commands on a copy of
//! it meanwhile ([`Engine::beside`]) and sends what they set through a channel. The turn takes up
//! at once what the running answer can follow, and moves the answer over for a model, an effort or
//! a mode it cannot; the rest counts from its next step.

use std::sync::Arc;

use kael_approval::application::extension_hooks::Hooks;
use kael_approval::domain::mode::Mode;
use kael_catalog::domain::model_table::ModelSpec;
use kael_routing::domain::decide::Pin;
use kael_session::domain::session_name::SessionName;
use crate::domain::effort::EffortSetting;
use crate::domain::failover_policy::FailoverPolicy;
use crate::domain::privacy::Policy;
use crate::domain::team_choice::Grilling;
use crate::domain::verify_mode::VerifyMode;
use super::Engine;

/// The settings a command changes, as an engine holds them at one moment.
#[derive(Debug, Clone)]
pub struct Settings {
    pub pin: Pin,
    /// How often a model was picked: the same one again counts for an answer that left it.
    picks: u32,
    pub effort: EffortSetting,
    pub mode: Mode,
    /// The chat is saved in that mode already, or another program picked it: not for the turn to save.
    mode_saved: bool,
    /// The mode the chat is saved in, as far as this engine knows.
    saved_mode: Option<Mode>,
    /// How often `/model asks clear` was used: a message sets asks too, on the engine alone.
    asks_dropped: u32,
    lifted: Vec<String>,
    enabled: bool,
    orchestrate: bool,
    grilling: Grilling,
    persistent: Option<bool>,
    show_thinking: Option<bool>,
    uncensored_model: Option<&'static ModelSpec>,
    verify: VerifyMode,
    failover: FailoverPolicy,
    privacy: Policy,
    hooks: Arc<Hooks>,
    name: Option<SessionName>,
}

/// The mode an engine goes back to when a command that runs in a mode of its own is done.
#[derive(Debug, Clone, Copy)]
pub(super) struct Lent {
    before: Mode,
    /// The command only reads (`/review`, `/compact`): no mode the person picks changes that.
    read_only: bool,
}

/// Where a running turn hears of new settings.
#[derive(Debug, Clone)]
pub(super) struct Feed {
    pub(super) news: tokio::sync::watch::Receiver<Settings>,
    /// The settings the engine took up last.
    pub(super) taken: Settings,
}

impl Settings {
    /// What may leave this computer.
    pub(super) fn privacy(&self) -> &Policy {
        &self.privacy
    }

    /// Go on in `mode`; `saved` when the chat needn't be saved in it any more.
    pub fn put_mode(&mut self, mode: Mode, saved: bool) {
        self.mode = mode;
        self.mode_saved = saved;
    }
}

impl Engine {
    /// The settings as they are now.
    pub fn settings(&self) -> Settings {
        Settings {
            pin: self.pin.clone(),
            picks: self.picks,
            effort: self.effort,
            mode: self.persons_mode(),
            mode_saved: self.mode_saved,
            saved_mode: self.saved_mode,
            asks_dropped: self.asks_dropped,
            lifted: self.lifted.clone(),
            enabled: self.enabled,
            orchestrate: self.orchestrate,
            grilling: self.grilling,
            persistent: self.persistent,
            show_thinking: self.show_thinking,
            uncensored_model: self.uncensored_model,
            verify: self.quality.verify.clone(),
            failover: self.guards.failover,
            privacy: self.guards.privacy.clone(),
            hooks: self.hooks.clone(),
            name: self.sessions.full_name().cloned(),
        }
    }

    /// Run in `mode` until [`Engine::take_back_mode`], for a command that asks for its own.
    pub fn lend_mode(&mut self, mode: Mode) {
        self.lent.push(Lent { before: self.mode, read_only: mode == Mode::Plan });
        self.mode = mode;
        self.so_far.set_read_only(self.runs_read_only());
        self.tell_workers(false);
    }

    /// The command is done: go back to the mode before it, or to what the person picked meanwhile.
    pub fn take_back_mode(&mut self) {
        if let Some(lent) = self.lent.pop() {
            self.mode = lent.before;
        }
        self.so_far.set_read_only(self.runs_read_only());
        self.tell_workers(false);
    }

    /// The mode the person is in, whatever a command runs in now.
    pub fn persons_mode(&self) -> Mode {
        self.lent.first().map_or(self.mode, |lent| lent.before)
    }

    pub(super) fn runs_read_only(&self) -> bool {
        self.lent.last().is_some_and(|lent| lent.read_only)
    }

    /// The person picks `mode` while commands may run in one of their own: it counts at once,
    /// but for a command that only reads, after it.
    fn pick_mode(&mut self, mode: Mode) {
        let mut open = true;
        for lent in &mut self.lent {
            if open {
                lent.before = mode;
            }
            open = !lent.read_only;
        }
        if open {
            self.mode = mode;
        }
        self.mode_changed();
    }

    /// `mode` was picked for this conversation in another program that has it open, which saved it
    /// there: it counts here as a pick does, and is not saved again, or that would undo a later one.
    pub fn take_over_mode(&mut self, mode: Mode) {
        self.mode_saved = true;
        self.pick_mode(mode);
    }

    /// Hear of new settings from `news` while the next turn runs; `None` hears of none.
    pub fn follow_settings(&mut self, news: Option<tokio::sync::watch::Receiver<Settings>>) {
        self.feed = news.map(|news| {
            let taken = news.borrow().clone();
            Feed { news, taken }
        });
    }

    /// The turn is over, and `after` is what the person left set on a copy that began with
    /// `before`: take up all they changed. What the turn took up on its way counts as `before` too,
    /// so a setting they changed and changed back is as they left it.
    pub fn take_settings(&mut self, before: &Settings, after: Settings) {
        let taken = self.feed.take().map(|feed| feed.taken);
        for from in std::iter::once(before).chain(&taken) {
            if after.mode != from.mode {
                self.mode = after.mode;
                self.mode_saved = after.mode_saved;
                self.mode_changed();
            }
            self.take_other_settings(from, after.clone());
        }
    }

    /// Take up what the person set since the turn was asked for, before it begins.
    pub fn hear_settings(&mut self) {
        self.take_news();
    }

    /// The running turn takes up what is new. `true` when the person picked a model, or one they
    /// had picked counts now.
    pub(super) fn take_news(&mut self) -> bool {
        let Some(feed) = &self.feed else { return false };
        let (before, after) = (feed.taken.clone(), feed.news.borrow().clone());
        let was = self.effective_pin().0;
        let picked = after.picks != before.picks;
        if picked {
            self.asked.follow(&after.pin);
            if let Some(planner) = self.calling_back.as_mut() {
                planner.clear();
            }
        }
        if after.asks_dropped != before.asks_dropped {
            self.asked.forget_session();
        }
        if after.mode != before.mode {
            self.mode_saved = after.mode_saved;
            self.pick_mode(after.mode);
        }
        if let Some(feed) = self.feed.as_mut() {
            feed.taken = after.clone();
        }
        self.take_other_settings(&before, after);
        picked || self.effective_pin().0 != was
    }

    /// The rest of them. The mode a copy saved, or heard from another program, is no news to this
    /// engine either.
    fn take_other_settings(&mut self, before: &Settings, after: Settings) {
        if after.saved_mode != before.saved_mode {
            self.saved_mode = after.saved_mode;
        }
        if after.pin != before.pin {
            self.set_pin(after.pin);
        }
        if after.effort != before.effort {
            self.effort = after.effort;
        }
        if after.asks_dropped != before.asks_dropped {
            self.session_asks.clear();
            self.asks_dropped = after.asks_dropped;
        }
        if after.lifted != before.lifted {
            self.lifted = after.lifted;
        }
        if after.enabled != before.enabled {
            self.enabled = after.enabled;
        }
        if after.orchestrate != before.orchestrate {
            self.orchestrate = after.orchestrate;
        }
        if after.grilling != before.grilling {
            self.grilling = after.grilling;
        }
        if after.persistent != before.persistent {
            self.persistent = after.persistent;
        }
        if after.show_thinking != before.show_thinking {
            self.show_thinking = after.show_thinking;
        }
        if after.uncensored_model.map(|m| m.id) != before.uncensored_model.map(|m| m.id) {
            self.uncensored_model = after.uncensored_model;
        }
        if after.verify != before.verify {
            self.quality.verify = after.verify;
        }
        if after.failover != before.failover {
            self.guards.failover = after.failover;
        }
        if after.privacy != before.privacy {
            self.guards.privacy = after.privacy;
        }
        if !Arc::ptr_eq(&after.hooks, &before.hooks) {
            self.hooks = after.hooks;
        }
        if after.name != before.name {
            self.sessions.put_name(after.name);
        }
    }
}
