//! What a turn that runs for another service (DeepSeek, NanoGPT, Oathbreaker) changes in the
//! `claude` command line. The CLI gets neither the service's address nor its key but Kael's relay
//! ([`crate::infrastructure::claude::service_relay`]), where a login or key of the person's ends.
//! Every provider but Claude is such a service, so a new one is covered without a word here.

use std::path::{Path, PathBuf};

use serde_json::Value;
use tokio::process::Command;

use crate::infrastructure::claude::service_relay::{open, Door, Network, Service};
use crate::infrastructure::mcp_project_servers;
use crate::infrastructure::select::NOWHERE_URL;
use kael_shared::infrastructure::project_folders::{known_main_repository, up_to};
use kael_shared::infrastructure::service_turn::{claude_elsewhere, mark, CLAUDE_ELSEWHERE_VAR, TURN_VAR};

const ADDRESS: &str = "ANTHROPIC_BASE_URL";
const KEYS: [&str; 2] = ["ANTHROPIC_AUTH_TOKEN", "ANTHROPIC_API_KEY"];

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
    /// Their company's, in the same order. They count more than any other, the turn's `--settings`
    /// too.
    pub company: Vec<Value>,
}

fn variable_in<'a>(files: &'a [Value], name: &str) -> Option<&'a str> {
    files.iter().rev().find_map(|file| file["env"][name].as_str())
}

impl Settings {
    /// For a turn in `dir`. `sources` names the person's as `--setting-sources` does, `company` is
    /// their company's file ([`kael_shared::infrastructure::platform::managed_claude_settings`]).
    pub(super) fn read(sources: &str, dir: &Path, company: &Path) -> Self {
        let read = |file: PathBuf| mcp_project_servers::settings(&file, true).ok().flatten();
        let above = up_to(dir, &[".git"]);
        let main = above.last().and_then(|root| known_main_repository(root));
        let folders: Vec<&Path> = main.as_deref().into_iter().chain(above.into_iter().rev()).collect();
        let files = |source: &str| -> Vec<PathBuf> {
            match source {
                "user" => mcp_project_servers::claude_config_file().into_iter().chain(mcp_project_servers::claude_home().map(|home| home.join("settings.json"))).collect(),
                "project" => vec![dir.join(".claude/settings.json")],
                _ => folders.iter().map(|folder| folder.join(".claude/settings.local.json")).collect(),
            }
        };
        let mut more: Vec<PathBuf> = std::fs::read_dir(company.with_extension("d")).into_iter().flatten().flatten().map(|entry| entry.path()).collect();
        more.retain(|file| file.extension().is_some_and(|ending| ending == "json"));
        more.sort();
        Self {
            own: sources.split(',').flat_map(files).filter_map(read).collect(),
            company: std::iter::once(company.to_path_buf()).chain(more).filter_map(read).collect(),
        }
    }

    fn variable(&self, name: &str) -> Option<&str> {
        variable_in(&self.company, name).or_else(|| variable_in(&self.own, name))
    }

    /// Why the turn cannot go through the relay with these, if it cannot.
    fn against_the_relay(&self, network: &Network) -> Option<&'static str> {
        let companys = |name: &str| variable_in(&self.company, name).map(String::from);
        if claude_elsewhere(&companys) {
            return Some("Your company's settings send Claude Code to a gateway or cloud of its own");
        }
        let straight = NOT_BY_PROXY.iter().any(|name| companys(name).is_some()) && !leaves_out_the_relay(&network.not_by_proxy);
        if network.proxy.is_some() && straight {
            return Some("Your company's proxy settings for Claude Code need 127.0.0.1 in NO_PROXY");
        }
        KEYS.iter().all(|name| self.variable(name).is_some()).then_some("Your Claude settings hold ANTHROPIC_API_KEY and ANTHROPIC_AUTH_TOKEN both")
    }
}

