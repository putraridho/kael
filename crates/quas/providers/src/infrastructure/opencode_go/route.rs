//! Where a turn on OpenCode's Go plan goes: the `claude` CLI, pointed at the plan's address with
//! the plan's key. The person's own Claude login stays out of it, and so does everything in
//! their shell or Claude Code settings that would add a key or send the turn elsewhere.
//!
//! VERIFIED with claude 2.1.200 to 2.1.358 (2026-12-25, local stand-ins for the API and the proxy,
//! a made-up Claude login): a turn reached only the address given here, with only the key given
//! here, also where the shell, the person's Claude Code settings or those a company manages named
//! another. Older ones hold for the first two only, so Kael does not use them here
//! (`domain/availability/opencode_go`).

use kael_catalog::domain::opencode_go::{key, MESSAGES_ADDRESS, MODELS};
use kael_shared::infrastructure::env_file as envfile;

use super::CLIENT;
use crate::infrastructure::uncensored_route::NOWHERE_URL;

/// What Claude Code would read from the person's shell or settings and either send to the plan (another
/// service's key, extra headers) or go to instead of it (a cloud, a gateway, a socket).
pub const KEPT_OUT: &[&str] = &[
    "ANTHROPIC_API_KEY",
    "ANTHROPIC_CUSTOM_HEADERS",
    "ANTHROPIC_PROFILE",
    "ANTHROPIC_UNIX_SOCKET",
    "CLAUDE_CODE_EXTRA_BODY",
    "CLAUDE_CODE_EXTRA_METADATA",
    "CLAUDE_CODE_OAUTH_TOKEN",
    "CLAUDE_CODE_USE_ANTHROPIC_AWS",
    "CLAUDE_CODE_USE_ANTHROPIC_GOOGLE_CLOUD",
    "CLAUDE_CODE_USE_BEDROCK",
    "CLAUDE_CODE_USE_FOUNDRY",
    "CLAUDE_CODE_USE_GATEWAY",
    "CLAUDE_CODE_USE_GATEWAY_AUTH",
    "CLAUDE_CODE_USE_MANTLE",
    "CLAUDE_CODE_USE_VERTEX",
];

/// Every model Claude Code picks by itself (for its small background calls, its subagents): all
/// are the turn's own, so the plan is never asked for a Claude model.
const MODEL_SLOTS: [&str; 7] = [
    "ANTHROPIC_MODEL",
    "ANTHROPIC_DEFAULT_FABLE_MODEL",
    "ANTHROPIC_DEFAULT_OPUS_MODEL",
    "ANTHROPIC_DEFAULT_SONNET_MODEL",
    "ANTHROPIC_DEFAULT_HAIKU_MODEL",
    "ANTHROPIC_SMALL_FAST_MODEL",
    "CLAUDE_CODE_SUBAGENT_MODEL",
];

/// How often Claude Code tries again by itself. At its own 10, a limit without a time to wait
/// holds a turn for minutes before Kael can go on with another model.
const RETRIES: &str = "CLAUDE_CODE_MAX_RETRIES";

/// The `env` of the person's Claude Code settings may name another address or key, and wins over
/// the environment unless this is set.
const OVER_SETTINGS: &str = "CLAUDE_CODE_PROVIDER_MANAGED_BY_HOST";

/// By default a session's MCP tools are only names that Anthropic's own service can turn into
/// tools. Other models need them listed like any tool, so this is off.
const TOOL_SEARCH: &str = "ENABLE_TOOL_SEARCH";

/// [`route_with`] reading settings from the environment or `~/.kael.env`; the
/// [`kael_backend::infrastructure::claude::claude_cli::Route`] of Go turns.
pub fn route(model: &str) -> (String, Vec<(String, String)>) {
    route_with(model, &envfile::lookup)
}

