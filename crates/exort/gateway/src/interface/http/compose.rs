//! Wires the gateway: reads the environment, builds the shared state and serves the routes.

use std::path::Path;
use std::sync::Arc;

use anyhow::{Context, Result};
use axum::middleware;
use axum::routing::{any, get, post};
use axum::{Json, Router as Http};
use serde_json::{json, Value};
use tokio::sync::{Mutex, Semaphore};

use kael_catalog::domain::model_table::MODEL_STRONG;
use crate::application::app_state::{App, KeptHere, Orch};
use crate::application::session_state::Sessions;
use crate::domain::model_choice::ALIAS;
use kael_judgment::application::judge::Router;
use kael_judgment::domain::thresholds::{CODE_STRONG_THRESHOLD, ORCH_TRIGGER_P, TOP_THRESHOLD};
use kael_judgment::infrastructure::typesafe_http::TypeSafe;
use kael_shared::infrastructure::jsonl_log as log;
use kael_shared::infrastructure::private_file;

use super::check_handlers::{orchestrate_check, stop_notice, worker_check};
use super::guard::{guard_request, validate_bind_addresses, GatewayGuard};
use super::proxy_handler::proxy;

fn env_f64(key: &str, default: f64) -> f64 {
    std::env::var(key).ok().and_then(|s| s.parse().ok()).unwrap_or(default)
}

fn read_timeout_from_env() -> std::time::Duration {
    let secs = ["KAEL_GATEWAY_READ_TIMEOUT_SECS", "JEV_GATEWAY_READ_TIMEOUT_SECS"]
        .iter()
        .find_map(|key| std::env::var(key).ok())
        .and_then(|value| value.trim().parse::<u64>().ok())
        .filter(|&secs| secs > 0)
        .unwrap_or(300);
    std::time::Duration::from_secs(secs)
}

fn env_gateway_token() -> Option<String> {
    ["KAEL_GATEWAY_TOKEN", "JEV_GATEWAY_TOKEN"]
        .iter()
        .find_map(|key| std::env::var(key).ok())
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
}

fn generate_gateway_token() -> String {
    #[cfg(unix)]
    if let Ok(mut file) = std::fs::File::open("/dev/urandom") {
        use std::io::Read as _;
        let mut bytes = [0u8; 32];
        if file.read_exact(&mut bytes).is_ok() {
            return bytes.iter().map(|b| format!("{b:02x}")).collect();
        }
    }
    use std::hash::{BuildHasher as _, Hasher as _};
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |duration| duration.as_nanos());
    (0..4)
        .map(|i: u64| {
            let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
            hasher.write_u128(nanos);
            hasher.write_u32(std::process::id());
            hasher.write_u64(i);
            format!("{:016x}", hasher.finish())
        })
        .collect()
}

fn resolve_gateway_token(configured: Option<String>, loopback: bool, allow_remote: bool, state_dir: Option<&Path>) -> Result<Option<Arc<String>>> {
    if let Some(token) = configured.map(|s| s.trim().to_string()).filter(|s| !s.is_empty()) {
        return Ok(Some(Arc::new(token)));
    }
    if loopback && !allow_remote {
        return Ok(None);
    }
    let Some(dir) = state_dir else {
        anyhow::bail!("remote bearer auth requires KAEL_GATEWAY_TOKEN or a writable state directory (HOME / XDG_STATE_HOME)");
    };
    let token = generate_gateway_token();
    let path = dir.join("gateway.token");
    private_file::write_atomic(&path, &format!("{token}\n"))
        .with_context(|| format!("persist generated gateway token to {}", path.display()))?;
    eprintln!("kael-gateway: remote bearer auth enabled; token saved to {}", path.display());
    Ok(Some(Arc::new(token)))
}

async fn healthz() -> Json<Value> {
    Json(json!({
        "ok": true,
        "version": env!("CARGO_PKG_VERSION"),
    }))
}

fn build_router(app: Arc<App>, guard: GatewayGuard) -> Http {
    Http::new()
        .route("/healthz", get(healthz))
        .route("/kael/orchestrate", post(orchestrate_check))
        .route("/kael/worker", post(worker_check))
        .route("/kael/stop", post(stop_notice))
        .route("/jev/orchestrate", post(orchestrate_check))
        .route("/jev/worker", post(worker_check))
        .route("/jev/stop", post(stop_notice))
        .fallback(any(proxy))
        .layer(middleware::from_fn_with_state(guard, guard_request))
        .with_state(app)
}

