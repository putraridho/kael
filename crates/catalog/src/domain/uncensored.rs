//! The built-in hosts of uncensored turns and the models each serves: third-party services that serve
//! uncensored models over Anthropic's Messages API, which Kael reaches with the `claude` CLI the
//! way it reaches DeepSeek without `dsh` (an address plus a key). Each host is one file in
//! `uncensored/` and one entry in [`HOSTS`] with its `mod` line: removing a host is deleting
//! those, and nothing else names it.
//!
//! An uncensored model is named `<host>/<host's model id>`, so the name alone says where
//! it runs. These models are kept apart from [`crate::domain::model_table::models`]: the usual
//! chains, orchestration and workers never pick them. A turn reaches one when it is judged one
//! ordinary models would refuse ([`pick_by_tier`] then picks), or when its message or the
//! `/model uncensored` pin asks for uncensored. A host with a [`Host::catalog`] can also hand
//! over its whole catalog ([`listed::list`]), whose models are picked the same way. This module
//! performs no IO.

pub mod listed;
mod nanogpt;
mod oathbreaker;

use crate::domain::model_table::{Billing, ModelSpec, Tier};
use kael_shared::ProviderId;

/// One built-in host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Host {
    /// The provider this host is: its models belong to it, and it is listed, pinned and switched
    /// on and off by its own name.
    pub provider: ProviderId,
    /// The name in a model's id (`nanogpt/...`) and in messages.
    pub name: &'static str,
    /// How people write it.
    pub label: &'static str,
    /// The Anthropic Messages API root the `claude` CLI is pointed at (it adds `/v1/messages`).
    pub base_url: &'static str,
    /// The setting that holds the key, in the environment or `~/.kael.env`. Its value is only
    /// ever sent to [`Host::base_url`].
    pub key_setting: &'static str,
    /// What it serves, strongest first. Each id is `<name>/<the host's own id>`.
    pub models: &'static [ModelSpec],
    /// The ids of [`Host::models`] that read attached images; every other one reads text only.
    pub reads_images: &'static [&'static str],
    /// The address that lists every model it serves (OpenAI's `/models` shape), when it has
    /// one: Kael reads it without the key, so only the host's address and the request go out.
    pub catalog: Option<&'static str>,
}

/// Every built-in host, in the order the picker lists them. One line per host.
pub const HOSTS: &[Host] = &[oathbreaker::HOST, nanogpt::HOST];

/// One model of a host: billed per token, never routed to.
pub(crate) const fn model(provider: ProviderId, id: &'static str, tier: Tier, context_tokens: u64) -> ModelSpec {
    ModelSpec { provider, id, tier, billing: Billing::PerToken, context_tokens, very_hard_only: false, routed: false, only_when_listed: false }
}

/// The host an uncensored model runs on and the id that host knows it by:
/// `nanogpt/z-ai/glm-5.3-uncensored` is NanoGPT's `z-ai/glm-5.3-uncensored`. `None` for a
/// name with no built-in host or no model.
pub fn split(model: &str) -> Option<(Host, &str)> {
    let (name, id) = model.trim().split_once('/')?;
    let host = HOSTS.iter().copied().find(|h| h.name == name)?;
    (!id.trim().is_empty()).then_some((host, id))
}

/// The key of `host`, when it is set to something other than blanks; `lookup` reads the
/// environment or `~/.kael.env`.
pub fn key_of(host: Host, lookup: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    lookup(host.key_setting).map(|k| k.trim().to_string()).filter(|k| !k.is_empty())
}

/// The uncensored models typed into the hosts' files, as the usual chains route them (never the
/// rest of a catalog, whose models may refuse and whose facts are guessed).
pub fn routed_models() -> impl Iterator<Item = ModelSpec> {
    HOSTS.iter().flat_map(|h| h.models.iter()).map(|m| ModelSpec { routed: true, ..m.clone() })
}

/// Every model `host` serves: the ones typed into its file, then the rest of its catalog when
/// one was listed.
pub fn models_of(host: Host) -> Vec<&'static ModelSpec> {
    host.models.iter().chain(listed::listed(host)).collect()
}

