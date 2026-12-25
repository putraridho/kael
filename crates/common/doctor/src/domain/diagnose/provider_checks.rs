//! One check per provider, and the exact steps to get a provider from its state to ready.

use kael_providers::domain::availability::{Availability, State};
use kael_providers::domain::funding::Funding;
use kael_providers::domain::login_hints::{install_hint, login_again, login_command, OPENCODE_KEY};
use kael_providers::domain::readiness::NO_GO_PLAN_STEP;
use kael_shared::ProviderId;

use super::{check, steps, Check, Severity};

pub(super) fn no_provider_check(ready: &[ProviderId]) -> Option<Check> {
    ready.is_empty().then(|| {
        check(
            "no-provider",
            "No provider is ready",
            Severity::Problem,
            "Every turn needs at least one provider that is installed and logged in.",
            steps(&["Set up one provider using the steps for it below"]),
        )
    })
}

/// Kael can't see this setting, and with it on OpenCode charges credit instead of stopping.
const USE_BALANCE_STEP: &str = "On OpenCode's Go page, check that \"Use balance\" is off, or work past a limit is charged to your credit";

/// How `a` stands.
pub(super) fn provider_check(a: &Availability, env_path: &str, funding: Option<Funding>) -> Check {
    let name = a.provider.as_str();
    if a.provider == ProviderId::OpenCodeGo && a.state != State::Ready {
        return go_check(a, env_path);
    }
    let (severity, title, mut fix) = match a.state {
        State::Ready if funding.is_some_and(|f| !f.is_native()) => (Severity::Info, format!("{name} is ready, billing is not a plan"), Vec::new()),
        State::Ready if a.provider == ProviderId::OpenCodeGo => (Severity::Info, format!("{name} is ready"), vec![USE_BALANCE_STEP.to_string()]),
        State::Ready => (Severity::Ok, format!("{name} is ready"), Vec::new()),
        State::NotInstalled => (Severity::Info, format!("{name} is not installed"), fix_steps(a.provider, a.state, env_path)),
        State::NotLoggedIn => (Severity::Warn, format!("{name} is installed but not logged in"), fix_steps(a.provider, a.state, env_path)),
        State::NoKey => (Severity::Warn, format!("{name} has no API key"), fix_steps(a.provider, a.state, env_path)),
        State::NoPlan => (Severity::Warn, format!("{name} is logged in, but its plan cannot use it"), fix_steps(a.provider, a.state, env_path)),
        State::Unknown => (Severity::Warn, format!("{name}: could not tell if it is usable"), fix_steps(a.provider, a.state, env_path)),
    };
    fix.dedup();
    check(provider_id(a.provider), title, severity, provider_detail(a, funding), fix)
}

/// OpenCode Go when it can't run. Without a key it is one line, and with a key that has no such plan
/// no warning: most people have no such plan, and OpenCode's other keys have the same name.
fn go_check(a: &Availability, env_path: &str) -> Check {
    let name = a.provider.as_str();
    let (severity, title, fix) = match a.state {
        State::NoKey => {
            let how = format!("Optional: OpenCode's Go plan, a flat price a month. {}", login_steps(a.provider, env_path).join(" "));
            return check(provider_id(a.provider), format!("{name} is not set up"), Severity::Info, how, Vec::new());
        }
        State::NoPlan => (Severity::Info, format!("{name} is off: no Go plan"), vec![NO_GO_PLAN_STEP.to_string()]),
        State::NotLoggedIn => (Severity::Warn, format!("{name}: OpenCode refused the key"), vec![format!("Check the key: {}", login_again(a.provider))]),
        State::NotInstalled => (Severity::Warn, format!("{name} can't run yet"), install_steps(a.provider)),
        State::Ready | State::Unknown => (Severity::Warn, format!("{name}: could not tell if it is usable"), unknown_steps(a.provider)),
    };
    check(provider_id(a.provider), title, severity, provider_detail(a, None), fix)
}

/// One stable id per provider, for renderers that want to find a check.
pub(super) fn provider_id(p: ProviderId) -> &'static str {
    match p {
        ProviderId::Claude => "provider-claude",
        ProviderId::DeepSeek => "provider-deepseek",
        ProviderId::Codex => "provider-codex",
        ProviderId::Gemini => "provider-gemini",
        ProviderId::Grok => "provider-grok",
        ProviderId::OpenCodeGo => "provider-opencode-go",
        ProviderId::Oathbreaker => "provider-oathbreaker",
        ProviderId::NanoGpt => "provider-nanogpt",
        ProviderId::Uncensored => "provider-uncensored",
    }
}

