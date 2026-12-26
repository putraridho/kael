//! Which model answers this turn, given what Jev said and what the session is doing.
//!
//! [`catalog`] knows which models exist and which are usable; Jev says what kind of
//! task a turn is. This module is the policy in between: it turns those inputs into
//! ONE model for the turn, and a plain-words reason for the `[route]` line.
//!
//! It is pure on purpose. Every input (Jev's signals, the pin, usability, billing,
//! plan utilisation) is passed in and the only memory is [`RoutingState`], so each
//! rule is a unit test and the caller owns all IO, clocks and env reads.
//!
//! The thing the rules protect is the warm session. Switching provider costs a cold
//! session plus a handoff, so a provider change only happens when the evidence says
//! the work really changed (see `switch_gate`); within a provider a downgrade is delayed
//! (cache) and an upgrade is immediate (quality) unless a large warm cache is at stake, in
//! which case the current model takes the turn at full effort and the upgrade waits for
//! evidence: a failed check or a correction moves the next turn up a tier (see `stickiness`).
//!
//! The rules live in the child modules (`task`, `pinned`, `auto`, `situation`, `switch_gate`,
//! `stickiness`); this file keeps the inputs, the outputs and the entry points.

use self::auto::auto_choice;
use self::pinned::{pin_model, pin_provider};
use self::task::{effective_task, task_label};
use kael_catalog::domain::model_table::{
    Allowances, MODEL_CHEAP, MODEL_MID, MODEL_STRONG, ModelSpec, Overrides, TaskType, Usable, chain_with, find, last_resort, models,
};
use kael_judgment::domain::orchestration::Orchestration;
use kael_judgment::domain::security::Security;
use kael_judgment::domain::thresholds::TOP_THRESHOLD;
use kael_judgment::domain::want::ProviderWant;
use kael_shared::ProviderId;
use crate::domain::track_record::TrackRecords;
use crate::domain::warm_cache::WarmCache;

/// What `/model` pinned. A pin is never silently overridden.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Pin {
    /// Route automatically.
    #[default]
    Auto,
    /// Any model of this provider; the best one for the task is chosen.
    Provider(ProviderId),
    /// Exactly this model.
    Model(ProviderId, String),
}

/// Who set the pin. A person's own pin is never overridden; a pin that came from the repo's
/// team file is a default that the person's routing rules (`avoid`, `only`) still bind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PinOrigin {
    #[default]
    User,
    Team,
}

impl Pin {
    /// The provider the pin holds turns to; `None` for `auto`.
    pub fn provider(&self) -> Option<ProviderId> {
        match self {
            Self::Auto => None,
            Self::Provider(p) | Self::Model(p, _) => Some(*p),
        }
    }

    /// Read the argument of `/model`: `auto`, a provider (`codex`), one model
    /// (`codex:gpt-6.1-sol`), or the old Claude aliases `sonnet|opus|haiku`. The one
    /// place the syntax lives; a model id must exist in the catalog, so a typo is
    /// reported instead of pinning something that can never run.
    pub fn parse(arg: &str) -> Result<Pin, String> {
        let arg = arg.trim().to_ascii_lowercase();
        let alias = |id: &str| Ok(Pin::Model(ProviderId::Claude, id.to_string()));
        match arg.as_str() {
            "auto" => Ok(Pin::Auto),
            "haiku" => alias(MODEL_CHEAP),
            "sonnet" => alias(MODEL_MID),
            "opus" => alias(MODEL_STRONG),
            _ => match arg.split_once(':') {
                None => arg.parse().map(Pin::Provider),
                Some((provider, model)) => {
                    let provider: ProviderId = provider.parse()?;
                    if find(provider, model).is_none() {
                        let known: Vec<_> = models().iter().filter(|m| m.provider == provider).map(|m| m.id).collect();
                        return Err(format!("unknown model `{model}` for {provider} (known: {})", known.join(", ")));
                    }
                    Ok(Pin::Model(provider, model.to_string()))
                }
            },
        }
    }
}

impl std::fmt::Display for Pin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Auto => f.write_str("auto"),
            Self::Provider(p) => write!(f, "{p}"),
            Self::Model(p, id) => write!(f, "{p}:{id}"),
        }
    }
}

/// Who judged the turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignalSource {
    Jev,
    /// The local keyword rules, used when Jev is not asked or does not answer.
    LocalRules,
}

/// Everything Jev (or the local rules) judged about the turn. The caller builds it from
/// Jev's answers and the keyword scan, so this module never calls Jev or reads the prompt.
#[derive(Debug, Clone)]
pub struct Signals {
    pub source: SignalSource,
    pub task: TaskType,
    pub task_confidence: f64,
    pub very_hard_p: f64,
    pub security_p: f64,
    pub edit_p: f64,
    /// Probability the turn continues the previous work (low = a new task).
    pub continues_p: f64,
    /// Probability the user is correcting the previous answer, when it was asked.
    pub correction_p: Option<f64>,
    /// Whether the request splits into separate pieces (orchestration's trigger), and the
    /// sequence veto.
    pub orchestration: Orchestration,
    pub security_keywords: Security,
}

