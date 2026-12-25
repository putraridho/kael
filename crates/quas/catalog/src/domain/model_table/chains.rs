use super::models::{allowed_for, models};
use super::{ModelSpec, Overrides, TaskType, Tier};
use crate::domain::evidence::{rank, tiers, Basis, Unmeasured};
use kael_shared::ProviderId;

/// Apply the two filters every chain must pass, whatever its source.
fn admit(
    specs: impl IntoIterator<Item = &'static ModelSpec>,
    task: TaskType,
    very_hard: bool,
) -> Vec<&'static ModelSpec> {
    specs.into_iter().filter(|s| (very_hard || !s.very_hard_only) && allowed_for(task, s)).collect()
}

/// Best-first models for `task`, ranked by measured evidence (see [`crate::domain::evidence`]):
/// every routed catalog model of the task's tiers, measured ones by score with ties settled by
/// cost, unmeasured ones after them by tier. `very_hard_only` models appear only if `very_hard`,
/// and OpenCode's Go plan, which has no top model, then comes last.
pub fn default_chain(task: TaskType, very_hard: bool) -> Vec<&'static ModelSpec> {
    let band = tiers(task);
    let pool = admit(models().iter().filter(|s| s.routed && band.contains(&s.tier)), task, very_hard);
    let mut chain = rank(&pool, Basis::Task(task), Unmeasured::ByTier);
    if very_hard {
        chain.sort_by_key(|s| s.provider == ProviderId::OpenCodeGo);
    }
    chain
}

/// What is left for work that needs a top model when none can take it: the everyday models of
/// OpenCode's Go plan, which has nothing stronger, best first. Empty for other work, and for
/// security work.
pub fn last_resort(task: TaskType) -> Vec<&'static ModelSpec> {
    if task.needed_tier() < Tier::Top {
        return Vec::new();
    }
    let go = models().iter().filter(|s| s.provider == ProviderId::OpenCodeGo && s.routed && s.tier == Tier::Everyday);
    rank(&admit(go, task, false), Basis::Task(task), Unmeasured::ByTier)
}

/// Like [`default_chain`], but an override replaces the default list. The hard filters still
/// apply to overrides, so a config file cannot send Security to DeepSeek.
pub fn chain_with(task: TaskType, very_hard: bool, overrides: &Overrides) -> Vec<&'static ModelSpec> {
    match overrides.get(task) {
        Some(list) => admit(list.iter().copied(), task, very_hard),
        None => default_chain(task, very_hard),
    }
}

/// The legacy (routing off) tiers, cheapest first: what [`tier_ladder`] is asked for.
pub const LADDER_TIERS: [Tier; 3] = [Tier::Light, Tier::Everyday, Tier::Top];

/// Every routed model of `tier`, from any provider, best measured first: the models routing
/// off chooses from at that tier. No provider comes before another; a model's place is its
/// measured score on the work the tier stands for (simple edits, features, hard debugging),
/// with unmeasured models after the measured ones. Top work may be security work routing off
/// does not judge, so the top rung keeps the security filter. `very_hard_only` models stay out.
pub fn tier_ladder(tier: Tier) -> Vec<&'static ModelSpec> {
    let (task, filter) = match tier {
        Tier::Light => (TaskType::SimpleEdit, TaskType::SimpleEdit),
        Tier::Everyday => (TaskType::Feature, TaskType::Feature),
        Tier::Top => (TaskType::HardDebug, TaskType::Security),
    };
    let pool = admit(models().iter().filter(|s| s.routed && s.tier == tier), filter, false);
    rank(&pool, Basis::Task(task), Unmeasured::AsGiven)
}
