//! The machine half of the provider probes: gathers the facts (PATH, status CLIs, home files,
//! settings) and hands them to the pure `decide_*` rules in `providers/domain/availability`.
//! Also [`SystemProbes`], the adapter of the registry's [`ProviderHost`] port.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use kael_backend::infrastructure::gemini::gemini_cli::auth as gemini;
use kael_backend::infrastructure::grok::grok_cli as grok;
use kael_backend::{PlanUsage, ProviderId};
use crate::application::ports::{BoxFuture, ProviderHost};
use crate::domain::availability::claude::decide_claude;
use crate::domain::availability::codex::{decide_codex, parse_codex_login};
use super::probe_host::{home, home_path_exists, installed_for_real, probe_command, read_home_file, run_capture};
use super::probe_wire::{codex_plan_from_auth, grok_plan_from_auth, parse_agy_acp_models, parse_claude_login, parse_grok_models};
use crate::domain::availability::deepseek::decide_deepseek;
use crate::domain::availability::gemini::{decide_gemini, GeminiFacts};
use crate::domain::availability::grok::{decide_grok, with_listing, GrokFacts, GrokListing};
use crate::domain::availability::{Availability, State};
use kael_shared::application::host::Host;
use kael_shared::infrastructure::env_file as envfile;
use kael_shared::infrastructure::system_host::SystemHost;

/// One provider's probe, with no time cap of its own: the caller says how long it may take.
pub async fn probe_provider(provider: ProviderId) -> Availability {
    match provider {
        ProviderId::Claude => probe_claude().await,
        ProviderId::DeepSeek => probe_deepseek().await,
        ProviderId::Codex => probe_codex().await,
        ProviderId::Gemini => probe_gemini().await,
        ProviderId::Grok => probe_grok().await,
        ProviderId::OpenCodeGo => probe_opencode_go().await,
        ProviderId::Oathbreaker | ProviderId::NanoGpt => probe_uncensored_host(provider),
        ProviderId::Uncensored => probe_uncensored_host(ProviderId::Uncensored),
    }
}

async fn probe_claude() -> Availability {
    let installed = installed_for_real("claude");
    let login = match installed {
        true => run_capture("claude", &["auth", "status"]).await.and_then(|c| parse_claude_login(&c.text)),
        false => None,
    };
    decide_claude(installed, login)
}

async fn probe_codex() -> Availability {
    let installed = installed_for_real("codex");
    if !installed {
        return decide_codex(false, None, None, None);
    }
    let login_ok = run_capture("codex", &["login", "status"]).await.and_then(|c| parse_codex_login(c.ok, &c.text));
    let plan = read_home_file(".codex/auth.json").and_then(|t| codex_plan_from_auth(&t));
    let models = read_home_file(".codex/models_cache.json").map(|t| kael_backend::infrastructure::codex::codex_cli::models::allowed_models_from_cache(&t));
    decide_codex(installed, login_ok, plan.as_deref(), models)
}

/// Whether turns can run on an uncensored host, from the facts on this machine alone, with no
/// call to any host: the `claude` CLI and the host's key. `provider` is a host, or the word
/// `uncensored` for whichever host has its key.
fn probe_uncensored_host(provider: ProviderId) -> Availability {
    use kael_catalog::domain::uncensored::{key_of, HOSTS};
    let hosts = HOSTS.iter().copied().filter(|h| h.provider.is_or_hosts(provider));
    let keyed = hosts.filter(|h| key_of(*h, &envfile::lookup).is_some()).collect();
    crate::domain::availability::uncensored::decide_uncensored(provider, installed_for_real("claude"), keyed)
}


