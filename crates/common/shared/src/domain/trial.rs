//! What a routing trial records about each turn: which side of the trial the session is on,
//! who judged the turn, whether the answering provider changed from the turn before, and
//! whether the person overrode the route. Written on every audit line, so a trial reads its
//! evidence from the one log both front ends already write (see [`crate::domain::audit`]).
//!
//! Nothing here holds a prompt, a path or an answer: an export of these facts is numbers and
//! a few fixed words, which is what lets a person read it before they send it anywhere.

/// Which side of the trial a session is on, drawn once at its first turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Arm {
    /// No trial is running. Every line written before trials existed reads as this.
    #[default]
    Off,
    /// The person's declared default model, pinned for the whole session.
    Control,
    /// Automatic routing.
    Treatment,
}

impl Arm {
    /// The arm a fair coin gives: the low bit of `draw`.
    pub fn from_draw(draw: u64) -> Self {
        if draw & 1 == 0 {
            Self::Control
        } else {
            Self::Treatment
        }
    }
}

/// Who judged a turn before it was routed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Judge {
    /// Jev answered.
    Jev,
    /// The local keyword rules: Jev was not asked, not configured, or did not answer.
    Local,
}

/// How the person overrode the route for a turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Override {
    /// A model chosen with `/model` (or, in a trial, any `/model` after the session's arm was drawn).
    Command,
    /// Asked for in the message itself ("use codex", "don't use claude").
    Message,
}

/// The trial facts of one turn. All empty outside a trial, apart from `judge`,
/// `switched_provider` and `overridden`, which are recorded on every turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct TrialFacts {
    pub arm: Arm,
    /// A random number shared by every turn of one trial session, so turns group into
    /// sessions without naming the folder or the conversation; 0 outside a trial.
    pub session: u64,
    /// `None` when nothing judged the turn (routing off, or the turn never reached routing).
    pub judge: Option<Judge>,
    /// The provider that answered differs from the one that answered the session's previous
    /// answered turn.
    pub switched_provider: bool,
    pub overridden: Option<Override>,
    /// In a trial: whether the repository has its own check command, so its turns carry a
    /// verdict the router did not produce. `None` outside a trial.
    pub measured: Option<bool>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_coin_reads_only_the_low_bit() {
        assert_eq!(Arm::from_draw(0), Arm::Control);
        assert_eq!(Arm::from_draw(1), Arm::Treatment);
        assert_eq!(Arm::from_draw(u64::MAX - 1), Arm::Control);
        assert_eq!(Arm::from_draw(u64::MAX), Arm::Treatment);
    }

    #[test]
    fn an_empty_record_is_outside_a_trial() {
        let facts = TrialFacts::default();
        assert_eq!(facts.arm, Arm::Off);
        assert_eq!((facts.session, facts.judge, facts.switched_provider, facts.overridden, facts.measured), (0, None, false, None, None));
    }
}
