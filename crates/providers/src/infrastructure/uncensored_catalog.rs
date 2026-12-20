//! The anti-corruption layer for an uncensored host's model list ([`Host::catalog`]): fetched
//! from the host without its key, read in OpenAI's `/models` shape, and kept in the state
//! folder so the next session lists the same models before it fetches again.

use super::atomic_file::write_atomic;
use kael_catalog::domain::uncensored::listed::{list, Listed};
use kael_catalog::domain::uncensored::{Host, HOSTS};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Deserialize)]
struct Wire {
    data: Vec<WireModel>,
}

#[derive(Deserialize)]
struct WireModel {
    id: String,
    #[serde(default)]
    context_length: Option<u64>,
    #[serde(default)]
    capabilities: Option<WireCapabilities>,
    #[serde(default)]
    pricing: Option<WirePricing>,
    #[serde(default)]
    available: Option<bool>,
}

#[derive(Deserialize)]
struct WireCapabilities {
    #[serde(default)]
    vision: bool,
}

#[derive(Deserialize)]
struct WirePricing {
    #[serde(default)]
    prompt: Option<f64>,
}

/// How a catalog is kept on disk: only what Kael uses.
#[derive(Serialize, Deserialize)]
struct Kept {
    id: String,
    context_tokens: u64,
    reads_images: bool,
    input_price: Option<f64>,
}

/// The models of a host's `/models` answer; a model it says is unavailable is left out.
pub fn parse_catalog(body: &str) -> Option<Vec<Listed>> {
    let wire: Wire = serde_json::from_str(body).ok()?;
    Some(
        wire.data
            .into_iter()
            .filter(|m| m.available != Some(false))
            .map(|m| Listed {
                id: m.id,
                context_tokens: m.context_length.unwrap_or(0),
                reads_images: m.capabilities.is_some_and(|c| c.vision),
                input_price: m.pricing.and_then(|p| p.prompt).filter(|p| p.is_finite() && *p >= 0.0),
            })
            .collect(),
    )
}

/// Whether catalogs may be fetched: `KAEL_UNCENSORED_CATALOG=off` keeps the uncensored model
/// pick offline (in the environment or `~/.kael.env`), with the models typed into Kael and any
/// catalog kept from before.
pub fn fetching_allowed() -> bool {
    kael_shared::infrastructure::env_file::lookup("KAEL_UNCENSORED_CATALOG").is_none_or(|v| v.trim() != "off")
}

/// Fetch `host`'s catalog, with no key, giving up after a few seconds. `None` when the host
/// has no catalog or did not answer with one.
pub async fn fetch_catalog(host: Host) -> Option<Vec<Listed>> {
    fetch_catalog_from(host.catalog?).await
}

/// [`fetch_catalog`] against any address, so a test can serve the answer.
pub async fn fetch_catalog_from(url: &str) -> Option<Vec<Listed>> {
    let client = reqwest::Client::builder().timeout(Duration::from_secs(8)).build().ok()?;
    let response = client.get(url).header(reqwest::header::ACCEPT, "application/json").send().await.ok()?.error_for_status().ok()?;
    parse_catalog(&response.text().await.ok()?).filter(|models| !models.is_empty())
}

fn kept_path(state_dir: &Path, host: Host) -> PathBuf {
    state_dir.join(format!("uncensored-models-{}.json", host.name))
}

/// Keep `models` as `host`'s catalog for the next session.
pub fn keep_catalog(state_dir: &Path, host: Host, models: &[Listed]) -> std::io::Result<()> {
    let kept: Vec<Kept> = models.iter().map(|m| Kept { id: m.id.clone(), context_tokens: m.context_tokens, reads_images: m.reads_images, input_price: m.input_price }).collect();
    std::fs::create_dir_all(state_dir)?;
    write_atomic(&kept_path(state_dir, host), &serde_json::to_string(&kept).map_err(std::io::Error::other)?)
}

/// The catalog kept for `host`, when one was.
pub fn kept_catalog(state_dir: &Path, host: Host) -> Option<Vec<Listed>> {
    let kept: Vec<Kept> = serde_json::from_str(&std::fs::read_to_string(kept_path(state_dir, host)).ok()?).ok()?;
    Some(kept.into_iter().map(|k| Listed { id: k.id, context_tokens: k.context_tokens, reads_images: k.reads_images, input_price: k.input_price }).collect())
}

/// List every catalog kept from before, so a model picked from one is found at startup.
pub fn list_kept_catalogs(state_dir: &Path) {
    for host in HOSTS.iter().filter(|h| h.catalog.is_some()) {
        if let Some(models) = kept_catalog(state_dir, *host) {
            list(*host, models);
        }
    }
}

/// Fetch every host's catalog, list it for this session and keep it for the next. Returns the
/// hosts whose catalog could not be fetched, which keep what they listed before.
pub async fn refresh_catalogs(state_dir: Option<&Path>) -> Vec<Host> {
    let mut missed = Vec::new();
    for host in HOSTS.iter().copied().filter(|h| h.catalog.is_some()) {
        match fetch_catalog(host).await {
            Some(models) => {
                if let Some(dir) = state_dir {
                    let _ = keep_catalog(dir, host, &models);
                }
                list(host, models);
            }
            None => missed.push(host),
        }
    }
    missed
}

#[cfg(test)]
mod tests {
    use super::*;

    const ANSWER: &str = r#"{"object":"list","data":[
        {"id":"openai/gpt-6.1-sol","object":"model","context_length":1050000,"capabilities":{"vision":true,"reasoning":true},"pricing":{"prompt":2,"completion":10,"currency":"USD","unit":"per_million_tokens"}},
        {"id":"tee/paused","context_length":32000,"available":false},
        {"id":"plain/basic","object":"model","created":1,"owned_by":"plain"}
    ]}"#;

    #[test]
    fn the_answer_becomes_models_with_their_window_images_and_price() {
        let models = parse_catalog(ANSWER).unwrap();
        assert_eq!(
            models,
            vec![
                Listed { id: "openai/gpt-6.1-sol".into(), context_tokens: 1_050_000, reads_images: true, input_price: Some(2.0) },
                Listed { id: "plain/basic".into(), context_tokens: 0, reads_images: false, input_price: None },
            ],
            "an unavailable model is left out, and a bare one has no window, images or price"
        );
        assert_eq!(parse_catalog("not json"), None);
    }

    #[test]
    fn a_kept_catalog_reads_back_the_same() {
        let dir = std::env::temp_dir().join(format!("kael-uncensored-catalog-{}", std::process::id()));
        let host = *HOSTS.iter().find(|h| h.catalog.is_some()).unwrap();
        let models = parse_catalog(ANSWER).unwrap();
        keep_catalog(&dir, host, &models).unwrap();
        assert_eq!(kept_catalog(&dir, host), Some(models));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn a_host_that_does_not_answer_gives_no_catalog() {
        assert_eq!(fetch_catalog_from("http://127.0.0.1:9/v1/models").await, None);
    }
}
