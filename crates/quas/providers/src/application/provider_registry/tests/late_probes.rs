//! Background probe answers: slow-probe retry and cache refresh.

use std::sync::Mutex;

use super::*;
use crate::application::provider_registry::{LateMerge, LateProbes};

    fn slow_start() -> Runtime {
        Runtime::for_tests(vec![availability(Claude, State::Ready), availability(Codex, State::Unknown), availability(Gemini, State::NotLoggedIn)])
    }

    #[tokio::test]
    async fn a_provider_that_timed_out_at_startup_becomes_usable_once_its_retry_succeeds() {
        let mut rt = slow_start();
        assert!(!rt.usable(NOW).contains(some_model(Codex)), "unknown is not routed to");
        let said = std::sync::Arc::new(Mutex::new(Vec::new()));
        let said_in = said.clone();
        let probe = |p: ProviderId| async move {
            tokio::time::sleep(std::time::Duration::from_millis(30)).await;
            availability(p, State::Ready)
        };
        rt.retry_slow_probes_with(std::time::Duration::from_secs(5), probe, move |a| said_in.lock().unwrap().push(a.provider));
        assert!(!rt.absorb_late(), "nothing has arrived yet, and asking must not block");
        assert!(said.lock().unwrap().is_empty(), "no notice before the answer is applied");
        while rt.late.is_some() {
            rt.absorb_late();
            tokio::task::yield_now().await;
        }
        assert_eq!(*said.lock().unwrap(), vec![Codex], "announced once, when it was applied");
        assert_eq!(rt.avail.iter().find(|a| a.provider == Codex).map(|a| a.state), Some(State::Ready));
        assert!(rt.usable(NOW).contains(some_model(Codex)));
        assert_eq!(rt.avail.iter().find(|a| a.provider == Gemini).map(|a| a.state), Some(State::NotLoggedIn));
        assert!(!rt.absorb_late(), "applied once");
    }

    #[tokio::test]
    async fn a_background_refresh_corrects_a_cached_answer_and_announces_only_what_became_ready() {
        let mut rt = Runtime::for_tests(vec![availability(Claude, State::Ready), availability(Codex, State::NotLoggedIn), availability(Gemini, State::Ready)]);
        let said = std::sync::Arc::new(Mutex::new(Vec::new()));
        let said_in = said.clone();
        let (tx, answers) = tokio::sync::mpsc::unbounded_channel();
        rt.late = Some(LateProbes { answers, merge: LateMerge::Refresh, on_ready: Box::new(move |a| said_in.lock().unwrap().push(a.provider)) });
        let _ = tx.send(availability(Claude, State::Ready)); // same as cached: nothing to do
        let _ = tx.send(availability(Codex, State::Ready)); // logged in since the cache was written
        let _ = tx.send(availability(Gemini, State::NotLoggedIn)); // logged out since
        let _ = tx.send(availability(ProviderId::Grok, State::Unknown)); // could not tell: ignored
        assert!(rt.absorb_late());
        assert_eq!(*said.lock().unwrap(), vec![Codex], "only a provider that became ready is announced");
        let state = |rt: &Runtime, p| rt.avail.iter().find(|a| a.provider == p).map(|a| a.state);
        assert_eq!((state(&rt, Codex), state(&rt, Gemini)), (Some(State::Ready), Some(State::NotLoggedIn)));
        drop(tx);
        assert!(!rt.absorb_late());
        assert!(rt.late.is_none(), "the refresh ends with its channel");
    }

    #[tokio::test]
    async fn the_slow_probe_hook_attaches_to_a_running_refresh_instead_of_replacing_it() {
        let mut rt = Runtime::for_tests(vec![availability(Claude, State::Ready)]);
        let said = std::sync::Arc::new(Mutex::new(Vec::new()));
        let said_in = said.clone();
        let (tx, answers) = tokio::sync::mpsc::unbounded_channel();
        rt.late = Some(LateProbes { answers, merge: LateMerge::Refresh, on_ready: Box::new(|_| {}) });
        rt.retry_slow_probes_with(std::time::Duration::from_secs(5), |p| async move { availability(p, State::Ready) }, move |a| said_in.lock().unwrap().push(a.provider));
        let _ = tx.send(availability(Codex, State::Ready));
        rt.avail.push(availability(Codex, State::NotLoggedIn));
        rt.absorb_late();
        assert_eq!(*said.lock().unwrap(), vec![Codex]);
    }

    #[tokio::test]
    async fn a_retry_that_ends_unknown_again_changes_nothing_and_is_not_repeated() {
        let mut rt = slow_start();
        let probe = |p: ProviderId| async move { availability(p, State::Unknown) };
        rt.retry_slow_probes_with(std::time::Duration::from_secs(5), probe, |_| panic!("not ready"));
        while rt.late.is_some() {
            assert!(!rt.absorb_late());
            tokio::task::yield_now().await;
        }
        assert_eq!(rt.avail[1].state, State::Unknown);
        assert!(rt.late.is_none(), "one retry only: the receiver is gone");
    }

    #[tokio::test]
    async fn a_startup_probe_that_needs_longer_goes_on_and_is_not_started_again() {
        use crate::application::probe_runner::probe_all;
        use std::sync::atomic::{AtomicUsize, Ordering};
        let asked = std::sync::Arc::new(AtomicUsize::new(0));
        let probe = {
            let asked = asked.clone();
            move |p: ProviderId| {
                asked.fetch_add(usize::from(p == Codex), Ordering::Relaxed);
                async move {
                    if p == Codex {
                        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
                    }
                    availability(p, State::Ready)
                }
            }
        };
        let began = std::time::Instant::now();
        let (avail, slow) = probe_all(std::time::Duration::from_millis(200), probe.clone(), |_| {}).await;
        assert_eq!(avail.iter().filter(|a| a.state == State::Unknown).map(|a| a.provider).collect::<Vec<_>>(), [Codex]);
        let mut rt = Runtime::for_tests(avail);
        rt.slow = slow;
        rt.retry_slow_probes_with(std::time::Duration::from_secs(5), probe, |_| {});
        while rt.still_asking() {
            rt.absorb_late();
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        assert!(rt.avail.iter().all(|a| a.state == State::Ready));
        assert_eq!(asked.load(Ordering::Relaxed), 1, "asked once in all");
        assert!(began.elapsed() < std::time::Duration::from_millis(480), "the time it had already spent counts: {:?}", began.elapsed());
    }

    #[tokio::test]
    async fn nothing_is_retried_when_every_probe_gave_an_answer() {
        let mut rt = runtime();
        rt.retry_slow_probes_with(std::time::Duration::from_secs(5), |p| async move { availability(p, State::Ready) }, |_| panic!("no retry"));
        assert!(rt.late.is_none());
    }

    #[tokio::test]
    async fn a_refresh_that_already_found_the_provider_is_not_overwritten_by_the_late_answer() {
        let mut rt = slow_start();
        let said = std::sync::Arc::new(Mutex::new(Vec::new()));
        let said_in = said.clone();
        let (release, gate) = tokio::sync::oneshot::channel::<()>();
        let gate = std::sync::Arc::new(tokio::sync::Mutex::new(Some(gate)));
        let probe = move |p: ProviderId| {
            let gate = gate.clone();
            async move {
                if let Some(g) = gate.lock().await.take() {
                    let _ = g.await;
                }
                availability(p, State::Ready)
            }
        };
        rt.retry_slow_probes_with(std::time::Duration::from_secs(5), probe, move |a| said_in.lock().unwrap().push(a.provider));
        rt.apply_probe(vec![availability(Claude, State::Ready), availability(Codex, State::NotLoggedIn)]);
        release.send(()).unwrap();
        while rt.late.is_some() {
            rt.absorb_late();
            tokio::task::yield_now().await;
        }
        assert_eq!(rt.avail[1].state, State::NotLoggedIn);
        assert!(!rt.usable(NOW).contains(some_model(Codex)), "the refused answer does not make it routable");
        assert!(said.lock().unwrap().is_empty(), "and nobody is told it is ready: {:?}", said.lock().unwrap());
    }

    #[derive(Debug)]
    struct FakeProbeHost {
        cached: Option<Vec<Availability>>,
    }

    impl crate::application::ports::ReadinessHost for FakeProbeHost {
        fn readiness_key(&self, _provider: ProviderId) -> crate::domain::readiness::ReadinessKey {
            crate::domain::readiness::ReadinessKey { cli: String::new(), account: String::new(), backend: String::new() }
        }
        fn project_key(&self, _provider: ProviderId, _dir: &std::path::Path) -> String { String::new() }
        fn handshake(&self, _provider: ProviderId, _dir: std::path::PathBuf) -> crate::application::ports::BoxFuture<crate::domain::handshake::Handshake> {
            Box::pin(std::future::ready(crate::domain::handshake::Handshake::unverified("ok")))
        }
        fn load_readiness(&self, _path: &std::path::Path) -> crate::domain::readiness::Readiness { Default::default() }
        fn save_readiness(&self, _path: &std::path::Path, r: &crate::domain::readiness::Readiness) -> std::io::Result<crate::domain::readiness::Readiness> { Ok(r.clone()) }
    }

    impl crate::application::ports::ProviderHost for FakeProbeHost {
        fn probe(&self, provider: ProviderId) -> crate::application::ports::BoxFuture<Availability> {
            Box::pin(async move {
                let delay = if provider == ProviderId::Claude { 25 } else { 0 };
                if delay > 0 {
                    tokio::time::sleep(std::time::Duration::from_millis(delay)).await;
                }
                availability(provider, State::Ready)
            })
        }
        fn load_probe_cache(&self, _path: &std::path::Path, _now_ms: u64, _fp: u64) -> Option<Vec<Availability>> { self.cached.clone() }
        fn save_probe_cache(&self, _path: &std::path::Path, _now_ms: u64, _fp: u64, _avail: &[Availability]) {}
        fn load_cooldowns(&self, _path: &std::path::Path) -> crate::domain::reset_time::cooldowns::Cooldowns { Default::default() }
        fn save_cooldowns(&self, _path: &std::path::Path, c: &crate::domain::reset_time::cooldowns::Cooldowns, _now_ms: u64) -> std::io::Result<crate::domain::reset_time::cooldowns::Cooldowns> { Ok(c.clone()) }
        fn clear_cooldown(&self, _path: &std::path::Path, _p: ProviderId, _now_ms: u64) -> std::io::Result<crate::domain::reset_time::cooldowns::Cooldowns> { Ok(Default::default()) }
        fn load_breakers(&self, _path: &std::path::Path) -> crate::domain::breaker::Breakers { Default::default() }
        fn save_breakers(&self, _path: &std::path::Path, b: &crate::domain::breaker::Breakers) -> std::io::Result<crate::domain::breaker::Breakers> { Ok(b.clone()) }
        fn reported_windows(&self) -> crate::domain::window_book::WindowBook { Default::default() }
        fn file_stamp(&self, _path: &std::path::Path) -> Option<(std::time::SystemTime, u64)> { None }
        fn load_switches(&self, _path: &std::path::Path) -> crate::domain::switches::Switches { Default::default() }
        fn save_switches(&self, _path: &std::path::Path, _s: &crate::domain::switches::Switches) -> std::io::Result<()> { Ok(()) }
        fn resolve_reset_time(&self, _text: &str, _zone: Option<&str>) -> Option<u64> { None }
        fn reset_zone_exists(&self, _zone: &str) -> bool { false }
        fn plan_path(&self) -> Option<std::path::PathBuf> { None }
        fn load_plans(&self, _path: &std::path::Path) -> std::collections::HashMap<ProviderId, kael_backend::PlanUsage> { Default::default() }
        fn save_plans(&self, _path: &std::path::Path, _plans: &std::collections::HashMap<ProviderId, kael_backend::PlanUsage>) {}
        fn plan_is_current(&self, _plan: &kael_backend::PlanUsage, _now_s: u64) -> bool { true }
        fn latest_codex_plan(&self) -> Option<(kael_backend::PlanUsage, u64)> { None }
        fn fetch_credit(&self, _provider: ProviderId, _key: String) -> crate::application::ports::BoxFuture<Option<crate::domain::credit::Credit>> {
            Box::pin(std::future::ready(None))
        }
        fn env(&self, _name: &str) -> Option<String> { None }
        fn now_ms(&self) -> u64 { NOW }
        fn state_dir(&self) -> Option<std::path::PathBuf> { None }
        fn fundings(&self) -> crate::domain::funding::Fundings { Default::default() }
    }

    #[tokio::test]
    async fn start_cached_with_progress_reports_live_probes_and_skips_callback_on_cache_hit() {
        use crate::application::provider_registry::ProbeCache;
        use crate::domain::probe_source::ProbeSource;

        let live_host = std::sync::Arc::new(FakeProbeHost { cached: None });
        let mut live_seen = Vec::new();
        let (rt, src) = Runtime::start_cached_with_progress(None, live_host, |a| live_seen.push(a.provider)).await;
        assert_eq!(src, ProbeSource::Live);
        assert_eq!(live_seen.len(), 7, "all 7 providers streamed live: {live_seen:?}");
        assert_eq!(rt.avail.len(), 7);
        assert_eq!(rt.avail[0].provider, ProviderId::Claude, "canonical order preserved");

        let cached_host = std::sync::Arc::new(FakeProbeHost { cached: Some(rt.avail.clone()) });
        let mut cache_seen = Vec::new();
        let cache = Some(ProbeCache { path: std::path::PathBuf::from("/unused"), fingerprint: 1 });
        let (_rt_cached, src_cached) = Runtime::start_cached_with_progress(cache, cached_host, |a| cache_seen.push(a.provider)).await;
        assert_eq!(src_cached, ProbeSource::Cache);
        assert!(cache_seen.is_empty(), "cache hits do not invoke progress callback");
    }
