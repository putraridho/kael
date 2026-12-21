//! Which of the router's rules picked a turn's model, and what shaped the chain it picked
//! from, as stable names for the turn's record (the `[route]` line says the same in words).
//! Kept apart from the words so a record can be grouped by rule without parsing prose.

/// The rule that picked the model. One per decision: the branch of `auto`, `pinned` or
/// `stickiness` that made the choice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rule {
    /// No model ran before in this conversation: the chain's best.
    FirstTurn,
    /// The model that ran last cannot take this turn, so the chain's best did.
    CurrentUnavailable,
    /// A lower tier has done this kind of work as well as the stronger model on accepted turns.
    Earned,
    /// The same model again: same task, warm session.
    WarmSession,
    /// The judgment was not confident enough to leave the current provider.
    NotConfident,
    /// The current model was kept: its warm cache outweighs a switch to an equal model.
    WarmCache,
    /// Switched provider to meet the task's quality floor.
    QualityFloor,
    /// Switched provider because the work changed.
    Switched,
    /// A stronger model of the same provider.
    Upgrade,
    /// A downgrade held back for the cache.
    HeldForCache,
    /// One tier down after easier turns.
    SteppedDown,
    /// The upgrade waits on a large warm cache: the current model takes it at full effort.
    UpgradeWaits,
    /// One tier up after the last work failed its check, was undone or is being corrected.
    MovedUp,
    /// Nothing judged the turn, so the current model kept it.
    NoJudgment,
    /// The current provider was steered off (plan nearly used, or it served the wrong model).
    SteeredOff,
    /// The best measured model for the turn's situation (a video) led.
    Situation,
    /// A native plan's spare allowance near its reset bought a stronger model.
    SpareAllowance,
    /// The `/model` (or team) pin to one model.
    PinnedModel,
    /// The `/model` (or team) pin to a provider.
    PinnedProvider,
}

impl Rule {
    /// The rule's name in the record.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::FirstTurn => "first_turn",
            Self::CurrentUnavailable => "current_unavailable",
            Self::Earned => "earned",
            Self::WarmSession => "warm_session",
            Self::NotConfident => "not_confident",
            Self::WarmCache => "warm_cache",
            Self::QualityFloor => "quality_floor",
            Self::Switched => "switched",
            Self::Upgrade => "upgrade",
            Self::HeldForCache => "held_for_cache",
            Self::SteppedDown => "stepped_down",
            Self::UpgradeWaits => "upgrade_waits",
            Self::MovedUp => "moved_up",
            Self::NoJudgment => "no_judgment",
            Self::SteeredOff => "steered_off",
            Self::Situation => "situation",
            Self::SpareAllowance => "spare_allowance",
            Self::PinnedModel => "pinned_model",
            Self::PinnedProvider => "pinned_provider",
        }
    }
}

/// What changed the chain before the rule picked from it. A decision may have several.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shaping {
    /// A provider was left out: its plan was nearly used, or it served the wrong model.
    SteeredOff,
    /// The user's own accepted work reordered the chain.
    Learned,
    /// The best measured model for the turn's situation (a long context, a video) led.
    Situation,
    /// The user wrote the chain for this kind of work.
    OwnChain,
    /// A quality retry raised the lowest tier allowed.
    RetryFloor,
}

impl Shaping {
    /// The name in the record.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::SteeredOff => "steered_off",
            Self::Learned => "learned",
            Self::Situation => "situation",
            Self::OwnChain => "own_chain",
            Self::RetryFloor => "retry_floor",
        }
    }
}