/// The `claude` CLI and the plan's key, from this machine alone; with a key, also the CLI's version
/// and which of Kael's models Go still lists (asked without the key). Without one nothing is asked of anyone.
async fn probe_opencode_go() -> Availability {
    use crate::domain::availability::opencode_go::{decide_opencode_go, new_enough};
    let key_set = kael_catalog::domain::opencode_go::key(&envfile::lookup).is_some();
    let bin = super::readiness_facts::cli_bin(ProviderId::OpenCodeGo);
    let installed = installed_for_real(&bin);
    if !installed || !key_set || cfg!(test) {
        return decide_opencode_go(installed.then_some(true), key_set);
    }
    let (version, models) = tokio::join!(run_capture(&bin, &["--version"]), super::opencode_go::models::still_offered());
    let found = decide_opencode_go(Some(version.is_some_and(|v| new_enough(&v.text))), key_set);
    Availability { models: models.filter(|_| found.state == State::Ready), ..found }
}

async fn probe_deepseek() -> Availability {
    decide_deepseek(
        installed_for_real("dsh"),
        installed_for_real("claude"),
        envfile::lookup("DEEPSEEK_API_KEY").is_some(),
    )
}

/// The two Gemini facts that come from the settings file and the environment,
/// both decided by [`gemini::is_configured`], the rule the provider factory uses
/// too. Returns `(api_key_env, settings_auth)`.
fn gemini_login_facts(settings: Option<&str>, env_set: impl Fn(&str) -> bool) -> (bool, bool) {
    (gemini::is_configured(None, env_set), gemini::is_configured(settings, |_| false))
}

fn has_agy_creds(home: &Path) -> bool {
    std::fs::metadata(home.join(".gemini/antigravity-cli/antigravity-oauth-token"))
        .is_ok_and(|m| m.is_file() && m.len() > 0)
}

async fn probe_gemini() -> Availability {
    let settings = read_home_file(".gemini/settings.json");
    let (api_key_env, settings_auth) = gemini_login_facts(settings.as_deref(), |n| envfile::lookup(n).is_some());
    let agy_bin = kael_backend::infrastructure::gemini::gemini_cli::GeminiBackend::antigravity().bin;
    let facts = GeminiFacts {
        gemini_installed: installed_for_real("gemini"),
        agy_installed: installed_for_real(&agy_bin),
        api_key_env,
        settings_auth,
        oauth_creds: home_path_exists(".gemini/oauth_creds.json"),
        agy_creds: home().as_deref().is_some_and(has_agy_creds),
    };
    let mut avail = decide_gemini(facts);
    if avail.state == State::Ready && facts.agy_installed && facts.agy_creds && !cfg!(test) {
        let env = kael_backend::infrastructure::select::gemini_env(&envfile::lookup);
        avail.models = probe_agy_models(&agy_bin, &env).await;
    }
    avail
}

async fn probe_grok() -> Availability {
    let api_key = !grok::auth_env(&envfile::lookup).is_empty();
    let auth_file = grok::key_home::real_home(&envfile::lookup, home().as_deref()).map(|p| p.join("auth.json")).filter(|p| p.is_file());
    let found = decide_grok(GrokFacts { real_binary: installed_for_real("grok"), home_dir: auth_file.is_some(), api_key });
    if found.state != State::Ready || cfg!(test) {
        return found;
    }
    let env = grok::key_home::with_key_home(grok::auth_env(&envfile::lookup), &envfile::lookup);
    let listed = with_listing(found, api_key, probe_grok_models(&env).await);
    let plan = if api_key { None } else { auth_file.and_then(|p| std::fs::read_to_string(p).ok()).and_then(|t| grok_plan_from_auth(&t)) };
    Availability { plan: plan.or(listed.plan.clone()), ..listed }
}

