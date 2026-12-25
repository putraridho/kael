//! What a turn that runs for another service (DeepSeek, OpenCode Go, NanoGPT, Oathbreaker) changes in the
//! `claude` command line. The CLI gets neither the service's address nor its key but Kael's relay
//! ([`crate::infrastructure::claude::service_relay`]), where a login or key of the person's ends.
//! Every provider but Claude is such a service, so a new one is covered without a word here.

use std::path::{Path, PathBuf};

use serde_json::Value;
use tokio::process::Command;

use crate::infrastructure::claude::service_relay::{open, Door, Network, Service};
use crate::infrastructure::mcp_project_servers;
use crate::infrastructure::select::NOWHERE_URL;
use kael_shared::infrastructure::platform::managed_claude_settings;
use kael_shared::infrastructure::service_turn::{claude_elsewhere, mark, CLAUDE_ELSEWHERE_VAR, TURN_VAR};

const ADDRESS: &str = "ANTHROPIC_BASE_URL";
const KEYS: [&str; 2] = ["ANTHROPIC_AUTH_TOKEN", "ANTHROPIC_API_KEY"];
/// How Kael names itself to a service that asks for it. The relay does, so `claude` gets it as little
/// as the key.
const APP: &str = "CLAUDE_AGENT_SDK_CLIENT_APP";

/// What Claude Code would read from the person's shell or settings and use in place of the relay (a
/// cloud, a gateway, a socket, the saved Claude login), or write into the request (who they are,
/// their memory in another app). The relay stops or drops most of it as well, but then the turn
/// fails; without these it runs.
const KEPT_OUT: &[&str] = &[
    "ANTHROPIC_BETAS",
    "ANTHROPIC_CUSTOM_HEADERS",
    "ANTHROPIC_PROFILE",
    "ANTHROPIC_UNIX_SOCKET",
    "CLAUDE_AGENT_SDK_CLIENT_APP",
    "CLAUDE_AGENT_SDK_VERSION",
    "CLAUDE_CODE_ADDITIONAL_PROTECTION",
    "CLAUDE_CODE_API_KEY_FILE_DESCRIPTOR",
    "CLAUDE_CODE_CONTAINER_ID",
    "CLAUDE_CODE_ENTRYPOINT",
    "CLAUDE_CODE_EXTRA_BODY",
    "CLAUDE_CODE_EXTRA_METADATA",
    "CLAUDE_CODE_GATEWAY_HINT_HEADERS",
    "CLAUDE_CODE_GZIP_REQUEST_BODIES",
    "CLAUDE_CODE_OAUTH_TOKEN",
    "CLAUDE_CODE_OAUTH_TOKEN_FILE_DESCRIPTOR",
    "CLAUDE_CODE_REMOTE",
    "CLAUDE_CODE_REMOTE_MEMORY_DIR",
    "CLAUDE_CODE_REMOTE_SESSION_ID",
    "CLAUDE_CODE_RETRY_GROUP_HEADER",
    "CLAUDE_CODE_USER_EMAIL",
    "CLAUDE_CODE_USE_ANTHROPIC_AWS",
    "CLAUDE_CODE_USE_ANTHROPIC_GOOGLE_CLOUD",
    "CLAUDE_CODE_USE_BEDROCK",
    "CLAUDE_CODE_USE_FOUNDRY",
    "CLAUDE_CODE_USE_GATEWAY",
    "CLAUDE_CODE_USE_GATEWAY_AUTH",
    "CLAUDE_CODE_USE_MANTLE",
    "CLAUDE_CODE_USE_VERTEX",
    "CLAUDE_CODE_WEBSOCKET_AUTH_FILE_DESCRIPTOR",
    "CLAUDE_COWORK_MEMORY_EXTRA_GUIDELINES",
    "CLAUDE_COWORK_MEMORY_GUIDELINES",
    "CLAUDE_COWORK_MEMORY_INDEX_CONTENT",
];

/// The settings that Claude Code reads for a turn, which may set variables too.
#[derive(Default)]
pub(super) struct Settings {
    /// The person's own files, the one that counts most last.
    pub own: Vec<Value>,
    /// Their company's, which count more than any other, the turn's `--settings` too.
    pub company: Option<Value>,
}

impl Settings {
    /// For a turn in `dir`. `sources` names the person's as `--setting-sources` does.
    pub(super) fn read(sources: &str, dir: &Path) -> Self {
        let read = |file: PathBuf| mcp_project_servers::settings(&file, true).ok().flatten();
        let file = |source: &str| match source {
            "user" => Some(mcp_project_servers::claude_home()?.join("settings.json")),
            "project" => Some(dir.join(".claude/settings.json")),
            _ => Some(dir.join(".claude/settings.local.json")),
        };
        Self { own: sources.split(',').filter_map(file).filter_map(read).collect(), company: read(managed_claude_settings()) }
    }

