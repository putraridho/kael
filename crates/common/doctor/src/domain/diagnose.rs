//! `doctor`: what is set up, what is not, and the exact thing to do about each gap.
//!
//! The decision logic is pure: [`diagnose`] turns an [`Inputs`] snapshot into a
//! [`Report`] of structured [`Check`]s, and [`first_run_hint`] turns provider
//! availability into the short startup nudge. Neither does IO, so both are
//! table-tested. Only [`gather`] touches the machine (file metadata, a scratch write,
//! `git`, one tiny Jev request), and it never panics: a failed probe is a fact
//! (`Some(false)`), not an error. Colors and layout belong to whoever renders the report.

use std::cmp::Reverse;
use std::path::PathBuf;

use kael_providers::domain::availability::{Availability, State};
use kael_providers::domain::funding::Fundings;
use kael_providers::domain::login_hints::DEFAULT_ENV_PATH;
use kael_providers::domain::readiness_view::ReadinessView;
use kael_shared::ProviderId;

pub mod claude_effort_checks;
mod jev_service_checks;
mod machine_checks;
pub mod provider_checks;
mod readiness_checks;
pub mod startup_hint;
mod state_checks;
#[cfg(test)]
mod tests;

use claude_effort_checks::{claude_effort_check, ClaudeEffortSettings};
use jev_service_checks::{jev_key_check, jev_reachable_check};
use machine_checks::{env_perms_check, git_check, state_dir_check};
use provider_checks::{no_provider_check, provider_check};
use readiness_checks::{handshake_check, readiness_checks};
use state_checks::{blocked_check, cooldown_check, credits_check, retired_check};


/// Most severe is greatest, so sorting descending puts Problems first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Severity {
    Ok,
    Info,
    Warn,
    Problem,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Check {
    pub id: &'static str,
    pub title: String,
    pub severity: Severity,
    pub detail: String,
    /// Exact commands or steps, in order. Empty when there is nothing to do.
    pub fix: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    /// Problems first, then Warns, then Infos, then Oks; stable within a severity.
    pub checks: Vec<Check>,
    pub ready_providers: Vec<ProviderId>,
    /// One plain sentence on what routing can do right now.
    pub routing_note: String,
}

/// What `~/.kael.env` (or `$JEV_ROUTER_ENV`) looks like on disk.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct EnvFileFacts {
    pub path: PathBuf,
    /// Permission bits (`mode & 0o777`); `None` where the platform has none.
    pub mode_bits: Option<u32>,
    pub has_keys: bool,
}

/// Every fact [`diagnose`] needs. `None` means "not checked": the check is left out
/// rather than guessed.
#[derive(Debug, Clone, Default)]
pub struct Inputs {
    pub avail: Vec<Availability>,
    pub jev_key_present: bool,
    pub jev_reachable: Option<bool>,
    /// The Jev model routing asks for (`JEV_MODEL`, else the pinned default); `None` when
    /// there is no key.
    pub jev_model: Option<String>,
    pub in_git_repo: Option<bool>,
    pub state_dir_writable: Option<bool>,
    pub env_file: Option<EnvFileFacts>,
    /// Active cooldowns, one human line each ("claude cooling for 12m").
    pub cooldown_lines: Vec<String>,
    /// Providers skipped for this session, with why.
    pub blocked: Vec<(ProviderId, String)>,
    pub allow_credits: bool,
    /// Retired settings still set in the environment or the key file, with what replaces each.
    pub retired: Vec<(&'static str, &'static str)>,
    /// How each provider's CLI is funded; one not inspected is left out of the report.
    pub fundings: Fundings,
    /// Each ready provider's readiness ladder: rung reached, evidence, next retry, the fix.
    pub readiness: Vec<ReadinessView>,
    /// What the capability handshake found, one line per provider; empty when it did not run.
    pub handshake: Vec<String>,
    /// The effort keys of each Claude Code settings file that sets any.
    pub claude_effort: Vec<ClaudeEffortSettings>,
}


/// The whole report. Pure.
pub fn diagnose(inputs: &Inputs) -> Report {
    let env_path = env_path_text(inputs);
    let ready = ready_providers(inputs);

    let mut checks: Vec<Check> = Vec::new();
    checks.extend(no_provider_check(&ready));
    checks.push(jev_key_check(inputs.jev_key_present, &env_path));
    checks.extend(jev_reachable_check(inputs));
    checks.extend(inputs.avail.iter().filter(|a| a.state != State::Ready || !inputs.blocked.iter().any(|(p, _)| *p == a.provider))
        .map(|a| provider_check(a, &env_path, inputs.fundings.get(a.provider))));
    checks.extend(git_check(inputs.in_git_repo));
    checks.extend(state_dir_check(inputs.state_dir_writable));
    checks.extend(env_perms_check(inputs.env_file.as_ref()));
    checks.extend(credits_check(inputs));
    checks.extend(retired_check(&inputs.retired, &env_path));
    checks.extend(cooldown_check(&inputs.cooldown_lines));
    checks.extend(blocked_check(&inputs.blocked));
    checks.extend(readiness_checks(&inputs.readiness));
    checks.extend(handshake_check(&inputs.handshake));
    checks.extend(claude_effort_check(&inputs.claude_effort));

    checks.sort_by_key(|c| Reverse(c.severity));

    let routing_note = routing_note(&ready);
    Report { checks, ready_providers: ready, routing_note }
}

/// Ready providers that are not blocked for this session, in availability order.
fn ready_providers(inputs: &Inputs) -> Vec<ProviderId> {
    inputs
        .avail
        .iter()
        .filter(|a| a.state == State::Ready)
        .map(|a| a.provider)
        .filter(|p| !inputs.blocked.iter().any(|(b, _)| b == p))
        .filter(|p| !inputs.readiness.iter().any(|v| v.provider == *p && v.failed.is_some()))
        .collect()
}

fn routing_note(ready: &[ProviderId]) -> String {
    match ready {
        [] => "No provider is ready, so nothing can run yet. Set one up using the steps above.".to_string(),
        [ProviderId::OpenCodeGo] => "Only opencode-go is ready, so every turn runs on it, except security work, which it never gets. Add a second provider for that.".to_string(),
        [only] => format!("Only {only} is ready, so every turn runs on {only}. Add a second provider to route by task type."),
        many => format!("Routing across {}.", many.iter().map(ProviderId::as_str).collect::<Vec<_>>().join(", ")),
    }
}

fn env_path_text(inputs: &Inputs) -> String {
    inputs.env_file.as_ref().map_or_else(|| DEFAULT_ENV_PATH.to_string(), |f| f.path.display().to_string())
}

fn check(id: &'static str, title: impl Into<String>, severity: Severity, detail: impl Into<String>, fix: Vec<String>) -> Check {
    Check { id, title: title.into(), severity, detail: detail.into(), fix }
}

fn steps(items: &[&str]) -> Vec<String> {
    items.iter().map(|s| s.to_string()).collect()
}