async fn probe_grok_models(env: &[(String, String)]) -> GrokListing {
    let mut cmd = probe_command("grok", &["models"]);
    cmd.envs(env.iter().map(|(k, v)| (k.as_str(), v.as_str())));
    let Ok(Ok(out)) = tokio::time::timeout(std::time::Duration::from_secs(3), cmd.output()).await else { return GrokListing::NoAnswer };
    let text = format!("{}\n{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    parse_grok_models(&text).map_or(GrokListing::Unlisted, GrokListing::Listed)
}

async fn probe_agy_models(bin: &str, env: &[(String, String)]) -> Option<Vec<String>> {
    use std::process::Stdio;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

    let mut cmd = probe_command(bin, &["acp"]);
    cmd.envs(env.iter().map(|(k, v)| (k.as_str(), v.as_str())))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut child = cmd.spawn().ok()?;
    let mut stdin = child.stdin.take()?;
    let stdout = child.stdout.take()?;
    let mut lines = BufReader::new(stdout).lines();
    let cwd = std::env::temp_dir().to_string_lossy().into_owned();
    let new_session = format!(
        "{}\n",
        serde_json::json!({"jsonrpc":"2.0","id":2,"method":"session/new","params":{"cwd":cwd,"mcpServers":[]}})
    );

    let fetch = async {
        stdin.write_all(kael_backend::infrastructure::protocol::acp::initialize_request().as_bytes()).await.ok()?;
        stdin.flush().await.ok()?;
        while let Ok(Some(line)) = lines.next_line().await {
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&line) {
                if v["id"].as_u64() == Some(1) {
                    break;
                }
            }
        }
        stdin.write_all(new_session.as_bytes()).await.ok()?;
        stdin.flush().await.ok()?;
        while let Ok(Some(line)) = lines.next_line().await {
            if let Some(models) = parse_agy_acp_models(&line) {
                return Some(models);
            }
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&line) {
                if v["id"].as_u64() == Some(2) {
                    return None;
                }
            }
        }
        None
    };

    let models = tokio::time::timeout(std::time::Duration::from_secs(4), fetch).await.ok().flatten();
    drop(stdin);
    drop(lines);
    let _ = child.kill().await;
    let _ = child.wait().await;
    models
}

/// The real machine: the probes above, the probe cache and plan files, Codex's session files
/// and prepaid account balance endpoints (DeepSeek, Oathbreaker, NanoGPT).
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemProbes;

impl ProviderHost for SystemProbes {
    fn load_cooldowns(&self, path: &Path) -> crate::domain::reset_time::cooldowns::Cooldowns {
        super::cooldown_file::load(path)
    }

    fn save_cooldowns(&self, path: &Path, cooldowns: &crate::domain::reset_time::cooldowns::Cooldowns, now_ms: u64) -> std::io::Result<crate::domain::reset_time::cooldowns::Cooldowns> {
        super::cooldown_file::save(path, cooldowns, now_ms)
    }

    fn clear_cooldown(&self, path: &Path, provider: ProviderId, now_ms: u64) -> std::io::Result<crate::domain::reset_time::cooldowns::Cooldowns> {
        super::cooldown_file::clear_provider(path, provider, now_ms)
    }

    fn reported_windows(&self) -> crate::domain::window_book::WindowBook {
        let backend = self.fundings().identity(ProviderId::Codex);
        let windows =
        kael_backend::infrastructure::codex::codex_plan::codex_home().map(|home| super::codex_models::windows_in(&home.join("models_cache.json"))).unwrap_or_default();
        let mut book = crate::domain::window_book::WindowBook::default();
        for ((provider, model), tokens) in windows {
            book.record(provider, &model, &backend, tokens);
        }
        book
    }

    fn load_switches(&self, path: &Path) -> crate::domain::switches::Switches {
        super::switches_file::load(path)
    }

    fn save_switches(&self, path: &Path, switches: &crate::domain::switches::Switches) -> std::io::Result<()> {
        super::switches_file::save(path, switches)
    }

    fn load_breakers(&self, path: &Path) -> crate::domain::breaker::Breakers {
        super::health_file::load(path)
    }

    fn save_breakers(&self, path: &Path, breakers: &crate::domain::breaker::Breakers) -> std::io::Result<crate::domain::breaker::Breakers> {
        super::health_file::save(path, breakers)
    }

    fn file_stamp(&self, path: &Path) -> Option<(std::time::SystemTime, u64)> {
        super::cooldown_file::stamp(path)
    }

    fn resolve_reset_time(&self, text: &str, zone: Option<&str>) -> Option<u64> {
        super::clock_facts::system_date(text, zone)
    }

