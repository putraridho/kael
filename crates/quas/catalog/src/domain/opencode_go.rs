//! OpenCode's Go plan: a flat-price plan for open coding models, reached with the `claude` CLI
//! pointed at the plan's address with the person's OpenCode key
//! (https://opencode.ai/docs/go/ and its Claude Code page, read 2026-12-25). OpenCode's
//! pay-as-you-go credit is another address, which Kael does not use.
//!
//! The models are the ones that Go's own list (<https://opencode.ai/inference/go/v1/models>, read
//! 2026-12-25) marks as neither training on requests nor keeping them (`training: false`,
//! `zdr: true`), and that the default privacy settings of an OpenCode workspace allow. So these
//! stay out: Beam and Iceman (they train), the ones that keep requests for 30 to 55 days (Grok,
//! GPT, Claude Haiku, Gemini, Muse Ember, SubQ), DeepSeek and LongCat (off until "Global" regions
//! are turned on), and the `-fast` builds, which cost twice as much a token. Step 5 would qualify
//! and is not here yet. The list changes often, so Kael reads it again and drops a model that is
//! gone or no longer qualifies ([`still_offered`]).
//!
//! None is [`Tier::Top`]: Go takes everyday turns and workers, the hardest work only when
//! no top model can, and no planning.
//! This module performs no IO.

use crate::domain::model_table::{Billing, ModelSpec, Tier};
use kael_shared::ProviderId;
use Tier::{Everyday, Light};

/// The root of everything the plan serves.
pub const ADDRESS: &str = "https://opencode.ai/inference/go";
/// What the `claude` CLI is pointed at (it adds `/v1/messages`).
pub const MESSAGES_ADDRESS: &str = "https://opencode.ai/inference/go/anthropic";
/// The setting that holds the key, in the environment or `~/.kael.env`. Its value is only ever
/// sent to [`ADDRESS`].
pub const KEY_SETTING: &str = "OPENCODE_API_KEY";
/// How people write it.
pub const LABEL: &str = "OpenCode Go";

const M: u64 = 1_000_000;
/// The window of the Kimi, MiMo and Hy models: 2^20 tokens.
const MI: u64 = 1_048_576;

const fn model(id: &'static str, tier: Tier, context_tokens: u64) -> ModelSpec {
    ModelSpec { provider: ProviderId::OpenCodeGo, id, tier, billing: Billing::Subscription, context_tokens, very_hard_only: false, routed: true, only_when_listed: false }
}

/// One the router does not pick on its own, because nothing Kael reads measured it or a newer one
/// of its line replaces it. `/model` can.
const fn by_hand(spec: ModelSpec) -> ModelSpec {
    ModelSpec { routed: false, ..spec }
}

/// Each id is the plan's own.
pub const MODELS: &[ModelSpec] = &[
    model("kimi-k3.1-pro", Everyday, MI),
    model("minimax-m4", Everyday, M),
    model("qwen4-max", Everyday, M),
    model("glm-5.4", Everyday, M),
    model("kimi-k3.2-flash", Everyday, MI),
    model("hy4", Everyday, MI),
    model("glm-5.3-flash", Light, M),
    by_hand(model("kimi-k3", Everyday, MI)),
    by_hand(model("qwen3.8-max", Everyday, M)),
    by_hand(model("qwen3.7-plus", Everyday, M)),
    by_hand(model("glm-5.3", Everyday, M)),
    by_hand(model("minimax-m3", Everyday, M)),
    by_hand(model("mimo-v2.6-pro", Everyday, MI)),
    by_hand(model("minimax-m3.1-flash", Light, M)),
    by_hand(model("qwen3.8-flash", Light, M)),
    by_hand(model("mimo-v2.6-flash", Light, MI)),
    by_hand(model("hy4-flash", Light, MI)),
];

/// The key, when it is set to something other than blanks; `lookup` reads the environment or
/// `~/.kael.env`.
pub fn key(lookup: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    lookup(KEY_SETTING).map(|k| k.trim().to_string()).filter(|k| !k.is_empty())
}

/// One model of Go's own list, with what the list says about the requests it gets (`None` when
/// it does not say).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Offered {
    pub id: String,
    pub trains: Option<bool>,
    pub keeps_nothing: Option<bool>,
    /// Some countries are refused it.
    pub limited_regions: Option<bool>,
}

/// The ids of [`MODELS`] that `offered` still has and still says neither train on requests nor
/// keep them, without the ones that some countries are refused, since Kael can't tell whether the
/// person's is one. `None` when the list tells the terms of no model at all.
pub fn still_offered(offered: &[Offered]) -> Option<Vec<String>> {
    if offered.iter().all(|o| o.trains.is_none() && o.keeps_nothing.is_none()) {
        return None;
    }
    let fits = |o: &&Offered| o.trains == Some(false) && o.keeps_nothing == Some(true) && o.limited_regions != Some(true);
    Some(MODELS.iter().filter(|m| offered.iter().filter(fits).any(|o| o.id == m.id)).map(|m| m.id.to_string()).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_model_is_the_plans_and_none_is_a_top_model() {
        assert!(MODELS.iter().all(|m| m.provider == ProviderId::OpenCodeGo && m.billing == Billing::Subscription));
        assert!(MODELS.iter().all(|m| m.tier < Tier::Top));
        assert!(MESSAGES_ADDRESS.starts_with(ADDRESS) && ADDRESS.starts_with("https://"));
    }

    #[test]
    fn models_that_train_keep_requests_or_need_another_region_are_not_here() {
        for word in ["beam", "iceman", "grok", "gpt", "claude", "gemini", "muse", "subq", "deepseek", "longcat"] {
            assert!(MODELS.iter().all(|m| !m.id.contains(word)), "{word}");
        }
        assert!(MODELS.iter().all(|m| !m.id.ends_with("-fast") && !m.id.ends_with("-free")));
    }

    #[test]
    fn a_model_that_left_the_list_or_changed_its_terms_is_dropped() {
        let one = |id: &str, trains, keeps_nothing| Offered { id: id.into(), trains, keeps_nothing, limited_regions: Some(false) };
        let offered = [
            one("glm-5.4", Some(false), Some(true)),
            one("minimax-m4", Some(true), Some(true)),
            one("qwen4-max", Some(false), Some(false)),
            one("hy4", None, None),
            Offered { limited_regions: Some(true), ..one("kimi-k3.1-pro", Some(false), Some(true)) },
            Offered { limited_regions: None, ..one("glm-5.3-flash", Some(false), Some(true)) },
            one("brand-new", Some(false), Some(true)),
        ];
        assert_eq!(still_offered(&offered).unwrap(), ["glm-5.4", "glm-5.3-flash"], "gone, training, kept, limited and unstated ones go; one nobody checked is not added");
        assert_eq!(still_offered(&[one("glm-5.4", None, None), one("hy4", None, None)]), None, "a list without terms tells nothing");
    }

    #[test]
    fn a_blank_key_is_no_key() {
        assert_eq!(key(&|_| Some("  ".into())), None);
        assert_eq!(key(&|name| (name == KEY_SETTING).then(|| " oc_sk_x\n".into())).as_deref(), Some("oc_sk_x"));
    }
}