/// State, plan, models and the probe's own words.
fn provider_detail(a: &Availability, funding: Option<Funding>) -> String {
    let mut parts: Vec<String> = Vec::new();
    if a.state == State::Ready {
        if let Some(plan) = &a.plan {
            parts.push(format!("plan: {plan}"));
        }
        match &a.models {
            Some(models) if !models.is_empty() => parts.push(format!("models: {}", models.join(", "))),
            Some(_) => parts.push("its service lists no model that Kael can use now".to_string()),
            None => parts.push("models: all the router knows for it".to_string()),
        }
    }
    if !a.detail.is_empty() {
        parts.push(a.detail.clone());
    }
    if let Some(funding) = funding.filter(|_| a.state == State::Ready) {
        parts.push(format!("billing: {}", funding.label(a.provider)));
        if !funding.is_native() {
            parts.push("counts as paid use".to_string());
        }
    }
    if a.provider == ProviderId::DeepSeek && a.state != State::NotInstalled {
        parts.push("billed per token; adding a key creates no subscription".to_string());
    }
    parts.join("; ")
}

/// The exact steps to get `provider` from `state` to ready. Installing comes first,
/// then logging in. Steps that are commands are the command alone.
pub(super) fn fix_steps(provider: ProviderId, state: State, env_path: &str) -> Vec<String> {
    match state {
        State::Ready => Vec::new(),
        State::NotInstalled => [install_steps(provider), login_steps(provider, env_path)].concat(),
        State::NotLoggedIn | State::NoKey => login_steps(provider, env_path),
        State::NoPlan => [vec![format!("Upgrade the {provider} plan, or log in with an account whose plan includes it")], login_steps(provider, env_path)].concat(),
        State::Unknown => unknown_steps(provider),
    }
}

fn install_steps(provider: ProviderId) -> Vec<String> {
    vec![install_hint(provider).to_string()]
}

pub fn login_steps(provider: ProviderId, env_path: &str) -> Vec<String> {
    let cmd = login_command(provider).unwrap_or_default();
    match provider {
        ProviderId::Claude => vec![cmd.to_string()],
        ProviderId::Codex => vec![cmd.to_string(), format!("{cmd} --device-auth (if this machine is headless)")],
        ProviderId::Gemini => vec![
            format!("Run `{cmd}` once and sign in (over SSH it prints a link to open on another computer)"),
            format!("or set GEMINI_API_KEY=<key> in {env_path} (if Gemini stays not ready, `export GEMINI_API_KEY=<key>` in your shell)"),
            "Gemini CLI's own login is retired by Google; `gemini` is used only where `agy` is not installed".to_string(),
        ],
        ProviderId::Grok => vec![
            format!("{cmd} (first run installs it, which can take minutes)"),
            "Sign in when it asks (needs SuperGrok or X Premium+, the $8 plan likely lacks the CLI)".to_string(),
            format!("or set XAI_API_KEY=<key> in {env_path} (billed per token by xAI)"),
        ],
        ProviderId::DeepSeek => vec![format!("Add DEEPSEEK_API_KEY=<key> to {env_path} (billed per token)")],
        ProviderId::OpenCodeGo => vec![format!("Create a key at https://opencode.ai/console, in the workspace that has the plan, and add {OPENCODE_KEY}=<key> to {env_path}")],
        ProviderId::Oathbreaker | ProviderId::NanoGpt => kael_providers::domain::login_hints::uncensored_key_steps(env_path)
            .into_iter()
            .filter(|step| kael_providers::domain::login_hints::host_key(provider).is_some_and(|key| step.contains(key)))
            .collect(),
        ProviderId::Uncensored => kael_providers::domain::login_hints::uncensored_key_steps(env_path),
    }
}

fn unknown_steps(provider: ProviderId) -> Vec<String> {
    let status = match provider {
        ProviderId::Claude => Some("claude auth status"),
        ProviderId::Codex => Some("codex login status"),
        ProviderId::Gemini => Some("agy usage (shows your quota once you are signed in)"),
        _ => None,
    };
    status.into_iter().map(String::from).chain(["/providers refresh".to_string()]).collect()
}