    fn reset_zone_exists(&self, zone: &str) -> bool {
        super::clock_facts::system_zone_exists(zone)
    }
    fn probe(&self, provider: ProviderId) -> BoxFuture<Availability> {
        Box::pin(probe_provider(provider))
    }

    fn load_probe_cache(&self, path: &Path, now_ms: u64, fingerprint: u64) -> Option<Vec<Availability>> {
        super::probe_cache::load(path, now_ms, fingerprint)
    }

    fn save_probe_cache(&self, path: &Path, now_ms: u64, fingerprint: u64, avail: &[Availability]) {
        super::probe_cache::save(path, now_ms, fingerprint, avail);
    }

    fn plan_path(&self) -> Option<PathBuf> {
        super::plan_store::default_path()
    }

    fn load_plans(&self, path: &Path) -> HashMap<ProviderId, PlanUsage> {
        super::plan_store::load(path)
    }

    fn save_plans(&self, path: &Path, plans: &HashMap<ProviderId, PlanUsage>) {
        super::plan_store::save(path, plans);
    }

    fn plan_is_current(&self, plan: &PlanUsage, now_s: u64) -> bool {
        super::plan_store::is_current(plan, now_s)
    }

    fn latest_codex_plan(&self) -> Option<(PlanUsage, u64)> {
        let (plan, written) = kael_backend::infrastructure::codex::codex_plan::latest_plan()?;
        let ms = written.duration_since(std::time::UNIX_EPOCH).ok()?.as_millis();
        Some((plan, u64::try_from(ms).unwrap_or(u64::MAX)))
    }

    fn fetch_codex_plan(&self) -> BoxFuture<Option<PlanUsage>> {
        Box::pin(async {
            if cfg!(test) {
                return None;
            }
            kael_backend::infrastructure::codex::codex_plan::fetch("codex").await
        })
    }

    fn fetch_gemini_plan(&self) -> BoxFuture<Option<PlanUsage>> {
        Box::pin(async {
            if cfg!(test) || !home().as_deref().is_some_and(has_agy_creds) {
                return None;
            }
            let bin = super::backend_factory::agy_bin_in_use()?;
            kael_backend::infrastructure::gemini::agy_plan::fetch(&bin).await
        })
    }

    fn fetch_gemini_usage(&self) -> BoxFuture<Option<(PlanUsage, bool)>> {
        Box::pin(async {
            if cfg!(test) || !home().as_deref().is_some_and(has_agy_creds) {
                return None;
            }
            let bin = super::backend_factory::agy_bin_in_use()?;
            kael_backend::infrastructure::gemini::agy_plan::fetch_usage(&bin).await
        })
    }

    fn fetch_credit(&self, provider: ProviderId, key: String) -> BoxFuture<Option<crate::domain::credit::Credit>> {
        Box::pin(async move {
            match provider {
                ProviderId::DeepSeek => super::deepseek_balance::fetch_deepseek_balance(&key).await.as_ref().map(super::deepseek_balance::credit_of),
                ProviderId::Oathbreaker => super::oathbreaker_balance::fetch_oathbreaker_balance(&key).await.as_ref().map(super::oathbreaker_balance::credit_of),
                ProviderId::NanoGpt => super::nanogpt_balance::fetch_nanogpt_balance(&key).await.as_ref().map(super::nanogpt_balance::credit_of),
                _ => None,
            }
        })
    }

    fn plan_label(&self, provider: ProviderId) -> Option<String> {
        if cfg!(test) {
            return None;
        }
        let jitera = match provider {
            ProviderId::Claude => {
                let base_url = std::env::var("ANTHROPIC_BASE_URL").ok();
                let model = std::env::var("ANTHROPIC_MODEL").ok();
                let settings = read_home_file(".claude/settings.json");
                is_jitera_claude(base_url.as_deref(), model.as_deref(), settings.as_deref())
            }
            ProviderId::Codex => {
                let config = kael_backend::infrastructure::codex::codex_plan::codex_home()
                    .and_then(|h| std::fs::read_to_string(h.join("config.toml")).ok());
                is_jitera_codex(config.as_deref())
            }
            _ => false,
        };
        jitera.then(|| "jitera".to_string())
    }

