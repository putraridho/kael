//! The routing trial inside a session: the draw at its first turn, and the facts every turn
//! records (see [`crate::domain::trial`]).

use std::hash::{BuildHasher, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};

use kael_routing::domain::decide::{Pin, PinOrigin};
use kael_shared::domain::trial::{Arm, Judge, Override, TrialFacts};

use crate::application::judged::Judged;
use crate::application::turn_report::TurnReport;
use crate::domain::trial::{TrialState, CHECK_NAME};
use super::Engine;

/// Where a draw's randomness comes from; tests pass their own.
pub type Coin = Box<dyn Fn() -> u64 + Send + Sync>;

/// A number no one can predict or choose: the standard library's per-process random hash
/// keys, which differ for every call.
pub fn fresh_draw() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
    hasher.write_u64(NEXT.fetch_add(1, Ordering::Relaxed));
    hasher.finish()
}

impl Engine {
    /// Run a trial whose control side pins `control`, or none (`None`); the binaries read
    /// `JEV_TRIAL` instead (see [`crate::domain::trial`]).
    pub fn with_trial(mut self, control: Option<Pin>) -> Self {
        self.trial = TrialState::new(control.map_or_else(Default::default, |control| crate::domain::trial::TrialSetting::On { control }));
        self
    }

    /// Draw sides with `coin` instead of real randomness.
    pub fn with_trial_coin(mut self, coin: Coin) -> Self {
        self.trial_coin = std::sync::Arc::new(coin);
        self
    }

    /// The side this session drew; `None` before its first turn and outside a trial.
    pub fn trial_arm(&self) -> Option<Arm> {
        self.trial.arm
    }

    /// Why `JEV_TRIAL` could not be read, when it could not; the trial is then off.
    pub fn trial_problem(&self) -> Option<&str> {
        self.trial.problem.as_deref()
    }

    /// The model the control side pins, while a trial is on.
    pub fn trial_control(&self) -> Option<&Pin> {
        self.trial.setting.control()
    }

    /// What the last turn recorded for the trial, for its audit line.
    pub fn last_trial_facts(&self) -> TrialFacts {
        self.trial.last
    }

    /// The trial facts of a turn that ended before it reached the engine's routing (an abandoned
    /// one): the session's side, and nothing about a route.
    pub fn trial_facts_between_turns(&self) -> TrialFacts {
        TrialFacts { arm: self.trial.arm.unwrap_or_default(), session: self.trial.session, measured: self.measured(), ..TrialFacts::default() }
    }

    /// Before a turn is routed: draw the session's side when it has none, and read who judged
    /// the turn and whether the person overrode the route.
    pub(super) fn begin_trial_turn(&mut self, judged: &Judged) -> TrialFacts {
        if self.trial.needs_draw() {
            self.draw_trial_side();
        }
        let judge = match judged {
            Judged::Providers(Some(_)) => Some(Judge::Jev),
            Judged::Providers(None) => Some(Judge::Local),
            Judged::Legacy(want) => (!want.signals.is_null()).then_some(Judge::Jev),
        };
        let overridden = if self.asked.want().is_some() || self.asked.avoid_summary().is_some() {
            Some(Override::Message)
        } else if self.pin_origin == PinOrigin::User && self.overrides_trial_pin() {
            Some(Override::Command)
        } else {
            None
        };
        TrialFacts { judge, overridden, switched_provider: false, ..self.trial_facts_between_turns() }
    }

    /// After a turn: whether it switched provider, and the facts kept for its audit line.
    pub(super) fn end_trial_turn(&mut self, mut facts: TrialFacts, report: &TurnReport) {
        let answered = report.provider.filter(|_| report.status == kael_session::domain::turn_status::TurnStatus::Answered);
        facts.switched_provider = self.trial.switched_to(answered);
        self.trial.last = facts;
    }

    /// A pin the person chose: outside a trial any pin but `auto`, in one any `/model` since
    /// the draw (also back to `auto` on the control side).
    fn overrides_trial_pin(&self) -> bool {
        if self.trial.arm.is_some() {
            !self.trial.own_pin
        } else {
            !matches!(self.pin, Pin::Auto)
        }
    }

    fn measured(&self) -> Option<bool> {
        self.trial.arm.map(|_| self.trial.check.is_some())
    }

    /// The session's side of the trial, and its pin and check in place.
    fn draw_trial_side(&mut self) {
        let (draw, session) = ((self.trial_coin)(), (self.trial_coin)());
        let Some(pin) = self.trial.take_draw(draw, session) else { return };
        self.pin = pin;
        self.pin_origin = PinOrigin::User;
        let check = kael_shared::domain::kael_names::project_file_with(&self.dir, CHECK_NAME, &|p| self.host.exists(p));
        self.trial.check = self.host.read_text(&check).ok().as_deref().and_then(TrialState::check_from);
    }

    /// The trial's own check for this repository, which a trial runs in place of `/verify`'s.
    pub(super) fn trial_check(&self) -> Option<&str> {
        self.trial.arm.and(self.trial.check.as_deref())
    }
}