/// Every uncensored model that can be picked, host by host.
pub fn models() -> impl Iterator<Item = &'static ModelSpec> {
    HOSTS.iter().flat_map(|h| models_of(*h))
}

/// The uncensored model named `id` (`nanogpt/z-ai/glm-5.3-uncensored`).
pub fn find(id: &str) -> Option<&'static ModelSpec> {
    models().find(|m| m.id == id.trim())
}

/// Whether the uncensored model `id` reads attached images, as its host says.
pub fn reads_images(id: &str) -> bool {
    let id = id.trim();
    split(id).is_some_and(|(host, _)| host.reads_images.contains(&id)) || listed::listed_reads_images(id).unwrap_or(false)
}

/// What an automatic pick must respect besides the tier: which hosts have their key, which
/// models already failed this turn, whether images are attached and how large the session is.
pub struct Fit<'a> {
    pub has_key: &'a dyn Fn(Host) -> bool,
    pub failed: &'a dyn Fn(&ModelSpec) -> bool,
    pub images: bool,
    pub context_tokens: u64,
}

/// The uncensored model the router picks for work of `tier`, the way it picks any model by
/// tier: among the uncensored models typed into the hosts' files (never the rest of a catalog,
/// whose models may refuse) on hosts with a key, that read images when some are attached, fit
/// the session and have not failed this turn: the tier's own first, then stronger ones, then
/// weaker ones, each host in [`HOSTS`] order. `None` when no model fits.
pub fn pick_by_tier(tier: Tier, fit: &Fit) -> Option<&'static ModelSpec> {
    let fits = |m: &&'static ModelSpec| {
        !(fit.failed)(m) && (!fit.images || reads_images(m.id)) && m.context_tokens >= fit.context_tokens
    };
    let candidates: Vec<&'static ModelSpec> =
        HOSTS.iter().filter(|h| (fit.has_key)(**h)).flat_map(|h| h.models.iter()).filter(fits).collect();
    let rank = |m: &ModelSpec| match m.tier.cmp(&tier) {
        std::cmp::Ordering::Equal => 0,
        std::cmp::Ordering::Greater => 1,
        std::cmp::Ordering::Less => 2,
    };
    candidates.into_iter().enumerate().min_by_key(|(i, m)| (rank(m), *i)).map(|(_, m)| m)
}