    fn env(&self, name: &str) -> Option<String> {
        SystemHost.env(name)
    }

    fn now_ms(&self) -> u64 {
        SystemHost.now_ms()
    }

    fn state_dir(&self) -> Option<PathBuf> {
        SystemHost.state_dir()
    }

    fn fundings(&self) -> crate::domain::funding::Fundings {
        super::funding_probe::detect(&super::funding_probe::SystemAccountFacts)
    }
}

impl crate::application::ports::ReadinessHost for SystemProbes {
    fn readiness_key(&self, provider: ProviderId) -> crate::domain::readiness::ReadinessKey {
        super::readiness_facts::key_of(provider)
    }

    fn project_key(&self, provider: ProviderId, dir: &Path) -> String {
        super::readiness_facts::project_key(provider, dir)
    }

    fn handshake(&self, provider: ProviderId, dir: PathBuf) -> BoxFuture<crate::domain::handshake::Handshake> {
        Box::pin(super::readiness_facts::handshake(provider, dir))
    }

    fn load_readiness(&self, path: &Path) -> crate::domain::readiness::Readiness {
        super::readiness_file::load(path)
    }

    fn save_readiness(&self, path: &Path, readiness: &crate::domain::readiness::Readiness) -> std::io::Result<crate::domain::readiness::Readiness> {
        super::readiness_file::save(path, readiness)
    }
}

fn is_jitera_slug(s: &str) -> bool {
    let lower = s.trim().to_ascii_lowercase();
    let lower = lower.split('[').next().unwrap_or(&lower);
    lower == "jitera" || lower.starts_with("jitera-")
}

fn is_jitera_url(url: &str) -> bool {
    url.to_ascii_lowercase().contains("controller.jitera.com")
}

/// Whether Claude Code is pointed at Jitera AI Controller or a `jitera*` model via the process
/// environment or `~/.claude/settings.json`.
fn is_jitera_claude(env_base_url: Option<&str>, env_model: Option<&str>, settings_json: Option<&str>) -> bool {
    if env_base_url.is_some_and(is_jitera_url) || env_model.is_some_and(is_jitera_slug) {
        return true;
    }
    let Some(val) = settings_json.and_then(|t| serde_json::from_str::<serde_json::Value>(t).ok()) else {
        return false;
    };
    val["model"].as_str().is_some_and(is_jitera_slug)
        || val["env"]["ANTHROPIC_BASE_URL"].as_str().is_some_and(is_jitera_url)
        || val["env"]["ANTHROPIC_MODEL"].as_str().is_some_and(is_jitera_slug)
}

/// Whether Codex's `config.toml` points at Jitera AI Controller (`model_provider = "jitera"`,
/// `model = "jitera*"`, or a `controller.jitera.com` base URL under its configured provider).
fn is_jitera_codex(config_toml: Option<&str>) -> bool {
    fn unquote(v: &str) -> &str {
        let v = v.split('#').next().unwrap_or(v).trim();
        v.strip_prefix('"').and_then(|s| s.strip_suffix('"'))
            .or_else(|| v.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')))
            .unwrap_or(v)
    }
    let Some(text) = config_toml else { return false };
    let mut section = String::new();
    let mut provider: Option<String> = None;
    let mut provider_urls: Vec<(String, String)> = Vec::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(hdr) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            section = hdr.trim().to_string();
            continue;
        }
        let Some((k, v)) = line.split_once('=') else { continue };
        let key = k.trim();
        let val = unquote(v);
        if section.is_empty() {
            if key == "model_provider" {
                if is_jitera_slug(val) {
                    return true;
                }
                provider = Some(val.to_string());
            } else if key == "model" && is_jitera_slug(val) {
                return true;
            }
        } else if key == "base_url" {
            if let Some(name) = section.strip_prefix("model_providers.") {
                let name = unquote(name);
                if !name.contains('.') {
                    provider_urls.push((name.to_string(), val.to_string()));
                }
            }
        }
    }
    provider.is_some_and(|p| provider_urls.iter().any(|(name, url)| *name == p && is_jitera_url(url)))
}