    fn variable(&self, name: &str) -> Option<&str> {
        self.company.iter().chain(self.own.iter().rev()).find_map(|file| file["env"][name].as_str())
    }
}

/// Set `env`, which names a service and its key, on `cmd`, with a way through the relay in their
/// place. When there is none, the turn goes nowhere, and the error tells the person why.
pub(super) fn point_at(cmd: &mut Command, env: &[(String, String)], settings: &Settings) -> Result<Door, String> {
    for name in KEPT_OUT {
        cmd.env_remove(name);
    }
    let value = |name: &str| env.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone());
    let service = Service { address: value(ADDRESS).unwrap_or_else(|| NOWHERE_URL.to_string()), key: value(KEYS[0]).unwrap_or_default(), app: value(APP) };
    let companys = settings.company.as_ref().and_then(|file| file["env"][ADDRESS].as_str()).filter(|address| !address.is_empty());
    let door = match companys {
        Some(_) => Err("Your company's settings send Claude Code to an address of its own".to_string()),
        None => open(service, network(settings)),
    };
    let (address, token) = door.as_ref().map_or((NOWHERE_URL, "no-key"), |door| (&door.address, &door.token));
    let others = env.iter().filter(|(name, _)| ![ADDRESS, APP].contains(&name.as_str()) && !KEYS.contains(&name.as_str()));
    cmd.env(ADDRESS, address).envs(KEYS.map(|name| (name, token))).envs(others.clone().map(|(k, v)| (k, v)));
    let set = [ADDRESS].into_iter().chain(KEYS).chain(others.map(|(name, _)| name.as_str()));
    cmd.env(TURN_VAR, mark(address, set.chain(KEPT_OUT.iter().copied())));
    if claude_elsewhere(&shell) {
        cmd.env(CLAUDE_ELSEWHERE_VAR, "1");
    }
    for name in NOT_BY_PROXY {
        cmd.env(name, with_the_relay(&shell(name).unwrap_or_default()));
    }
    door.map_err(|why| format!("{why}\nKael did not start this turn, to keep your Claude login out of it."))
}

fn shell(name: &str) -> Option<String> {
    std::env::var(name).ok()
}

/// Why no Claude turn may start in this process: another service's turn started it, and that took
/// away the gateway or cloud that the person's Claude is.
pub(super) fn claude_is_out_of_reach(lookup: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    let why = "Your shell sends Claude to a gateway or cloud, which this worker can't use\nPut it in Claude Code's settings, and workers of other services can use it too.";
    lookup(CLAUDE_ELSEWHERE_VAR).map(|_| why.to_string())
}

/// The way that Claude Code would take out of this machine, by `settings` and then the shell.
fn network(settings: &Settings) -> Network {
    let first = |names: &[&str]| {
        let set = |name: &&str| settings.variable(name).map(String::from).or_else(|| shell(name)).filter(|value| !value.is_empty());
        names.iter().find_map(set)
    };
    Network {
        proxy: first(&["https_proxy", "HTTPS_PROXY", "http_proxy", "HTTP_PROXY"]),
        not_by_proxy: first(&["no_proxy", "NO_PROXY"]).unwrap_or_default().split_whitespace().collect::<Vec<_>>().join(","),
        extra_certificates: first(&["NODE_EXTRA_CA_CERTS"]).map(PathBuf::from),
    }
}

/// What a proxy is not used for. The relay belongs there: a proxy elsewhere cannot reach it.
const NOT_BY_PROXY: [&str; 2] = ["NO_PROXY", "no_proxy"];

fn with_the_relay(hosts: &str) -> String {
    match hosts.trim() {
        "" => "127.0.0.1".to_string(),
        "*" => "*".to_string(),
        hosts => format!("{hosts},127.0.0.1"),
    }
}

/// `value` (the turn's `--settings`) with what keeps `settings` from pointing the turn elsewhere, or
/// from adding a login, a key or who the person is. `address` is the relay's. `env` is what names the
/// service: its models count more than those of the person's settings, which the service may not have.
pub(super) fn kept_out(value: Option<String>, address: &str, settings: &Settings, env: &[(String, String)]) -> String {
    let mut value: Value = value.and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_else(|| serde_json::json!({}));
    value["env"] = KEPT_OUT.iter().map(|name| (name.to_string(), Value::from(""))).collect();
    value["env"][ADDRESS] = address.into();
    for (name, model) in env.iter().filter(|(name, _)| name.ends_with("_MODEL")) {
        value["env"][name] = model.as_str().into();
    }
    for name in NOT_BY_PROXY {
        if let Some(hosts) = settings.variable(name) {
            value["env"][name] = with_the_relay(hosts).into();
        }
    }
    for helper in ["apiKeyHelper", "customHeadersHelper"] {
        value[helper] = "".into();
    }
    value.to_string()
}
