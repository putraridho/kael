//! Where a turn on OpenCode's Go plan goes: the `claude` CLI, pointed at the plan's address with
//! the plan's key. The person's own Claude login stays out of it, and so does everything in
//! their shell or Claude Code settings that would add a key or send the turn elsewhere.
//!
//! VERIFIED with claude 2.1.260, 2.1.310 and 2.1.358 (2026-12-25, a local stand-in for every host, a
//! made-up Claude login): of all keys and logins, a turn sent only the key given here, and its
//! requests went only to the address given here, whatever the shell, the person's Claude Code
//! settings or those a company manages named. They carry the name that git commits under and Claude
//! Code's id of this machine, as on every provider, and not the login's email or account. WebFetch
//! asks api.anthropic.com about each site, without a key. Company settings can still add to the requests: fields
//! (`CLAUDE_CODE_EXTRA_BODY`, `CLAUDE_CODE_EXTRA_METADATA`), names of betas (`ANTHROPIC_BETAS`) and
//! notes for the model, since `--settings` does not win over them. Older versions send more, so
//! Kael does not use them here (`domain/availability/opencode_go`).

use kael_catalog::domain::opencode_go::{key, MESSAGES_ADDRESS, MODELS};
use kael_shared::infrastructure::env_file as envfile;

use super::CLIENT;
use crate::infrastructure::uncensored_route::NOWHERE_URL;

