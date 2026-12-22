//! Which providers the user can actually use right now. Decided once at startup,
//! BEFORE the first turn, because finding out by running a turn is slow (a logged-out
//! `codex` retries for ~35 s before it fails) and a turn sent to a provider the user
//! cannot use is a wasted turn.
//!
//! Every provider has the same shape: a thin IO function gathers cheap facts (a PATH
//! search, a status command, a small file), and a pure `decide_*` function turns
//! those facts into an [`Availability`]. Only the pure half is unit-tested, with
//! injected inputs, so no test touches real home files, real CLIs or the network.
//!
//! No probe ever sends a prompt. `grok` is never executed at all: here it is a lazy
//! mise wrapper and even `--version` starts a long install.


use std::future::Future;
use std::time::Duration;

use kael_backend::ProviderId;
use kael_shared::ALL_PROVIDERS;
use tokio::task::JoinSet;

pub mod claude;
pub mod codex;
pub mod deepseek;
pub mod gemini;
pub mod grok;
pub mod host;
pub mod mise;
pub mod render;
pub mod retry;
pub mod uncensored;
#[cfg(test)]
mod tests;
pub mod usable;

/// Each probe gets this long; a slower one is reported as [`State::Unknown`] rather
/// than holding up startup.
pub const PROBE_CAP: Duration = Duration::from_secs(5);

/// Can the user use this provider?
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Ready,
    NotInstalled,
    NotLoggedIn,
    /// An API-key provider with no key configured.
    NoKey,
    /// Logged in, but the account's plan cannot use this CLI at all and gives no free use of
    /// it (a Claude Free account: Claude Code needs Pro or higher).
    NoPlan,
    /// The probe could not tell (timed out, crashed, unreadable output).
    Unknown,
}

impl State {
    fn label(self) -> &'static str {
        match self {
            Self::Ready => "ready",
            Self::NotInstalled => "not installed",
            Self::NotLoggedIn => "not logged in",
            Self::NoKey => "no key",
            Self::NoPlan => "no plan",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Availability {
    pub provider: ProviderId,
    pub state: State,
    /// The account plan when the login says so ("max_5x", "plus", "pay-per-token").
    pub plan: Option<String>,
    /// Models this login may use, when the CLI lists them. `None` means "no list known".
    pub models: Option<Vec<String>>,
    /// Why, in a few words, for `/providers`.
    pub detail: String,
    /// False when the probe was written from documentation and has never been
    /// checked against the real CLI.
    pub verified: bool,
}

/// Whether a provider's probe has been run against the real CLI. One place, so a
/// probe is promoted to verified by changing one match arm.
fn is_verified(provider: ProviderId) -> bool {
    matches!(provider, ProviderId::Claude | ProviderId::Codex | ProviderId::DeepSeek)
}

fn avail(provider: ProviderId, state: State, detail: impl Into<String>) -> Availability {
    Availability { provider, state, plan: None, models: None, detail: detail.into(), verified: is_verified(provider) }
}


/// The probes that had no answer within the cap and are still at work. They are stopped when
/// this is dropped; [`retry::retry_unknown`] waits for their answers instead of starting
/// again, so a check that needs a little longer than the cap is not made twice.
#[derive(Debug, Default)]
pub struct StillProbing {
    pub(super) providers: Vec<ProviderId>,
    pub(super) probes: JoinSet<Availability>,
}

/// Probe every provider concurrently and wait at most `cap` for the answers, calling `on_done`
/// the instant each one is in. One without an answer by then is [`State::Unknown`], which is
/// safe because nothing is routed there; it is reported as such and goes on in the second value.
/// The list is in the order of [`ALL_PROVIDERS`], whoever was first. `probe` is the one
/// provider's uncapped probe: it gathers the facts, so it lives outside the domain.
pub async fn probe_all<P, Fut>(cap: Duration, probe: P, mut on_done: impl FnMut(&Availability)) -> (Vec<Availability>, StillProbing)
where
    P: Fn(ProviderId) -> Fut,
    Fut: Future<Output = Availability> + Send + 'static,
{
    let mut probes = JoinSet::new();
    for provider in ALL_PROVIDERS {
        probes.spawn(probe(provider));
    }
    let mut found: Vec<Availability> = Vec::new();
    let _ = tokio::time::timeout(cap, async {
        while let Some(finished) = probes.join_next().await {
            if let Ok(answer) = finished {
                on_done(&answer);
                found.push(answer);
            }
        }
    })
    .await;
    let mut providers = Vec::new();
    let all = ALL_PROVIDERS.into_iter().map(|provider| {
        if let Some(answer) = found.iter().find(|a| a.provider == provider) {
            return answer.clone();
        }
        let why = match probes.is_empty() {
            true => "probe task failed".to_string(),
            false => format!("probe timed out after {}s", cap.as_secs_f32()),
        };
        if !probes.is_empty() {
            providers.push(provider);
        }
        let unknown = avail(provider, State::Unknown, why);
        on_done(&unknown);
        unknown
    });
    let all = all.collect();
    (all, StillProbing { providers, probes })
}