/// What `kael-gateway --may-send` exits with when nothing may leave this computer. `kael-claude` asks
/// before it starts Claude Code; a gateway from before this option exits with 0.
const KEPT_HERE: i32 = 3;

/// `kept_here` is asked for each request, as one gateway serves every terminal for days.
pub async fn run(kept_here: KeptHere) -> Result<()> {
    if let Some(a) = std::env::args().nth(1) {
        match a.as_str() {
            "-V" | "--version" => {
                println!("kael-gateway {}", env!("CARGO_PKG_VERSION"));
                return Ok(());
            }
            "--may-send" => {
                if let Some(why) = kept_here(std::env::current_dir().ok().as_deref()) {
                    eprintln!("{why}");
                    std::process::exit(KEPT_HERE);
                }
                return Ok(());
            }
            _ => {
                println!("kael-gateway: local gateway that adds the \"{ALIAS}\" model to Claude Code. Start it with kael-claude.");
                return Ok(());
            }
        }
    }
    let addr = std::env::var("JEV_GATEWAY_ADDR").unwrap_or_else(|_| "127.0.0.1:18780".into());
    let log_path = log::path_from_env("JEV_GATEWAY_LOG", "gateway.jsonl");
    let usage_path = log::path_from_env("JEV_USAGE_LOG", "usage.jsonl");
    let addresses: Vec<_> = tokio::net::lookup_host(&addr).await.with_context(|| format!("resolve {addr}"))?.collect();
    anyhow::ensure!(!addresses.is_empty(), "no addresses found for {addr}");
    let allow_remote = ["KAEL_GATEWAY_ALLOW_REMOTE", "JEV_GATEWAY_ALLOW_REMOTE"]
        .iter()
        .find_map(|key| std::env::var(key).ok().filter(|v| !v.trim().is_empty()))
        .is_some_and(|value| value.trim() == "1");
    validate_bind_addresses(&addresses, allow_remote)?;
    let listener = tokio::net::TcpListener::bind(addresses.as_slice()).await.with_context(|| format!("bind {addr}"))?;
    let loopback = listener.local_addr()?.ip().is_loopback();
    let token = resolve_gateway_token(env_gateway_token(), loopback, allow_remote, log::state_dir().as_deref())?;
    let max_inflight = match std::env::var("JEV_GATEWAY_MAX_INFLIGHT") {
        Ok(value) => value.parse::<usize>().context("JEV_GATEWAY_MAX_INFLIGHT must be a positive integer")?,
        Err(std::env::VarError::NotPresent) => 32,
        Err(error) => return Err(error.into()),
    };
    anyhow::ensure!(max_inflight > 0 && max_inflight <= Semaphore::MAX_PERMITS, "JEV_GATEWAY_MAX_INFLIGHT is out of range");
    let app = Arc::new(App {
        kept_here,
        router: Router::new(TypeSafe::from_env().unwrap_or_else(|_| TypeSafe::unconfigured()).masking(), 1.0).with_jev_timeout_from(&kael_shared::infrastructure::system_host::SystemHost).with_strong_threshold(env_f64("CODE_STRONG_THRESHOLD", CODE_STRONG_THRESHOLD))
            .with_worker_cheap(std::env::var("WORKER_CHEAP_P").ok().and_then(|v| v.parse().ok()))
            .with_top_threshold(std::env::var("JEV_FABLE").map_or(true, |v| v != "off").then(|| env_f64("FABLE_THRESHOLD", TOP_THRESHOLD))),
        http: reqwest::Client::builder()
            .connect_timeout(std::time::Duration::from_secs(30))
            .read_timeout(read_timeout_from_env())
            .build()?,
        upstream: std::env::var("JEV_GATEWAY_UPSTREAM")
            .unwrap_or_else(|_| "https://api.anthropic.com".into())
            .trim_end_matches('/')
            .to_string(),
        downgrade_after: env_f64("DOWNGRADE_AFTER", 2.0) as u32,
        sessions: Mutex::new(Sessions::new(Arc::new(kael_shared::infrastructure::system_host::SystemHost))),
        auxiliary_cooldown: Mutex::default(),
        log_path,
        usage_path,
        turns_path: log::path_from_env("JEV_TURNS_LOG", "turns.jsonl"),
        orch: Orch {
            cutoff: env_f64("ORCH_TRIGGER_P", ORCH_TRIGGER_P),
            planner: Box::leak(std::env::var("ORCH_PLANNER").unwrap_or_else(|_| MODEL_STRONG.into()).into_boxed_str()),
            planner_pinned: std::env::var("ORCH_PLANNER").is_ok(),
            require_opus: std::env::var("ORCH_REQUIRE_OPUS").map_or(true, |v| v != "0" && v != "off"),
            log_path: log::path_from_env("JEV_ORCH_LOG", "orch.jsonl"),
        },
    });
    let http = build_router(app, GatewayGuard { loopback, token, permits: Arc::new(Semaphore::new(max_inflight)) });
    eprintln!("kael-gateway {} listening on http://{addr}", env!("CARGO_PKG_VERSION"));
    axum::serve(listener, http).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::interface::http::golden_rig::{jev_answers, Rig};

    #[test]
    fn remote_mode_generates_and_persists_owner_only_token() {
        let dir = std::env::temp_dir().join(format!("kael-gw-token-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        assert!(resolve_gateway_token(None, true, false, Some(&dir)).unwrap().is_none());
        assert!(!dir.join("gateway.token").exists());

        let token = resolve_gateway_token(None, false, true, Some(&dir)).unwrap().unwrap();
        assert_eq!(token.len(), 64);
        let saved = std::fs::read_to_string(dir.join("gateway.token")).unwrap();
        assert_eq!(saved.trim(), token.as_str());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(dir.join("gateway.token")).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }

        let explicit = resolve_gateway_token(Some("custom-tok".into()), false, true, Some(&dir)).unwrap().unwrap();
        assert_eq!(explicit.as_str(), "custom-tok");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn healthz_returns_version_and_routes_enforce_bearer_auth() {
        let rig = Rig::new("compose-auth", jev_answers).await;
        let guard = GatewayGuard {
            loopback: true,
            token: Some(Arc::new("top-secret-gw-token".into())),
            permits: Arc::new(Semaphore::new(8)),
        };
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let router = build_router(rig.app.clone(), guard);
        let server = tokio::spawn(async move { axum::serve(listener, router).await });

        let client = reqwest::Client::new();
        let base = format!("http://{addr}");

        let hz = client.get(format!("{base}/healthz")).send().await.unwrap();
        assert_eq!(hz.status(), reqwest::StatusCode::OK);
        let hz_json: Value = hz.json().await.unwrap();
        assert_eq!(hz_json["ok"], true);
        assert_eq!(hz_json["version"], env!("CARGO_PKG_VERSION"));

        for path in ["/kael/orchestrate", "/jev/worker", "/v1/messages"] {
            let unauth = client
                .post(format!("{base}{path}"))
                .header("content-type", "application/json")
                .body("{}")
                .send()
                .await
                .unwrap();
            assert_eq!(unauth.status(), reqwest::StatusCode::UNAUTHORIZED, "{path}");
        }

        let authed = client
            .post(format!("{base}/kael/orchestrate"))
            .header("authorization", "Bearer top-secret-gw-token")
            .json(&json!({ "prompt": "add pagination", "session": "s-auth" }))
            .send()
            .await
            .unwrap();
        assert_eq!(authed.status(), reqwest::StatusCode::OK);

        let header_authed = client
            .post(format!("{base}/kael/orchestrate"))
            .header("X-Kael-Gateway-Token", "top-secret-gw-token")
            .json(&json!({ "prompt": "add pagination", "session": "s-auth-header" }))
            .send()
            .await
            .unwrap();
        assert_eq!(header_authed.status(), reqwest::StatusCode::OK);

        let proxied_oauth = client
            .post(format!("{base}/v1/messages"))
            .header("X-Kael-Gateway-Token", "top-secret-gw-token")
            .header("authorization", "Bearer oauth-access-token")
            .json(&json!({ "model": "jev-code", "messages": [{ "role": "user", "content": "hello" }] }))
            .send()
            .await
            .unwrap();
        assert_eq!(proxied_oauth.status(), reqwest::StatusCode::OK);

        let proxied = client
            .post(format!("{base}/v1/messages"))
            .header("authorization", "Bearer top-secret-gw-token")
            .header("x-api-key", "sk-ant-test")
            .json(&json!({ "model": "jev-code", "messages": [{ "role": "user", "content": "hello" }] }))
            .send()
            .await
            .unwrap();
        assert_eq!(proxied.status(), reqwest::StatusCode::OK);
        let sent_body = rig.bodies();
        assert!(!sent_body.contains("top-secret-gw-token"));

        server.abort();
    }
}
