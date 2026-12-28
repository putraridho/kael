//! Running provider probes concurrently with timeouts and slow-probe retries.

use std::future::Future;
use std::time::Duration;

use kael_backend::ProviderId;
use kael_shared::ALL_PROVIDERS;
use tokio::task::JoinSet;

use crate::domain::availability::{avail, Availability, State};

/// The probes that had no answer within the cap and are still at work. They are stopped when
/// this is dropped; [`retry_unknown`] waits for their answers instead of starting
/// again, so a check that needs a little longer than the cap is not made twice.
#[derive(Debug, Default)]
pub struct StillProbing {
    providers: Vec<ProviderId>,
    probes: JoinSet<Availability>,
}

/// Probe every provider concurrently and wait at most `cap` for the answers, calling `on_done`
/// the instant each one is in. One without an answer by then is [`State::Unknown`], which is
/// safe because nothing is routed there; it is reported as such and goes on in the second value.
/// The list is in the order of [`ALL_PROVIDERS`], whoever was first. `probe` is the one
/// provider's uncapped probe.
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

/// Probe each of `providers` once more, all at once, each under `cap`, and hand every
/// answer to `done` as it arrives (so a quick one is not held back by a slow one). One whose
/// first probe is `still` at work is waited for instead, for as long. It is the whole policy:
/// one retry, never a loop. `probe` is injected so tests need no CLI.
pub async fn retry_unknown<P, Fut>(
    providers: Vec<ProviderId>,
    still: StillProbing,
    cap: Duration,
    probe: P,
    mut done: impl FnMut(Availability),
)
where
    P: Fn(ProviderId) -> Fut,
    Fut: Future<Output = Availability> + Send + 'static,
{
    let StillProbing { providers: waited_for, probes: mut running } = still;
    for provider in providers {
        if !waited_for.contains(&provider) {
            running.spawn(probe(provider));
        }
    }
    let _ = tokio::time::timeout(cap, async {
        while let Some(finished) = running.join_next().await {
            finished.into_iter().for_each(&mut done);
        }
    })
    .await;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::availability::retry::{retry_candidates, RETRY_CAP};

    fn ready(provider: ProviderId) -> Availability {
        Availability { provider, state: State::Ready, plan: None, models: None, detail: "ok".into(), verified: false }
    }

    #[tokio::test]
    async fn a_probe_with_no_answer_within_the_cap_is_unknown_and_the_others_pass_through() {
        let probe = |p: ProviderId| async move {
            match p {
                ProviderId::Grok => std::future::pending().await,
                _ => ready(p),
            }
        };
        let mut said = Vec::new();
        let (all, slow) = probe_all(Duration::from_millis(60), probe, |a| said.push((a.provider, a.state))).await;
        assert_eq!(all.iter().map(|a| a.provider).collect::<Vec<_>>(), ALL_PROVIDERS);
        assert_eq!(retry_candidates(&all), [ProviderId::Grok]);
        assert!(all.iter().any(|a| a.detail.contains("timed out") && !a.verified));
        assert_eq!(slow.providers, [ProviderId::Grok]);
        assert_eq!((said.len(), said.last()), (all.len(), Some(&(ProviderId::Grok, State::Unknown))), "the one given up on is told too, last");
    }

    #[tokio::test]
    async fn probe_all_reports_as_each_finishes_and_returns_canonical_order() {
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
        let (results, slow) = probe_all(Duration::from_secs(5), fake, |a| streamed.push(a.provider)).await;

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
        assert!(slow.providers.is_empty() && slow.probes.is_empty());

        let pos = |p: ProviderId| streamed.iter().position(|&x| x == p).expect("provider streamed");
        assert!(pos(ProviderId::Gemini) < pos(ProviderId::Codex), "faster provider reports before slower: {streamed:?}");
        assert!(pos(ProviderId::Codex) < pos(ProviderId::Claude), "faster provider reports before slowest: {streamed:?}");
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
        retry_unknown(vec![ProviderId::Claude, ProviderId::Codex], StillProbing::default(), Duration::from_millis(150), fake, |a| answers.push((a.provider, a.state))).await;
        assert_eq!(answers, [(ProviderId::Codex, State::Ready)], "the quick one is not held back by the slow one, which has no answer");
        assert_eq!(calls.load(Ordering::SeqCst), 2, "one retry each, never a loop");
    }

    #[tokio::test]
    async fn a_retry_with_nothing_to_retry_does_nothing() {
        let mut seen = 0;
        retry_unknown(Vec::new(), StillProbing::default(), RETRY_CAP, |p| async move { ready(p) }, |_| seen += 1).await;
        assert_eq!(seen, 0);
    }
}
