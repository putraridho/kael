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


/// Probe every provider concurrently, each capped at [`PROBE_CAP`]. `probe` is the one
/// provider's uncapped probe: it gathers the facts, so it lives outside the domain.
pub async fn probe_all<P, Fut>(probe: P) -> Vec<Availability>
where
    P: Fn(ProviderId) -> Fut,
    Fut: Future<Output = Availability>,
{
    let (claude, deepseek, codex, gemini, grok, oathbreaker, nanogpt) = tokio::join!(
        capped(PROBE_CAP, ProviderId::Claude, probe(ProviderId::Claude)),
        capped(PROBE_CAP, ProviderId::DeepSeek, probe(ProviderId::DeepSeek)),
        capped(PROBE_CAP, ProviderId::Codex, probe(ProviderId::Codex)),
        capped(PROBE_CAP, ProviderId::Gemini, probe(ProviderId::Gemini)),
        capped(PROBE_CAP, ProviderId::Grok, probe(ProviderId::Grok)),
        capped(PROBE_CAP, ProviderId::Oathbreaker, probe(ProviderId::Oathbreaker)),
        capped(PROBE_CAP, ProviderId::NanoGpt, probe(ProviderId::NanoGpt)),
    );
    vec![claude, deepseek, codex, gemini, grok, oathbreaker, nanogpt]
}

/// Probe every provider concurrently under [`PROBE_CAP`], calling `on_done` the instant each
/// provider finishes while preserving canonical [`kael_shared::ALL_PROVIDERS`] order in the
/// returned list.
pub async fn probe_all_reporting<P, Fut>(probe: P, mut on_done: impl FnMut(&Availability)) -> Vec<Availability>
where
    P: Fn(ProviderId) -> Fut,
    Fut: Future<Output = Availability> + Send + 'static,
{
    let mut running = tokio::task::JoinSet::new();
    for (index, provider) in kael_shared::ALL_PROVIDERS.into_iter().enumerate() {
        let fut = probe(provider);
        running.spawn(async move { (index, capped(PROBE_CAP, provider, fut).await) });
    }
    let mut slots: [Option<Availability>; kael_shared::ALL_PROVIDERS.len()] = std::array::from_fn(|_| None);
    while let Some(joined) = running.join_next().await {
        if let Ok((index, answer)) = joined {
            on_done(&answer);
            slots[index] = Some(answer);
        }
    }
    kael_shared::ALL_PROVIDERS
        .into_iter()
        .zip(slots)
        .map(|(provider, slot)| slot.unwrap_or_else(|| avail(provider, State::Unknown, "probe task failed")))
        .collect()
}

/// Run one probe under `cap`. A probe that hangs must not delay startup, and "could
/// not tell" is safe: Unknown is not Ready, so nothing is routed there.
pub(super) async fn capped(cap: Duration, provider: ProviderId, probe: impl Future<Output = Availability>) -> Availability {
    match tokio::time::timeout(cap, probe).await {
        Ok(a) => a,
        Err(_) => avail(provider, State::Unknown, format!("probe timed out after {}s", cap.as_secs_f32())),
    }
}
