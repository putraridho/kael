//! The models a host lists in its own catalog (NanoGPT's whole catalog), on top of the ones
//! typed into its file. A catalog is fetched or read back from disk by an adapter
//! (`kael_providers::infrastructure::uncensored_catalog`) and handed over with [`list`]; this
//! module only keeps it in memory for the rest of the session.

use super::{model, Host};
use crate::domain::model_table::{ModelSpec, Tier};
use kael_shared::ProviderId;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock, RwLock};

/// One model of a host's catalog, as the host describes it.
#[derive(Debug, Clone, PartialEq)]
pub struct Listed {
    /// The host's own id (`openai/gpt-6.1-sol`), without the host's name.
    pub id: String,
    /// The window it says the model has; `0` when it gives none.
    pub context_tokens: u64,
    /// Whether it says the model reads attached images.
    pub reads_images: bool,
    /// Its price for a million input tokens in US dollars, when it gives one.
    pub input_price: Option<f64>,
}

/// The window assumed for a listed model whose host gives none, so a long session is refused
/// rather than cut by a smaller window.
pub const ASSUMED_WINDOW: u64 = 128_000;

struct Entry {
    spec: &'static ModelSpec,
    reads_images: bool,
}

fn catalogs() -> &'static RwLock<HashMap<&'static str, Vec<Entry>>> {
    static CATALOGS: OnceLock<RwLock<HashMap<&'static str, Vec<Entry>>>> = OnceLock::new();
    CATALOGS.get_or_init(Default::default)
}

/// One spec per id, window and tier for the whole session, so listing the same catalog again
/// reuses what the last listing made.
fn intern(provider: ProviderId, id: String, tier: Tier, context_tokens: u64) -> &'static ModelSpec {
    static SPECS: OnceLock<Mutex<Vec<&'static ModelSpec>>> = OnceLock::new();
    let mut specs = SPECS.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner());
    if let Some(found) = specs.iter().find(|s| s.provider == provider && s.id == id && s.tier == tier && s.context_tokens == context_tokens) {
        return found;
    }
    let spec: &'static ModelSpec = Box::leak(Box::new(model(provider, Box::leak(id.into_boxed_str()), tier, context_tokens)));
    specs.push(spec);
    spec
}

/// The tier a listed model gets from its input price, since a catalog names none: the costly
/// ones are the strongest.
pub fn tier_of(input_price: Option<f64>) -> Tier {
    match input_price {
        Some(p) if p >= 2.0 => Tier::Top,
        Some(p) if p < 0.3 => Tier::Light,
        _ => Tier::Everyday,
    }
}

/// Keep `models` as `host`'s catalog for this session, in place of any listed before. Models
/// already typed into the host's file keep their own facts, so they are left out here.
pub fn list(host: Host, models: Vec<Listed>) {
    let entries = models
        .into_iter()
        .filter(|m| !m.id.trim().is_empty())
        .map(|m| (format!("{}/{}", host.name, m.id.trim()), m))
        .filter(|(id, _)| !host.models.iter().any(|t| t.id == id))
        .map(|(id, m)| {
            let window = if m.context_tokens == 0 { ASSUMED_WINDOW } else { m.context_tokens };
            Entry { spec: intern(host.provider, id, tier_of(m.input_price), window), reads_images: m.reads_images }
        })
        .collect();
    catalogs().write().unwrap_or_else(|e| e.into_inner()).insert(host.name, entries);
}

/// The models `host`'s catalog adds to its file, in the catalog's order.
pub fn listed(host: Host) -> Vec<&'static ModelSpec> {
    catalogs().read().unwrap_or_else(|e| e.into_inner()).get(host.name).map(|e| e.iter().map(|e| e.spec).collect()).unwrap_or_default()
}

/// Whether a listed model reads images, as its catalog said; `None` when `id` is not listed.
pub(super) fn listed_reads_images(id: &str) -> Option<bool> {
    let catalogs = catalogs().read().unwrap_or_else(|e| e.into_inner());
    catalogs.values().flatten().find(|e| e.spec.id == id).map(|e| e.reads_images)
}

/// The catalogs are one per session, so tests that list one take turns through this.
#[cfg(any(test, feature = "testing"))]
pub fn tests_one_at_a_time() -> std::sync::MutexGuard<'static, ()> {
    static TURN: Mutex<()> = Mutex::new(());
    TURN.lock().unwrap_or_else(|e| e.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::uncensored::{find, reads_images, HOSTS};

    fn nano() -> Host {
        *HOSTS.iter().find(|h| h.name == "nanogpt").unwrap()
    }

    fn listed_model(id: &str, window: u64, images: bool, price: Option<f64>) -> Listed {
        Listed { id: id.into(), context_tokens: window, reads_images: images, input_price: price }
    }

    #[test]
    fn a_listed_model_is_found_with_its_window_images_and_tier() {
        let _turn = tests_one_at_a_time();
        list(nano(), vec![listed_model("test-a/sees", 1_050_000, true, Some(2.5)), listed_model("test-a/blind", 0, false, Some(0.1))]);
        let sees = find("nanogpt/test-a/sees").unwrap();
        assert_eq!((sees.context_tokens, sees.tier, sees.routed), (1_050_000, Tier::Top, false));
        assert!(reads_images("nanogpt/test-a/sees"));
        let blind = find("nanogpt/test-a/blind").unwrap();
        assert_eq!((blind.context_tokens, blind.tier), (ASSUMED_WINDOW, Tier::Light));
        assert!(!reads_images("nanogpt/test-a/blind"));
    }

    #[test]
    fn a_model_typed_into_the_hosts_file_keeps_its_own_facts() {
        let _turn = tests_one_at_a_time();
        list(nano(), vec![listed_model("z-ai/glm-5.3-uncensored", 9, false, None), listed_model("test-b/new", 0, false, None)]);
        let typed = find("nanogpt/z-ai/glm-5.3-uncensored").unwrap();
        assert_ne!(typed.context_tokens, 9);
        assert!(listed(nano()).iter().all(|m| m.id != "nanogpt/z-ai/glm-5.3-uncensored"));
    }

    #[test]
    fn listing_again_reuses_the_same_model() {
        let _turn = tests_one_at_a_time();
        list(nano(), vec![listed_model("test-c/same", 64_000, false, None)]);
        let first = find("nanogpt/test-c/same").unwrap() as *const ModelSpec;
        list(nano(), vec![listed_model("test-c/same", 64_000, false, None)]);
        assert_eq!(find("nanogpt/test-c/same").unwrap() as *const ModelSpec, first);
    }

    #[test]
    fn the_price_decides_the_tier() {
        assert_eq!(tier_of(Some(3.0)), Tier::Top);
        assert_eq!(tier_of(Some(0.5)), Tier::Everyday);
        assert_eq!(tier_of(Some(0.05)), Tier::Light);
        assert_eq!(tier_of(None), Tier::Everyday);
    }
}
