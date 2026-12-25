//! Running provider probes concurrently with timeouts and slow-probe retries.

use std::future::Future;
use std::time::Duration;

use kael_backend::ProviderId;

use crate::domain::availability::{avail, Availability, State, PROBE_CAP};

/// Probe every provider concurrently, each capped at [`PROBE_CAP`]. `probe` is the one
/// provider's uncapped probe: it gathers the facts, so it lives outside the domain.
pub async fn probe_all<P, Fut>(probe: P) -> Vec<Availability>
where
    P: Fn(ProviderId) -> Fut,
    Fut: Future<Output = Availability>,
{
    let (claude, deepseek, codex, gemini, grok, opencode_go, oathbreaker, nanogpt) = tokio::join!(
        capped(PROBE_CAP, ProviderId::Claude, probe(ProviderId::Claude)),
        capped(PROBE_CAP, ProviderId::DeepSeek, probe(ProviderId::DeepSeek)),
        capped(PROBE_CAP, ProviderId::Codex, probe(ProviderId::Codex)),
        capped(PROBE_CAP, ProviderId::Gemini, probe(ProviderId::Gemini)),
        capped(PROBE_CAP, ProviderId::Grok, probe(ProviderId::Grok)),
        capped(PROBE_CAP, ProviderId::OpenCodeGo, probe(ProviderId::OpenCodeGo)),
        capped(PROBE_CAP, ProviderId::Oathbreaker, probe(ProviderId::Oathbreaker)),
        capped(PROBE_CAP, ProviderId::NanoGpt, probe(ProviderId::NanoGpt)),
    );
    vec![claude, deepseek, codex, gemini, grok, opencode_go, oathbreaker, nanogpt]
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

/// Probe each of `providers` once more, all at once, each under `cap`, and hand every
/// answer to `done` as it arrives (so a quick one is not held back by a slow one). It is
/// the whole policy: one retry, never a loop. `probe` is injected so tests need no CLI.
pub async fn retry_unknown<P, Fut>(providers: Vec<ProviderId>, cap: Duration, probe: P, mut done: impl FnMut(Availability))
where
    P: Fn(ProviderId) -> Fut,
    Fut: Future<Output = Availability> + Send + 'static,
{
    let mut running = tokio::task::JoinSet::new();
    for provider in providers {
        running.spawn(capped(cap, provider, probe(provider)));
    }
    while let Some(finished) = running.join_next().await {
        if let Ok(answer) = finished {
            done(answer);
        }
    }
}

/// Run one probe under `cap`. A probe that hangs must not delay startup, and "could
/// not tell" is safe: Unknown is not Ready, so nothing is routed there.
pub(crate) async fn capped(cap: Duration, provider: ProviderId, probe: impl Future<Output = Availability>) -> Availability {
    match tokio::time::timeout(cap, probe).await {
        Ok(a) => a,
        Err(_) => avail(provider, State::Unknown, format!("probe timed out after {}s", cap.as_secs_f32())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::availability::retry::RETRY_CAP;

    fn ready(provider: ProviderId) -> Availability {
        Availability { provider, state: State::Ready, plan: None, models: None, detail: "ok".into(), verified: false }
    }

    #[tokio::test]
    async fn probe_all_reporting_streams_as_each_finishes_and_returns_canonical_order() {
        let fake = |p: ProviderId| async move {
            let delay_ms = match p {
                ProviderId::Gemini => 0,
                ProviderId::Codex => 20,
                ProviderId::Grok => 30,
                ProviderId::DeepSeek => 35,
                ProviderId::OpenCodeGo => 38,
                ProviderId::Oathbreaker => 40,
                ProviderId::NanoGpt => 45,
                ProviderId::Claude => 70,
                ProviderId::Uncensored => 0,
            };
            if delay_ms > 0 {
                tokio::time::sleep(Duration::from_millis(delay_ms)).await;
            }
            ready(p)
        };
        let mut streamed = Vec::new();
        let results = probe_all_reporting(fake, |a| streamed.push(a.provider)).await;

        let canonical = [
            ProviderId::Claude,
            ProviderId::DeepSeek,
            ProviderId::Codex,
            ProviderId::Gemini,
            ProviderId::Grok,
            ProviderId::OpenCodeGo,
            ProviderId::Oathbreaker,
            ProviderId::NanoGpt,
        ];
        let returned: Vec<ProviderId> = results.iter().map(|a| a.provider).collect();
        assert_eq!(returned, canonical, "returned list must preserve exact canonical order");
        assert_eq!(streamed.len(), canonical.len());

        let pos = |p: ProviderId| streamed.iter().position(|&x| x == p).expect("provider streamed");
        assert!(pos(ProviderId::Gemini) < pos(ProviderId::Codex), "faster provider reports before slower: {streamed:?}");
        assert!(pos(ProviderId::Codex) < pos(ProviderId::Claude), "faster provider reports before slowest: {streamed:?}");
    }

    #[tokio::test]
    async fn slow_probe_becomes_unknown() {
        let never = std::future::pending::<Availability>();
        let a = capped(Duration::from_millis(30), ProviderId::Grok, never).await;
        assert_eq!((a.provider, a.state), (ProviderId::Grok, State::Unknown));
        assert!(a.detail.contains("timed out") && !a.verified);
    }

    #[tokio::test]
    async fn fast_probe_passes_through() {
        let a = capped(Duration::from_secs(1), ProviderId::Claude, async { ready(ProviderId::Claude) }).await;
        assert_eq!(a.state, State::Ready);
    }

    #[tokio::test]
    async fn the_retry_asks_each_provider_once_under_the_cap_and_reports_answers_as_they_come() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;
        let calls = Arc::new(AtomicUsize::new(0));
        let counter = calls.clone();
        let fake = move |p: ProviderId| {
            counter.fetch_add(1, Ordering::SeqCst);
            async move {
                if p == ProviderId::Codex {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                    ready(p)
                } else {
                    std::future::pending().await
                }
            }
        };
        let mut answers = Vec::new();
        retry_unknown(vec![ProviderId::Claude, ProviderId::Codex], Duration::from_millis(150), fake, |a| answers.push((a.provider, a.state))).await;
        assert_eq!(answers, [(ProviderId::Codex, State::Ready), (ProviderId::Claude, State::Unknown)], "the quick one is not held back by the slow one");
        assert_eq!(calls.load(Ordering::SeqCst), 2, "one retry each, never a loop");
    }

    #[tokio::test]
    async fn a_retry_with_nothing_to_retry_does_nothing() {
        let mut seen = 0;
        retry_unknown(Vec::new(), RETRY_CAP, |p| async move { ready(p) }, |_| seen += 1).await;
        assert_eq!(seen, 0);
    }
}
