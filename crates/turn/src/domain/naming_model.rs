//! Which models may write a session's name: the cheapest that can, never a top model.

use kael_catalog::domain::model_table::{tier_ladder, ModelSpec, Tier, Usable};

/// The reason a naming request is logged under in the turn log.
pub const NAMING_REASON: &str = "naming the session";

/// The tiers a name may come from, cheapest first. Naming is a few words; a top model is never
/// spent on it.
const NAMING_TIERS: [Tier; 2] = [Tier::Light, Tier::Everyday];

/// The models to try for a session name, in order: every usable model of the light tier, then of
/// the everyday tier, each tier best measured first. `admitted` is the caller's last word on a
/// model (privacy, budget, billing).
pub fn naming_candidates(usable: &Usable, admitted: impl Fn(&ModelSpec) -> bool) -> Vec<&'static ModelSpec> {
    NAMING_TIERS.into_iter().flat_map(tier_ladder).filter(|spec| usable.contains(spec) && admitted(spec)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use kael_shared::ProviderId::{Claude, Codex, DeepSeek, Gemini, Grok};

    #[test]
    fn the_cheapest_usable_tier_comes_first_and_top_models_never_name() {
        let usable = Usable::all_of([Claude, Codex, Gemini, Grok, DeepSeek]);
        let picks = naming_candidates(&usable, |_| true);
        assert!(!picks.is_empty());
        assert!(picks.iter().all(|s| s.tier != Tier::Top), "{picks:?}");
        let first_everyday = picks.iter().position(|s| s.tier == Tier::Everyday).unwrap_or(picks.len());
        assert!(picks[..first_everyday].iter().all(|s| s.tier == Tier::Light), "light models come first");
    }

    #[test]
    fn only_usable_and_admitted_models_are_offered() {
        let usable = Usable::all_of([Codex]);
        assert!(naming_candidates(&usable, |_| true).iter().all(|s| s.provider == Codex));
        assert!(naming_candidates(&usable, |s| s.provider != Codex).is_empty());
        assert!(naming_candidates(&Usable::all_of([]), |_| true).is_empty());
    }
}
