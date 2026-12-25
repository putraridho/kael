//! The short startup nudge.

use kael_providers::domain::availability::{Availability, State};
use kael_providers::domain::login_hints::DEFAULT_ENV_PATH;

use kael_shared::ProviderId;

use super::provider_checks::fix_steps;

/// A short nudge for startup, or `None` when everything useful is ready. Shown when
/// fewer than two providers are ready (routing has nothing to choose between) or one
/// is installed but not logged in. Providers that are not installed are never
/// mentioned individually, and neither is OpenCode Go without a key: it is a plan to buy, not
/// one half set up.
pub fn first_run_hint(avail: &[Availability]) -> Option<String> {
    let ready = avail.iter().filter(|a| a.state == State::Ready).count();
    let half_configured: Vec<&Availability> = avail
        .iter()
        .filter(|a| a.provider != ProviderId::OpenCodeGo || a.state != State::NoKey)
        .filter(|a| a.state == State::NotLoggedIn || (ready < 2 && a.state == State::NoKey))
        .collect();
    if ready >= 2 && half_configured.is_empty() {
        return None;
    }

    let mut lines: Vec<String> = Vec::new();
    match ready {
        0 => lines.push("No AI account is connected yet, so Kael has nothing to answer with.".to_string()),
        1 => lines.push("Only one AI account is connected, so Kael has nothing to switch between if it hits a limit.".to_string()),
        _ => {}
    }
    for a in half_configured {
        let first = fix_steps(a.provider, a.state, DEFAULT_ENV_PATH).into_iter().next().unwrap_or_default();
        let why = if a.state == State::NoKey { "needs an API key" } else { "is installed but not signed in" };
        lines.push(format!("{} {why}: {first}", a.provider));
    }
    if ready == 0 && lines.len() == 1 {
        lines.push("Run doctor for step-by-step setup help.".to_string());
    }
    Some(lines.join("\n"))
}
