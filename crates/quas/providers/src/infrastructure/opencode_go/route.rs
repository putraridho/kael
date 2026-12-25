//! Where a turn on OpenCode's Go plan goes: the `claude` CLI, with the plan's address, its key and
//! its model. The CLI itself gets Kael's relay in place of the first two
//! ([`kael_backend::infrastructure::claude`]), which keeps the person's logins out of it.

use kael_catalog::domain::opencode_go::{key, MESSAGES_ADDRESS, MODELS};
use kael_shared::infrastructure::env_file as envfile;

use super::CLIENT;
use crate::infrastructure::uncensored_route::NOWHERE_URL;

/// Every model Claude Code picks by itself (for its small background calls, its subagents): all
/// are the turn's own, so the plan is not asked for a Claude model. The slot for Fable is left out:
/// with it, Claude Code tells the model that it is that one.
const MODEL_SLOTS: [&str; 6] = [
    "ANTHROPIC_MODEL",
    "ANTHROPIC_DEFAULT_OPUS_MODEL",
    "ANTHROPIC_DEFAULT_SONNET_MODEL",
    "ANTHROPIC_DEFAULT_HAIKU_MODEL",
    "ANTHROPIC_SMALL_FAST_MODEL",
    "CLAUDE_CODE_SUBAGENT_MODEL",
];

/// How often Claude Code tries again by itself. At its own 10, a limit without a time to wait
/// holds a turn for minutes before Kael can go on with another model.
const RETRIES: &str = "CLAUDE_CODE_MAX_RETRIES";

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
        let mut env: Vec<String> = env.iter().map(|(k, v)| format!("{k}={v}")).collect();
        env.sort();
        let client = concat!("CLAUDE_AGENT_SDK_CLIENT_APP=kael/", env!("CARGO_PKG_VERSION"));
        assert_eq!(
            env,
            [
                "ANTHROPIC_AUTH_TOKEN=value-of-OPENCODE_API_KEY",
                "ANTHROPIC_BASE_URL=https://opencode.ai/inference/go/anthropic",
                "ANTHROPIC_DEFAULT_HAIKU_MODEL=glm-5.4",
                "ANTHROPIC_DEFAULT_OPUS_MODEL=glm-5.4",
                "ANTHROPIC_DEFAULT_SONNET_MODEL=glm-5.4",
                "ANTHROPIC_MODEL=glm-5.4",
                "ANTHROPIC_SMALL_FAST_MODEL=glm-5.4",
                client,
                "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC=1",
                "CLAUDE_CODE_SUBAGENT_MODEL=glm-5.4",
                "ENABLE_TOOL_SEARCH=false",
            ],
            "no other setting goes along, and the person's own number of tries stands"
        );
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

    /// What the relay keeps out is tested where it is.
    #[test]
    fn every_kind_of_run_goes_through_the_relay_on_the_turns_model() {
        use crate::infrastructure::backend_factory::{backend_for, questioning_backend_for, session_backend_for, worker_backend_for};
        let req = kael_backend::TurnRequest { dir: "/tmp".into(), model: "glm-5.4".into(), prompt: "hi".into(), images: vec![], session_id: None, mode: Default::default(), trust_project_settings: false, extra_dirs: vec![] };
        for backend in [backend_for, session_backend_for, questioning_backend_for, worker_backend_for] {
            let mut backend = backend(kael_backend::ProviderId::OpenCodeGo);
            backend.set_effort(kael_backend::Effort::Low);
            let command = backend.command(&req);
            let env = |name: &str| command.as_std().get_envs().find(|(k, _)| *k == name).and_then(|(_, v)| Some(v?.to_string_lossy().into_owned()));
            assert!(env("ANTHROPIC_BASE_URL").is_some_and(|address| address.starts_with("http://127.0.0.1:")));
            assert_eq!(env("CLAUDE_AGENT_SDK_CLIENT_APP"), None, "the relay says it");
            assert!(command.as_std().get_args().any(|a| a == "low"), "/effort reaches the plan");
            let settings = command.as_std().get_args().skip_while(|a| *a != "--settings").nth(1).expect("--settings").to_string_lossy().into_owned();
            let settings: serde_json::Value = serde_json::from_str(&settings).unwrap();
            for slot in MODEL_SLOTS {
                assert_eq!((env(slot).as_deref(), &settings["env"][slot]), (Some("glm-5.4"), &"glm-5.4".into()), "{slot}, also over the person's settings");
            }
        }
    }
}