impl From<&ProviderWant> for Signals {
    fn from(w: &ProviderWant) -> Self {
        Self {
            source: SignalSource::Jev,
            task: w.task,
            task_confidence: w.task_confidence,
            very_hard_p: w.very_hard_p,
            security_p: w.security_p,
            edit_p: w.edit_p,
            continues_p: w.continues_p,
            correction_p: w.correction_p,
            orchestration: w.orchestration,
            security_keywords: w.security_keywords,
        }
    }
}

/// What the router remembers between turns.
#[derive(Debug, Clone, Default)]
pub struct RoutingState {
    /// The model the last turn really ran on.
    pub current: Option<(ProviderId, String)>,
    /// Consecutive turns the current model was kept although the chain wanted a lower tier.
    held: u32,
    /// What the last answering provider has cached; leaving it costs a rebuild.
    pub warm: Option<WarmCache>,
    /// A provider whose backend served a different model than asked last turn; automatic
    /// routing stays away from it until the session ends (or `/new`). Pins to it are
    /// reported, never silently swapped.
    pub steered_off: Option<ProviderId>,
}

impl RoutingState {
    fn current_spec(&self) -> Option<&'static ModelSpec> {
        let (provider, id) = self.current.as_ref()?;
        find(*provider, id)
    }
}

/// What the previous turn left that counts against the model that did it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Setback {
    /// The project's check failed on its changes.
    FailedCheck,
    /// The person undid its changes.
    Reverted,
}

impl Setback {
    fn words(self) -> &'static str {
        match self {
            Self::FailedCheck => "a failed check",
            Self::Reverted => "an undone change",
        }
    }
}

/// How the decision bent the plain "chain's best model" answer, for the caller's effort choice.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Adjustment {
    #[default]
    None,
    /// The task asks for a stronger model, but a large warm cache is at stake: the current
    /// model takes the turn and should think as hard as it can.
    UpgradeWaiting,
    /// Moved up a tier because the previous work failed, was undone or was corrected.
    MovedUp,
}

/// All inputs of one routing decision.
#[derive(Clone, Copy)]
pub struct RouteInput<'a> {
    /// `None` when Jev was unavailable.
    pub signals: Option<&'a Signals>,
    pub prompt_words: usize,
    pub pin: &'a Pin,
    pub usable: &'a Usable,
    pub allow: &'a Allowances,
    pub overrides: &'a Overrides,
    pub context_tokens: u64,
    /// Fraction of the plan's quota used (0..1); only Claude is steered on it.
    pub plan_utilization: &'a dyn Fn(ProviderId) -> Option<f64>,
    /// A native subscription has spare allowance in a known window near reset.
    pub expiring_headroom: &'a dyn Fn(ProviderId) -> bool,
    /// Now, in ms since 1970: how much of the warm cache's window is left.
    pub now_ms: u64,
    /// What accepted work says about each model; `None` keeps the evidence-ranked chains as they are.
    pub records: Option<&'a TrackRecords>,
    /// The prompt names a video file ([`situation::mentions_video`]): the best measured model for
    /// video leads.
    pub video: bool,
    /// The previous turn's work failed its check or was undone; `None` when it held up or
    /// nothing was checked.
    pub setback: Option<Setback>,
    /// Whether an upgrade may wait on a large warm cache (see `stickiness`). Off makes every
    /// upgrade immediate.
    pub defer_upgrades: bool,
    /// A bounded quality retry may widen the default task chain to this tier. User chains
    /// stay authoritative; no candidate below this floor may be selected.
    pub minimum_tier: Option<kael_catalog::domain::model_table::Tier>,
}

/// The model for this turn and why, for the `[route]` line.
#[derive(Debug, Clone)]
pub struct RouteDecision {
    pub spec: &'static ModelSpec,
    pub task: TaskType,
    pub reason: String,
    pub switched_provider: bool,
    /// The model is a lower tier than the chain's normal best.
    pub dropped_tier: bool,
    pub adjustment: Adjustment,
    /// Something judged the turn (Jev or the local rules), so `task` is more than a default.
    pub judged: bool,
    /// The judgment says the work is very hard (the same line that opens the top chain).
    pub very_hard: bool,
    /// A plain continuation of the previous turn with no task of its own ("ok", "go on").
    pub follow_up: bool,
    /// The rule that picked the model, for the turn's record.
    pub rule: Rule,
    /// What changed the chain before the rule picked from it.
    pub shaped_by: Vec<Shaping>,
}

