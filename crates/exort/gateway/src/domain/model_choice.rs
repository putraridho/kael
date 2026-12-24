//! The aliases Claude Code asks for, and the four real models the gateway can swap in for them.

use kael_catalog::domain::model_table::{MODEL_CHEAP, MODEL_MID, MODEL_STRONG, MODEL_TOP};
use kael_routing::domain::decide::Pin;
use kael_routing::domain::route_intent::RouteIntent;
use kael_shared::ProviderId;

/// The model `kael-claude` selects in Claude Code.
pub const ALIAS: &str = "kael";
/// The same model under its name from before the rename, which a Claude Code setting or an
/// older launcher may still select.
pub const OLD_ALIAS: &str = "jev-code";

/// Whether Claude Code asked for the gateway's model, under either name.
pub fn is_alias(model: &str) -> bool {
    model == ALIAS || model == OLD_ALIAS
}
pub const TIERS: [&str; 4] = [MODEL_CHEAP, MODEL_MID, MODEL_STRONG, MODEL_TOP];

/// The tier of the Claude model a message asks for. Another provider's model, or a provider
/// alone, names no tier: the gateway only ever answers with Claude.
pub fn asked_tier(asked: &RouteIntent) -> Option<usize> {
    match asked.want() {
        Some((Pin::Model(ProviderId::Claude, id), _)) => TIERS.iter().position(|tier| tier == id),
        _ => None,
    }
}

/// `tier`, or the nearest one the message did not rule out (the stronger of two equally
/// near). The top model is never a stand-in: it costs credits. A message that rules out
/// every model leaves `tier`, since something has to answer.
pub fn allowed_tier(asked: &RouteIntent, tier: usize) -> usize {
    let ruled_out = |t: usize| asked.rules_out(ProviderId::Claude, TIERS[t]);
    if !ruled_out(tier) {
        return tier;
    }
    (0..TIERS.len() - 1).filter(|t| !ruled_out(*t)).min_by_key(|t| (t.abs_diff(tier), *t < tier)).unwrap_or(tier)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kael_routing::domain::prompt_route::PromptRoute;

    #[test]
    fn the_model_answers_to_its_name_and_its_older_one() {
        assert!(is_alias("kael") && is_alias("jev-code"));
        assert!(!is_alias("kael[1m]") && !is_alias("claude-sonnet-4-5") && !is_alias(""));
    }

    #[test]
    fn a_message_picks_or_rules_out_a_claude_tier() {
        let read = |message: &str| RouteIntent::of_message(PromptRoute::read(message));
        assert_eq!(asked_tier(&read("use opus")), Some(2));
        assert_eq!(asked_tier(&read("use fable for this")), Some(3));
        assert_eq!(asked_tier(&read("use codex")), None);
        assert_eq!(allowed_tier(&read("don't use opus"), 2), 1);
        assert_eq!(allowed_tier(&read("don't use sonnet"), 1), 2);
        assert_eq!(allowed_tier(&read("don't use opus"), 1), 1);
        assert_eq!(allowed_tier(&read("don't use claude"), 2), 2);
        assert_eq!(asked_tier(&read("pakai opus")), Some(2));
        assert_eq!(allowed_tier(&read("from now on never use opus"), 2), 1);
    }
}