/// What Claude Code would read from the person's shell or settings and either send to the plan
/// (another service's key, a header, who the person is, their memory in another app) or go to
/// instead of it (a cloud, a gateway, a socket). Inside Claude's desktop app or a remote session
/// (`CLAUDE_CODE_ENTRYPOINT`, `CLAUDE_CODE_REMOTE`), it puts the email and account id of the saved
/// Claude login into each request, whoever answers it. A `CLAUDE_PROJECT_DIR` of a Claude Code
/// that Kael runs under would make [`shell_script`] take the model's commands for hooks.
pub const KEPT_OUT: &[&str] = &[
    "ANTHROPIC_API_KEY",
    "ANTHROPIC_BETAS",
    "ANTHROPIC_CUSTOM_HEADERS",
    "ANTHROPIC_PROFILE",
    "ANTHROPIC_UNIX_SOCKET",
    "CLAUDE_AGENT_SDK_VERSION",
    "CLAUDE_CODE_ADDITIONAL_PROTECTION",
    "CLAUDE_CODE_API_KEY_FILE_DESCRIPTOR",
    "CLAUDE_CODE_CONTAINER_ID",
    "CLAUDE_CODE_ENTRYPOINT",
    "CLAUDE_CODE_EXTRA_BODY",
    "CLAUDE_CODE_EXTRA_METADATA",
    "CLAUDE_CODE_GATEWAY_HINT_HEADERS",
    "CLAUDE_CODE_OAUTH_TOKEN",
    "CLAUDE_CODE_OAUTH_TOKEN_FILE_DESCRIPTOR",
    "CLAUDE_CODE_REMOTE",
    "CLAUDE_CODE_REMOTE_MEMORY_DIR",
    "CLAUDE_CODE_REMOTE_SESSION_ID",
    "CLAUDE_CODE_RETRY_GROUP_HEADER",
    "CLAUDE_CODE_USE_ANTHROPIC_AWS",
    "CLAUDE_CODE_USE_ANTHROPIC_GOOGLE_CLOUD",
    "CLAUDE_CODE_USE_BEDROCK",
    "CLAUDE_CODE_USE_FOUNDRY",
    "CLAUDE_CODE_USE_GATEWAY",
    "CLAUDE_CODE_USE_GATEWAY_AUTH",
    "CLAUDE_CODE_USE_MANTLE",
    "CLAUDE_CODE_USE_VERTEX",
    "CLAUDE_CODE_WEBSOCKET_AUTH_FILE_DESCRIPTOR",
    "CLAUDE_PROJECT_DIR",
    "CLAUDE_COWORK_MEMORY_EXTRA_GUIDELINES",
    "CLAUDE_COWORK_MEMORY_GUIDELINES",
    "CLAUDE_COWORK_MEMORY_INDEX_CONTENT",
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

/// A program that Claude Code runs each command, hook and MCP server through.
const SHELL_PREFIX: &str = "CLAUDE_CODE_SHELL_PREFIX";

/// Claude Code hands [`MESSAGES_ADDRESS`] on to what it starts, so a program with an Anthropic key of
/// its own (the person's app, its tests) would send that key to the plan. This takes the address out
/// again. Hooks and MCP servers, which get `CLAUDE_PROJECT_DIR`, run in `sh` as without this; the
/// model's commands in the shell that Claude Code wrote them for, which it names in `SHELL`.
/// VERIFIED with claude 2.1.260 and 2.1.358 on Linux.
#[cfg(unix)]
fn shell_script() -> String {
    format!(
        r#"#!/bin/sh
if [ "$ANTHROPIC_BASE_URL" = "{MESSAGES_ADDRESS}" ]; then
  unset ANTHROPIC_BASE_URL {OVER_SETTINGS} {}
fi
if [ -n "$CLAUDE_PROJECT_DIR" ]; then exec /bin/sh -c "$*"; fi
exec "${{SHELL:-/bin/sh}}" -c "$*"
"#,
        MODEL_SLOTS.join(" ")
    )
}

/// [`shell_script`] as a file in `state`, written when it is not there as it should be.
#[cfg(unix)]
fn shell_file(state: &std::path::Path) -> std::io::Result<String> {
    use std::os::unix::fs::PermissionsExt;
    let (file, script) = (state.join("opencode-go-shell"), shell_script());
    let runs = std::fs::metadata(&file).is_ok_and(|m| m.permissions().mode() & 0o100 != 0);
    if !runs || std::fs::read_to_string(&file).ok().as_ref() != Some(&script) {
        let new = file.with_extension(std::process::id().to_string());
        kael_shared::infrastructure::private_file::write_atomic(&new, &script)?;
        std::fs::set_permissions(&new, std::fs::Permissions::from_mode(0o700))?;
        std::fs::rename(&new, &file)?;
    }
    Ok(file.to_string_lossy().into_owned())
}

#[cfg(not(unix))]
fn shell_file(_: &std::path::Path) -> std::io::Result<String> {
    Err(std::io::ErrorKind::Unsupported.into())
}

/// [`route_with`] reading settings from the environment or `~/.kael.env`; the
/// [`kael_backend::infrastructure::claude::claude_cli::Route`] of Go turns. A prefix of the person's
/// own stays: it may be what guards their commands.
pub fn route(model: &str) -> (String, Vec<(String, String)>) {
    let (model, mut env) = route_with(model, &envfile::lookup);
    let state = kael_shared::infrastructure::jsonl_log::state_dir().filter(|_| envfile::lookup(SHELL_PREFIX).is_none());
    env.extend(state.and_then(|state| shell_file(&state).ok()).map(|file| (SHELL_PREFIX.to_string(), file)));
    (model, env)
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
        let mut env: Vec<String> = env.iter().map(|(k, v)| format!("{k}={v}")).collect();
        env.sort();
        let client = concat!("CLAUDE_AGENT_SDK_CLIENT_APP=kael/", env!("CARGO_PKG_VERSION"));
        assert_eq!(
            env,
            [
                "ANTHROPIC_AUTH_TOKEN=value-of-OPENCODE_API_KEY",
                "ANTHROPIC_BASE_URL=https://opencode.ai/inference/go/anthropic",
                "ANTHROPIC_DEFAULT_FABLE_MODEL=glm-5.4",
                "ANTHROPIC_DEFAULT_HAIKU_MODEL=glm-5.4",
                "ANTHROPIC_DEFAULT_OPUS_MODEL=glm-5.4",
                "ANTHROPIC_DEFAULT_SONNET_MODEL=glm-5.4",
                "ANTHROPIC_MODEL=glm-5.4",
                "ANTHROPIC_SMALL_FAST_MODEL=glm-5.4",
                client,
                "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC=1",
                "CLAUDE_CODE_PROVIDER_MANAGED_BY_HOST=1",
                "CLAUDE_CODE_SUBAGENT_MODEL=glm-5.4",
                "ENABLE_TOOL_SEARCH=false",
            ],
            "no other setting goes along, and the person's own number of tries stands"
        );
        assert_eq!(get(&route_with("glm-5.4", &|_| None).1, RETRIES), Some("3"));
    }

    #[cfg(unix)]
    #[test]
    fn what_a_go_turn_starts_does_not_get_the_plans_address_and_its_words_stay_whole() {
        let state = kael_testkit::scratch_dir::scratch_dir("go-shell", "a folder");
        let file = shell_file(&state).unwrap();
        assert_eq!(shell_file(&state).unwrap(), file, "it can be there already");
        let run = |address: &str, project: &str, command: &str| {
            let mut child = std::process::Command::new("/bin/sh");
            child.args([&file, command]).env("ANTHROPIC_BASE_URL", address).env("ANTHROPIC_MODEL", "glm-5.4");
            child.env("SHELL", "/bin/bash").env("CLAUDE_PROJECT_DIR", project);
            String::from_utf8(child.output().unwrap().stdout).unwrap()
        };
        let print = "printf '%s|' \"${ANTHROPIC_BASE_URL-none}\" \"${ANTHROPIC_MODEL-none}\" 'it is  \"two\"  $HOME' \"it's\"";
        for project in ["", "/repo"] {
            assert_eq!(run(MESSAGES_ADDRESS, project, print), "none|none|it is  \"two\"  $HOME|it's|");
        }
        assert_eq!(run("https://proxy.example", "", print), "https://proxy.example|glm-5.4|it is  \"two\"  $HOME|it's|", "another address is somebody's own");
        let shell = "printf \"${0##*/}\"";
        assert_eq!(run(MESSAGES_ADDRESS, "", shell), "bash", "a command of the model's runs in its own shell");
        assert_eq!(run(MESSAGES_ADDRESS, "/repo", shell), "sh", "a hook or an MCP server runs in sh, as Claude Code runs it");
    }

    #[test]
    fn without_the_key_or_for_another_model_a_turn_goes_nowhere() {
        for (model, key) in [("glm-5.4", None), ("glm-5.4", Some(" ")), ("claude-opus-5-6", Some("oc_sk_x"))] {
            let (_, env) = route_with(model, &|name| key.filter(|_| name == "OPENCODE_API_KEY").map(String::from));
            assert_eq!(get(&env, "ANTHROPIC_BASE_URL"), Some(NOWHERE_URL), "{model} {key:?}");
            assert_eq!(get(&env, "ANTHROPIC_AUTH_TOKEN"), Some("no-key"), "never empty: Claude Code would send the Claude login");
        }
    }

    /// By name, so that one that leaves [`KEPT_OUT`] fails here, with what happens when it is set.
    const NEVER_INHERITED: [(&str, &[&str]); 5] = [
        ("the commands of a worker, whose background process an MCP server started, run in sh", &["CLAUDE_PROJECT_DIR"]),
        (
            "another key or login goes along",
            &[
                "ANTHROPIC_API_KEY",
                "ANTHROPIC_PROFILE",
                "CLAUDE_CODE_API_KEY_FILE_DESCRIPTOR",
                "CLAUDE_CODE_OAUTH_TOKEN",
                "CLAUDE_CODE_OAUTH_TOKEN_FILE_DESCRIPTOR",
                "CLAUDE_CODE_WEBSOCKET_AUTH_FILE_DESCRIPTOR",
            ],
        ),
        (
            "each request names the person",
            &[
                "CLAUDE_CODE_ENTRYPOINT",
                "CLAUDE_CODE_REMOTE",
            ],
        ),
        (
            "its value or a header is sent",
            &[
                "ANTHROPIC_BETAS",
                "ANTHROPIC_CUSTOM_HEADERS",
                "CLAUDE_AGENT_SDK_VERSION",
                "CLAUDE_CODE_ADDITIONAL_PROTECTION",
                "CLAUDE_CODE_CONTAINER_ID",
                "CLAUDE_CODE_EXTRA_BODY",
                "CLAUDE_CODE_EXTRA_METADATA",
                "CLAUDE_CODE_GATEWAY_HINT_HEADERS",
                "CLAUDE_CODE_REMOTE_MEMORY_DIR",
                "CLAUDE_CODE_REMOTE_SESSION_ID",
                "CLAUDE_CODE_RETRY_GROUP_HEADER",
                "CLAUDE_COWORK_MEMORY_EXTRA_GUIDELINES",
                "CLAUDE_COWORK_MEMORY_GUIDELINES",
                "CLAUDE_COWORK_MEMORY_INDEX_CONTENT",
            ],
        ),
        (
            "the turn goes elsewhere",
            &[
                "ANTHROPIC_UNIX_SOCKET",
                "CLAUDE_CODE_USE_ANTHROPIC_AWS",
                "CLAUDE_CODE_USE_ANTHROPIC_GOOGLE_CLOUD",
                "CLAUDE_CODE_USE_BEDROCK",
                "CLAUDE_CODE_USE_FOUNDRY",
                "CLAUDE_CODE_USE_GATEWAY",
                "CLAUDE_CODE_USE_GATEWAY_AUTH",
                "CLAUDE_CODE_USE_MANTLE",
                "CLAUDE_CODE_USE_VERTEX",
            ],
        ),
    ];

    #[test]
    fn no_kind_of_run_inherits_what_names_the_person_or_leads_elsewhere() {
        use crate::infrastructure::backend_factory::{backend_for, questioning_backend_for, session_backend_for, worker_backend_for};
        let req = kael_backend::TurnRequest { dir: "/tmp".into(), model: "glm-5.4".into(), prompt: "hi".into(), images: vec![], session_id: None, mode: Default::default(), trust_project_settings: false, extra_dirs: vec![] };
        for backend in [backend_for, session_backend_for, questioning_backend_for, worker_backend_for] {
            let mut backend = backend(kael_backend::ProviderId::OpenCodeGo);
            backend.set_effort(kael_backend::Effort::Low);
            let command = backend.command(&req);
            let env: Vec<_> = command.as_std().get_envs().collect();
            let settings = command.as_std().get_args().skip_while(|a| *a != "--settings").nth(1).expect("--settings").to_string_lossy().into_owned();
            let settings: serde_json::Value = serde_json::from_str(&settings).unwrap();
            for (what, vars) in NEVER_INHERITED {
                for var in vars {
                    assert!(env.contains(&(var.as_ref(), None)), "from the shell, with {var} {what}");
                    assert_eq!(settings["env"][var], "", "from the person's settings, with {var} {what}");
                }
            }
            assert!(settings["apiKeyHelper"] == "" && settings["customHeadersHelper"] == "", "{settings}");
            assert!(env.iter().any(|(k, v)| *k == "CLAUDE_CODE_PROVIDER_MANAGED_BY_HOST" && v.is_some()));
            assert!(env.iter().any(|(k, v)| *k == "MAX_THINKING_TOKENS" && v.is_some()), "/effort reaches the plan");
        }
    }
}