/// Why no model can be chosen; the caller tells the user instead of guessing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NoRoute {
    /// The privacy policy, the failover policy or a routing rule of the user's left no model.
    Refused { why: String },
    /// No usable, allowed model exists for this kind of task (Security with only
    /// DeepSeek, Grok or OpenCode Go available lands here, by design).
    NothingUsable { task: TaskType },
    /// The `/model` pin cannot be served; it is reported, never swapped for another model.
    PinUnusable { what: String },
    /// What the person ruled out in a message ("never use claude") leaves no model; it is
    /// said plainly, and nothing ruled out is used instead.
    Asked { why: String },
}

impl std::fmt::Display for NoRoute {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NothingUsable { task } => write!(f, "no usable model for {task} work"),
            Self::PinUnusable { what } | Self::Refused { why: what } | Self::Asked { why: what } => f.write_str(what),
        }
    }
}

impl std::error::Error for NoRoute {}

/// The chosen model before it is wrapped into a [`RouteDecision`].
struct Choice {
    rule: Rule,
    spec: &'static ModelSpec,
    why: String,
    dropped_tier: bool,
    adjustment: Adjustment,
    shaped_by: Vec<Shaping>,
}

impl Choice {
    fn plain(rule: Rule, spec: &'static ModelSpec, why: String, dropped_tier: bool) -> Self {
        Self { rule, spec, why, dropped_tier, adjustment: Adjustment::None, shaped_by: Vec::new() }
    }
}

/// Whether the turn is security work, by the rule that also picks its models.
pub fn is_security_work(signals: &Signals) -> bool {
    effective_task(Some(signals)).0 == TaskType::Security
}

/// Choose the model for this turn. Updates only the hold counter; call
/// [`record_turn`] once the turn has really run, because failover may differ.
pub fn decide(state: &mut RoutingState, input: &RouteInput) -> Result<RouteDecision, NoRoute> {
    let (task, source) = effective_task(input.signals);
    let very_hard = input.signals.is_some_and(|s| s.very_hard_p >= TOP_THRESHOLD);
    let chain = match input.minimum_tier {
        Some(floor) if input.overrides.get(task).is_none() => {
            let pool: Vec<_> = models().iter().filter(|m| m.routed && !m.very_hard_only && m.tier >= floor).collect();
            let mut ranked = kael_catalog::domain::evidence::rank(&pool, kael_catalog::domain::evidence::Basis::Task(task), kael_catalog::domain::evidence::Unmeasured::ByTier);
            ranked.sort_by_key(|m| (m.tier, state.current.as_ref().is_none_or(|(p, _)| *p != m.provider)));
            ranked
        }
        floor => {
            let left = if input.overrides.get(task).is_none() { last_resort(task) } else { Vec::new() };
            chain_with(task, very_hard, input.overrides).into_iter().chain(left).filter(|m| floor.is_none_or(|floor| m.tier >= floor)).collect()
        }
    };
    let mut choice = match input.pin {
        Pin::Auto => auto_choice(state, input, task, source, &chain)?,
        Pin::Provider(p) => {
            state.held = 0;
            pin_provider(*p, input, task, &chain)?
        }
        Pin::Model(p, id) => {
            state.held = 0;
            pin_model(*p, id, input, task)?
        }
    };
    if input.minimum_tier.is_some() {
        choice.shaped_by.push(Shaping::RetryFloor);
    }
    if input.overrides.get(task).is_some() {
        choice.shaped_by.push(Shaping::OwnChain);
    }
    let switched_provider = state.current.as_ref().is_some_and(|(p, _)| *p != choice.spec.provider);
    let reason = format!(
        "task: {} → {} {}; {}",
        task_label(task, source, input.signals),
        choice.spec.provider,
        choice.spec.id,
        choice.why
    );
    Ok(RouteDecision {
        spec: choice.spec,
        task,
        reason,
        switched_provider,
        dropped_tier: choice.dropped_tier,
        adjustment: choice.adjustment,
        judged: source != task::TaskSource::NoSignals,
        very_hard,
        follow_up: task == TaskType::Unclear && input.signals.is_some_and(switch_gate::continues),
        rule: choice.rule,
        shaped_by: choice.shaped_by,
    })
}

/// Remember the model the turn really ran on. A different model starts a fresh cache,
/// so the hold counter restarts.
pub fn record_turn(state: &mut RoutingState, spec: &ModelSpec) {
    let now = (spec.provider, spec.id.to_string());
    if state.current.as_ref() != Some(&now) {
        state.held = 0;
        state.current = Some(now);
    }
}

mod auto;
mod pinned;
mod rule;
pub use rule::{Rule, Shaping};
mod stickiness;
pub mod situation;
mod switch_gate;
mod task;
#[cfg(test)]
mod tests;