/// Set `env`, which names a service and its key, on `cmd`, with a way through the relay in their
/// place. `shell` reads this process's environment. When there is no way, the turn goes nowhere, and
/// the error tells the person why.
pub(super) fn point_at(cmd: &mut Command, env: &[(String, String)], settings: &Settings, shell: &dyn Fn(&str) -> Option<String>) -> Result<Door, String> {
    for name in KEPT_OUT {
        cmd.env_remove(name);
    }
    let value = |name: &str| env.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone());
    let service = Service { address: value(ADDRESS).unwrap_or_else(|| NOWHERE_URL.to_string()), key: value(KEYS[0]).unwrap_or_default() };
    let network = network(settings, shell);
    let hosts = with_the_relay(&network.not_by_proxy);
    let door = match settings.against_the_relay(&network) {
        Some(why) => Err(why.to_string()),
        None => open(service, network),
    };
    let (address, token) = door.as_ref().map_or((NOWHERE_URL, "no-key"), |door| (&door.address, &door.token));
    let others = env.iter().filter(|(name, _)| name != ADDRESS && !KEYS.contains(&name.as_str()));
    cmd.env(ADDRESS, address).envs(KEYS.map(|name| (name, token))).envs(others.clone().map(|(k, v)| (k, v)));
    let set = [ADDRESS].into_iter().chain(KEYS).chain(others.map(|(name, _)| name.as_str()));
    cmd.env(TURN_VAR, mark(address, set.chain(KEPT_OUT.iter().copied())));
    if claude_elsewhere(shell) && !claude_elsewhere(&|name| settings.variable(name).map(String::from)) {
        cmd.env(CLAUDE_ELSEWHERE_VAR, "1");
    } else {
        cmd.env_remove(CLAUDE_ELSEWHERE_VAR);
    }
    cmd.envs(NOT_BY_PROXY.map(|name| (name, &hosts)));
    door.map_err(|why| format!("{why}\nKael did not start this turn, to keep your Claude login out of it."))
}

/// Why no Claude turn may start in this process: another service's turn started it, and that took
/// away the gateway or cloud that the person's Claude is.
pub(super) fn claude_is_out_of_reach(lookup: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    let why = "Your shell sends Claude to a gateway or cloud, which this worker can't use\nName it in Claude Code's settings, and workers of other services can use it too.";
    lookup(CLAUDE_ELSEWHERE_VAR).map(|_| why.to_string())
}

/// The way that Claude Code would take out of this machine, by `settings` and then the shell.
pub(super) fn network(settings: &Settings, shell: &dyn Fn(&str) -> Option<String>) -> Network {
    let set = |name: &str| settings.variable(name).map(String::from).or_else(|| shell(name)).filter(|value| !value.trim().is_empty());
    let first = |names: &[&str]| names.iter().find_map(|name| set(name));
    let any = || first(&["all_proxy", "ALL_PROXY"]).filter(|proxy| !proxy.starts_with("socks"));
    Network {
        proxy: first(&["https_proxy", "HTTPS_PROXY", "http_proxy", "HTTP_PROXY"]).or_else(any),
        not_by_proxy: first(&NOT_BY_PROXY).unwrap_or_default(),
        extra_certificates: set("NODE_EXTRA_CA_CERTS").map(PathBuf::from),
    }
}

/// What names the hosts that a proxy is not used for, the one that counts first. Both get the same
/// value: programs differ in which one they read.
const NOT_BY_PROXY: [&str; 2] = ["no_proxy", "NO_PROXY"];

fn leaves_out_the_relay(hosts: &str) -> bool {
    hosts.split([',', ' ', '\t']).any(|host| ["*", "127.0.0.1"].contains(&host))
}

/// `hosts` and the relay: a proxy elsewhere cannot reach it, and could read what goes there.
fn with_the_relay(hosts: &str) -> String {
    match hosts.trim() {
        "" => "127.0.0.1".to_string(),
        hosts if leaves_out_the_relay(hosts) => hosts.to_string(),
        hosts => format!("{hosts},127.0.0.1"),
    }
}

/// `value` (the turn's `--settings`) with what keeps the person's settings from pointing the turn
/// elsewhere, or from adding a login, a key or who they are. `address` is the relay's.
pub(super) fn kept_out(value: Option<String>, address: &str, settings: &Settings, shell: &dyn Fn(&str) -> Option<String>) -> String {
    let mut value: Value = value.and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_else(|| serde_json::json!({}));
    value["env"] = KEPT_OUT.iter().map(|name| (name.to_string(), Value::from(""))).collect();
    value["env"][ADDRESS] = address.into();
    for name in NOT_BY_PROXY {
        value["env"][name] = with_the_relay(&network(settings, shell).not_by_proxy).into();
    }
    for helper in ["apiKeyHelper", "customHeadersHelper"] {
        value[helper] = "".into();
    }
    value.to_string()
}