#[cfg(test)]
mod tests {
    use super::{gemini_login_facts, has_agy_creds, is_jitera_claude, is_jitera_codex};
    use crate::domain::availability::gemini::{decide_gemini, GeminiFacts};
    use crate::domain::availability::State;

    #[test]
    fn gemini_login_facts_follow_the_factory_rule() {
        let commented = "{\n  // login\n  \"security\": {\"auth\": {\"selectedType\": \"oauth-personal\"}}\n}";
        let no_env = |_: &str| false;
        assert_eq!(gemini_login_facts(Some(commented), no_env), (false, true), "comments in settings.json are fine");
        assert_eq!(gemini_login_facts(None, |n| n == "GOOGLE_GENAI_USE_VERTEXAI"), (true, false), "Vertex env only");
        assert_eq!(gemini_login_facts(None, |n| n == "GOOGLE_GENAI_USE_GCA"), (true, false));
        assert_eq!(gemini_login_facts(Some(r#"{"theme":"dark"}"#), no_env), (false, false));
        assert_eq!(gemini_login_facts(Some("nope"), no_env), (false, false));
        assert_eq!(gemini_login_facts(None, no_env), (false, false));
    }

    #[test]
    fn detects_jitera_for_claude_and_codex() {
        assert!(is_jitera_claude(Some("https://controller.jitera.com/v1"), None, None));
        assert!(is_jitera_claude(None, Some("jitera-small"), None));
        assert!(is_jitera_claude(None, None, Some(r#"{"model":"jitera[1m]"}"#)));
        assert!(is_jitera_claude(None, None, Some(r#"{"env":{"ANTHROPIC_BASE_URL":"https://controller.jitera.com"}}"#)));
        assert!(!is_jitera_claude(None, None, Some(r#"{"model":"kael[1m]"}"#)));
        assert!(!is_jitera_claude(None, None, Some(r#"{"model":"jev-code[1m]"}"#)));

        assert!(is_jitera_codex(Some("model_provider = \"jitera\"\nmodel = \"gpt-6.1-sol\"\n")));
        assert!(is_jitera_codex(Some("model = \"jitera\"\n")));
        assert!(is_jitera_codex(Some("model_provider = \"custom\"\n[model_providers.custom]\nbase_url = \"https://controller.jitera.com/v1\"\n")));
        assert!(!is_jitera_codex(Some("model = \"gpt-6.1-sol\"\n")));
        assert!(!is_jitera_codex(None));
    }

    #[test]
    fn agy_creds_ignores_logs_and_requires_nonempty_oauth_token() {
        let home = kael_testkit::scratch_dir::scratch_dir("probe-facts", "agy-creds");
        let agy_dir = home.join(".gemini/antigravity-cli");
        std::fs::create_dir_all(agy_dir.join("log")).unwrap();
        std::fs::write(agy_dir.join("log/cli.log"), "failed").unwrap();
        std::fs::write(agy_dir.join("settings.json"), "{}").unwrap();
        std::fs::write(agy_dir.join("installation_id"), "abc").unwrap();

        assert!(!has_agy_creds(&home), "log/ and metadata files are not credentials");
        let not_logged_in = decide_gemini(GeminiFacts {
            agy_installed: true,
            agy_creds: has_agy_creds(&home),
            ..Default::default()
        });
        assert_eq!(not_logged_in.state, State::NotLoggedIn);

        let token = agy_dir.join("antigravity-oauth-token");
        std::fs::write(&token, "").unwrap();
        assert!(!has_agy_creds(&home), "empty token file is not valid auth");

        std::fs::write(&token, "token-bytes").unwrap();
        assert!(has_agy_creds(&home));
        let ready = decide_gemini(GeminiFacts {
            agy_installed: true,
            agy_creds: has_agy_creds(&home),
            ..Default::default()
        });
        assert_eq!(ready.state, State::Ready);
    }
}