/// The keys the hosts take, as a message names them: `OATHBREAKER_API_KEY or NANOGPT_API_KEY`.
pub fn key_settings() -> String {
    HOSTS.iter().map(|h| h.key_setting).collect::<Vec<_>>().join(" or ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_model_names_its_host_and_the_rest_is_the_hosts_id() {
        assert_eq!(split("nanogpt/z-ai/glm-5.3-uncensored"), Some((nanogpt::HOST, "z-ai/glm-5.3-uncensored")));
        assert_eq!(split("oathbreaker/oathbreaker-glm-5.3"), Some((oathbreaker::HOST, "oathbreaker-glm-5.3")));
        assert_eq!(split("venice/venice-uncensored"), None, "not a built-in host");
        assert_eq!(split("nanogpt/"), None);
        assert_eq!(split("nanogpt"), None);
    }

    #[test]
    fn a_blank_key_is_no_key() {
        let lookup = |v: &str| match v {
            "NANOGPT_API_KEY" => Some("  ".to_string()),
            "OATHBREAKER_API_KEY" => Some(" sk-o ".to_string()),
            _ => None,
        };
        assert_eq!(key_of(nanogpt::HOST, &lookup), None);
        assert_eq!(key_of(oathbreaker::HOST, &lookup).as_deref(), Some("sk-o"));
    }

    #[test]
    fn every_host_is_https_has_its_own_key_and_names_its_models() {
        let mut keys: Vec<&str> = HOSTS.iter().map(|h| h.key_setting).collect();
        keys.dedup();
        assert_eq!(keys.len(), HOSTS.len());
        for h in HOSTS {
            assert!(h.base_url.starts_with("https://"), "{}", h.name);
            assert!(h.key_setting.ends_with("_API_KEY"), "{}", h.name);
            assert!(!h.models.is_empty(), "{} serves nothing", h.name);
            for id in h.reads_images {
                assert!(h.models.iter().any(|m| m.id == *id), "{id} reads images but is not served by {}", h.name);
            }
            for m in h.models {
                assert_eq!(split(m.id).map(|(host, _)| host), Some(*h), "{}", m.id);
                assert_eq!(m.provider, h.provider, "{}", m.id);
                assert!(!m.routed, "{}", m.id);
            }
        }
    }

    #[test]
    fn only_the_models_a_host_says_take_images_read_them() {
        assert!(reads_images("nanogpt/deepseek/deepseek-v4.1-flash-uncensored"));
        assert!(!reads_images("nanogpt/z-ai/glm-5.3-uncensored"));
        assert!(!reads_images("oathbreaker/oathbreaker-kimi-k3.1-pro"), "Oathbreaker's models read text only");
    }

    #[test]
    fn routing_sees_the_typed_uncensored_models_and_no_catalog_one() {
        let routed: Vec<&str> = crate::domain::model_table::models().iter().filter(|m| m.provider.is_uncensored_host()).map(|m| m.id).collect();
        let typed: Vec<&str> = HOSTS.iter().flat_map(|h| h.models.iter()).map(|m| m.id).collect();
        assert_eq!(routed, typed);
        let spec = crate::domain::model_table::find(ProviderId::NanoGpt, "nanogpt/z-ai/glm-5.3-uncensored").unwrap();
        assert!(spec.routed && !find("nanogpt/z-ai/glm-5.3-uncensored").unwrap().routed, "the routed copy, while the pick's own stays apart");
        listed::list(nanogpt::HOST, vec![listed::Listed { id: "test-r/catalog-only".into(), context_tokens: 0, reads_images: false, input_price: None }]);
        assert!(crate::domain::model_table::models().iter().all(|m| m.id != "nanogpt/test-r/catalog-only"));
    }

    #[test]
    fn ids_are_unique_and_found_by_name() {
        let mut ids: Vec<&str> = models().map(|m| m.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), models().count());
        assert_eq!(find(" nanogpt/z-ai/glm-5.3-uncensored ").map(|m| m.id), Some("nanogpt/z-ai/glm-5.3-uncensored"));
        assert!(find("nanogpt/unknown").is_none());
    }

    #[test]
    fn the_keys_are_named_host_by_host() {
        assert_eq!(key_settings(), "OATHBREAKER_API_KEY or NANOGPT_API_KEY");
    }

    fn fit<'a>(has_key: &'a dyn Fn(Host) -> bool, failed: &'a dyn Fn(&ModelSpec) -> bool, images: bool) -> Fit<'a> {
        Fit { has_key, failed, images, context_tokens: 0 }
    }

    #[test]
    fn the_router_picks_an_uncensored_model_by_tier_on_a_host_with_its_key() {
        let none_failed = |_: &ModelSpec| false;
        let only_nano = |h: Host| h.name == "nanogpt";
        let top = pick_by_tier(Tier::Top, &fit(&only_nano, &none_failed, false)).unwrap();
        assert_eq!((top.id.starts_with("nanogpt/"), top.tier), (true, Tier::Top));
        let light = pick_by_tier(Tier::Light, &fit(&only_nano, &none_failed, false)).unwrap();
        assert_eq!(light.tier, Tier::Light);
        let everyone = |_: Host| true;
        assert!(pick_by_tier(Tier::Top, &fit(&everyone, &none_failed, false)).unwrap().id.starts_with("oathbreaker/"), "hosts in order");
        let failed = |m: &ModelSpec| m.id == top.id;
        assert_ne!(pick_by_tier(Tier::Top, &fit(&only_nano, &failed, false)).unwrap().id, top.id, "a failed model is skipped");
        let seen = pick_by_tier(Tier::Light, &fit(&everyone, &none_failed, true)).unwrap();
        assert!(reads_images(seen.id), "attached images need a model that reads them: {}", seen.id);
        assert_eq!(pick_by_tier(Tier::Top, &fit(&|_| false, &none_failed, false)), None, "no host has its key");
        let huge = Fit { has_key: &everyone, failed: &none_failed, images: false, context_tokens: 100_000_000 };
        assert_eq!(pick_by_tier(Tier::Top, &huge), None);
    }
}
