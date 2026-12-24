//! Which models a turn may go to: the pure rules over what the probes found, the
//! cooldowns in force and the models a provider refused.

use std::collections::HashSet;

use kael_backend::ProviderId;
use kael_catalog::domain::model_table as catalog;
use kael_catalog::domain::model_table::{Allowances, Usable};
use crate::domain::availability;
use crate::domain::availability::{Availability, State};
use crate::domain::reset_time::cooldowns::Cooldowns;

/// Models billed as extra credits are allowed exactly when the Claude plan includes them
/// (Max and Ultra). Per-token models are allowed exactly when a per-token provider (DeepSeek,
/// or an uncensored host) is Ready, because configuring its key is the user's agreement to pay
/// per token; another provider's per-token models stay out because it is not Ready.
pub fn allowances_for(avail: &[Availability]) -> Allowances {
    Allowances {
        credits: claude_plan_includes_fable(avail),
        per_token: per_token_ready(avail),
    }
}

/// Whether a plan label includes the extra-credit models (Max and Ultra do; Pro does not).
/// The label comes from `claude auth status` (`planTier`, else `subscriptionType`), so it
/// is re-read on every probe and follows a plan change.
pub fn plan_includes_extra_credits(plan: &str) -> bool {
    let plan = plan.to_ascii_lowercase();
    plan.contains("max") || plan.contains("ultra")
}

/// Whether the logged-in Claude plan includes Fable (Max and Ultra do; Pro does not).
fn claude_plan_includes_fable(avail: &[Availability]) -> bool {
    avail.iter().any(|a| {
        a.provider == ProviderId::Claude
            && a.state == State::Ready
            && a.plan.as_deref().is_some_and(plan_includes_extra_credits)
    })
}

fn per_token_ready(avail: &[Availability]) -> bool {
    avail.iter().any(|a| matches!(a.provider, ProviderId::DeepSeek | ProviderId::Oathbreaker | ProviderId::NanoGpt) && a.state == State::Ready)
}

/// The models a turn may go to: those of Ready providers (narrowed by the login's
/// own model list), minus providers cooling down and models a provider refused.
pub fn usable_from(
    avail: &[Availability],
    cooldowns: &Cooldowns,
    unusable: &HashSet<(ProviderId, String)>,
    now_ms: u64,
) -> Usable {
    let catalog_ids = |p: ProviderId| {
        catalog::models().iter().filter(|m| m.provider == p && !m.only_when_listed).map(|m| m.id.to_string()).collect::<Vec<_>>()
    };
    let pin_only: Vec<(ProviderId, String)> = avail
        .iter()
        .filter(|a| a.state == State::Ready && a.models.is_none() && cooldowns.active(a.provider, now_ms).is_none())
        .flat_map(|a| {
            catalog::models()
                .iter()
                .filter(move |m| m.provider == a.provider && m.only_when_listed)
                .map(|m| (m.provider, m.id.to_string()))
        })
        .filter(|pair| !unusable.contains(pair))
        .collect();
    Usable::new(
        availability::usable::usable_models(avail, &catalog_ids)
            .into_iter()
            .filter(|(p, _)| cooldowns.active(*p, now_ms).is_none())
            .filter(|pair| !unusable.contains(pair)),
    )
    .with_pin_only(pin_only)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ProviderId::DeepSeek;

    fn availability(provider: ProviderId, state: State) -> Availability {
        Availability { provider, state, plan: None, models: None, detail: String::new(), verified: true }
    }

    #[test]
    fn per_token_models_follow_the_deepseek_key() {
        let ready = [availability(DeepSeek, State::Ready)];
        let no_key = [availability(DeepSeek, State::NoKey)];
        assert_eq!(allowances_for(&ready), Allowances { credits: false, per_token: true });
        assert_eq!(allowances_for(&no_key), Allowances { credits: false, per_token: false });
        assert!(!allowances_for(&[]).credits);
    }

    #[test]
    fn plan_labels_are_matched_case_insensitively() {
        for included in ["max_5x", "MAX_5X", "max_20x", "Max 5x", "Ultra", "ULTRA"] {
            assert!(plan_includes_extra_credits(included), "{included}");
        }
        for excluded in ["pro", "Pro", "free", "Team-Premium 5x", ""] {
            assert!(!plan_includes_extra_credits(excluded), "{excluded}");
        }
    }

    #[test]
    fn a_max_or_ultra_claude_plan_allows_fable_but_pro_does_not() {
        let claude = |plan: &str| Availability {
            provider: ProviderId::Claude,
            state: State::Ready,
            plan: Some(plan.into()),
            models: None,
            detail: String::new(),
            verified: true,
        };
        assert!(allowances_for(&[claude("max_5x")]).credits);
        assert!(allowances_for(&[claude("Ultra")]).credits);
        assert!(!allowances_for(&[claude("pro")]).credits);
    }

    #[test]
    fn listed_only_models_require_the_provider_to_advertise_them() {
        let jitera = catalog::find(ProviderId::Codex, "jitera").unwrap();
        let jitera_small = catalog::find(ProviderId::Codex, "jitera-small").unwrap();
        let codex_sonnet = catalog::find(ProviderId::Codex, "claude-sonnet-5-5").unwrap();
        let codex_glm = catalog::find(ProviderId::Codex, "GLM-5.3-Flash-UNCENSORED-FP8").unwrap();
        let sol = catalog::find(ProviderId::Codex, "gpt-6.1-sol").unwrap();
        let none = Cooldowns::default();
        let empty = HashSet::new();

        let unlisted = usable_from(&[availability(ProviderId::Codex, State::Ready)], &none, &empty, 0);
        assert!(unlisted.contains(sol));
        assert!(!unlisted.contains(jitera));
        assert!(!unlisted.contains(jitera_small));
        assert!(!unlisted.contains(codex_sonnet));
        assert!(!unlisted.contains(codex_glm));

        let listed = Availability {
            models: Some(vec!["jitera".into(), "jitera-small".into(), "claude-sonnet-5-5".into(), "GLM-5.3-Flash-UNCENSORED-FP8".into()]),
            ..availability(ProviderId::Codex, State::Ready)
        };
        let usable = usable_from(&[listed], &none, &empty, 0);
        assert!(usable.contains(jitera));
        assert!(usable.contains(jitera_small));
        assert!(usable.contains(codex_sonnet));
        assert!(usable.contains(codex_glm));
        assert!(!usable.contains(sol));
    }
}