/// The plan's model id and the environment that sends the turn to the plan. Without the key, or
/// for a model that is not the plan's, the turn goes nowhere.
pub fn route_with(model: &str, lookup: &dyn Fn(&str) -> Option<String>) -> (String, Vec<(String, String)>) {
    let known = MODELS.iter().any(|m| m.id == model);
    let (address, key) = match key(lookup).filter(|_| known) {
        Some(key) => (MESSAGES_ADDRESS, key),
        None => (NOWHERE_URL, "no-key".to_string()),
    };
    let mut env = vec![
        ("ANTHROPIC_BASE_URL".to_string(), address.to_string()),
        ("ANTHROPIC_AUTH_TOKEN".to_string(), key),
        (OVER_SETTINGS.to_string(), "1".to_string()),
        ("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC".to_string(), "1".to_string()),
        (TOOL_SEARCH.to_string(), "false".to_string()),
        ("CLAUDE_AGENT_SDK_CLIENT_APP".to_string(), CLIENT.to_string()),
    ];
    if lookup(RETRIES).is_none() {
        env.push((RETRIES.to_string(), "3".to_string()));
    }
    env.extend(MODEL_SLOTS.iter().map(|slot| (slot.to_string(), model.to_string())));
    (model.to_string(), env)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn get<'a>(env: &'a [(String, String)], name: &str) -> Option<&'a str> {
        env.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }

    #[test]
    fn a_turn_goes_to_the_plans_address_with_the_plans_key_only() {
        let (id, env) = route_with("glm-5.4", &|name| Some(format!("value-of-{name}")));
        assert_eq!(id, "glm-5.4");
        assert_eq!(get(&env, "ANTHROPIC_BASE_URL"), Some("https://opencode.ai/inference/go/anthropic"));
        assert_eq!(get(&env, "ANTHROPIC_AUTH_TOKEN"), Some("value-of-OPENCODE_API_KEY"));
        assert_eq!(env.iter().filter(|(_, v)| v.starts_with("value-of-")).count(), 1, "no other setting goes along: {env:?}");
        assert_eq!(get(&env, "ENABLE_TOOL_SEARCH"), Some("false"), "MCP tools reach a model that is not Claude");
        assert!(MODEL_SLOTS.iter().all(|slot| get(&env, slot) == Some("glm-5.4")));
        assert_eq!(get(&env, RETRIES), None, "the person's own number of tries stands");
        assert_eq!(get(&route_with("glm-5.4", &|_| None).1, RETRIES), Some("3"));
    }

    #[test]
    fn without_the_key_or_for_another_model_a_turn_goes_nowhere() {
        for (model, key) in [("glm-5.4", None), ("glm-5.4", Some(" ")), ("claude-opus-5-6", Some("oc_sk_x"))] {
            let (_, env) = route_with(model, &|name| key.filter(|_| name == "OPENCODE_API_KEY").map(String::from));
            assert_eq!(get(&env, "ANTHROPIC_BASE_URL"), Some(NOWHERE_URL), "{model} {key:?}");
            assert_eq!(get(&env, "ANTHROPIC_AUTH_TOKEN"), Some("no-key"), "never empty: Claude Code would send the Claude login");
        }
    }

    #[test]
    fn every_kind_of_run_keeps_the_shells_own_keys_out() {
        use crate::infrastructure::backend_factory::{backend_for, questioning_backend_for, session_backend_for, worker_backend_for};
        let req = kael_backend::TurnRequest { dir: "/tmp".into(), model: "glm-5.4".into(), prompt: "hi".into(), images: vec![], session_id: None, mode: Default::default(), trust_project_settings: false, extra_dirs: vec![] };
        for backend in [backend_for, session_backend_for, questioning_backend_for, worker_backend_for] {
            let mut backend = backend(kael_backend::ProviderId::OpenCodeGo);
            backend.set_effort(kael_backend::Effort::Low);
            let command = backend.command(&req);
            let env: Vec<_> = command.as_std().get_envs().collect();
            for var in KEPT_OUT {
                assert!(env.contains(&((*var).as_ref(), None)), "{var} is inherited");
            }
            assert!(env.iter().any(|(k, v)| *k == "CLAUDE_CODE_PROVIDER_MANAGED_BY_HOST" && v.is_some()));
            let settings = command.as_std().get_args().skip_while(|a| *a != "--settings").nth(1).expect("--settings").to_string_lossy().into_owned();
            let settings: serde_json::Value = serde_json::from_str(&settings).unwrap();
            assert!(KEPT_OUT.iter().all(|var| settings["env"][*var] == "") && settings["apiKeyHelper"] == "" && settings["customHeadersHelper"] == "", "{settings}");
            assert!(env.iter().any(|(k, v)| *k == "MAX_THINKING_TOKENS" && v.is_some()), "/effort reaches the plan");
        }
    }
}
