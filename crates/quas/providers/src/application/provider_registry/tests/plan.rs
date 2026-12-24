//! Plan utilization readings and their persistence.

use super::*;
use kael_backend::PlanUsage;

#[test]
fn fixture_turns_keep_supplied_account_readings() {
    let mut rt = runtime();
    let plan = PlanUsage::single("five_hour", 0.42, None);
    rt.note_plan(Codex, plan.clone());
    rt.after_turn(Codex);
    assert_eq!(rt.plan.get(&Codex), Some(&plan));
}

    #[test]
    fn plan_utilization_reports_the_latest_reading() {
        let mut rt = runtime();
        assert_eq!(rt.plan_utilization(Claude), None);
        rt.note_plan(Claude, PlanUsage::single("5h", 0.4, None));
        rt.note_plan(Claude, PlanUsage::single("5h", 0.7, None));
        assert_eq!(rt.plan_utilization(Claude), Some(0.7));
        assert_eq!(rt.plan_utilization(Codex), None);
        rt.note_plan(Codex, PlanUsage::single("5h", 0.9, Some(1)));
        assert_eq!(rt.plan_utilization(Codex), None);
    }

    #[test]
    fn a_background_gemini_reading_counts_at_once_and_is_kept_after_a_gemini_turn() {
        let mut rt = runtime();
        rt.note_plan(Gemini, PlanUsage::single("five_hour", 0.1, None));
        *rt.gemini_plan.reading.lock().unwrap() = Some(PlanUsage::single("seven_day", 0.6, None));
        assert_eq!(rt.plan_utilization(Gemini), Some(0.6));
        assert_eq!(rt.plan.get(&Gemini).map(|p| p.utilization), Some(0.1));
        rt.after_turn(Gemini);
        assert_eq!(rt.plan.get(&Gemini).map(|p| p.utilization), Some(0.6));
    }

    #[test]
    fn a_background_codex_reading_counts_at_once() {
        let mut rt = runtime();
        rt.note_plan(Codex, PlanUsage::single("43200m", 0.13, Some(1)));
        assert_eq!(rt.plan_utilization(Codex), None, "expired saved reading is ignored");
        *rt.codex_plan.reading.lock().unwrap() = Some(PlanUsage::single("43200m", 0.05, None));
        assert_eq!(rt.plan_utilization(Codex), Some(0.05));
    }

    #[test]
    fn jitera_codex_models_report_a_jitera_plan_label() {
        let mut rt = runtime();
        assert_eq!(rt.plan_label(Codex), None);
        rt.avail.iter_mut().find(|a| a.provider == Codex).unwrap().models = Some(vec!["jitera".into(), "jitera-small".into()]);
        assert_eq!(rt.plan_label(Codex).as_deref(), Some("jitera"));
    }

    #[test]
    fn uncensored_host_plan_labels_defer_to_credit() {
        use crate::domain::credit::Credit;

        let rt = Runtime::for_tests(vec![
            availability(ProviderId::Oathbreaker, State::Ready),
            availability(ProviderId::NanoGpt, State::Ready),
        ]);
        assert_eq!(rt.plan_label(ProviderId::Oathbreaker).as_deref(), Some("pay per token"));
        assert_eq!(rt.plan_label(ProviderId::NanoGpt).as_deref(), Some("pay per token"));

        rt.note_credit(ProviderId::Oathbreaker, Credit { text: "$14.66 left".into(), spendable: true }, NOW);
        rt.note_credit(ProviderId::NanoGpt, Credit { text: "$129.46 left".into(), spendable: true }, NOW);
        assert_eq!(rt.plan_label(ProviderId::Oathbreaker), None);
        assert_eq!(rt.plan_label(ProviderId::NanoGpt), None);
        assert_eq!(rt.credit_left(ProviderId::Oathbreaker).as_deref(), Some("$14.66 left"));
        assert_eq!(rt.credit_left(ProviderId::NanoGpt).as_deref(), Some("$129.46 left"));
    }

    #[test]
    fn new_readings_are_saved_and_a_restart_loads_them() {
        let dir = std::env::temp_dir().join(format!("jev-plan-rt-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("plan-usage.json");
        let mut rt = runtime();
        rt.plan_path = Some(path.clone());
        rt.note_plan(Claude, PlanUsage::single("five_hour", 0.4, None));
        assert_eq!(crate::infrastructure::plan_store::load(&path).get(&Claude).map(|p| p.utilization), Some(0.4));
        std::fs::remove_file(&path).unwrap();
        rt.note_plan(Claude, PlanUsage::single("five_hour", 0.4, None));
        assert!(!path.exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

#[test]
fn the_newest_codex_reading_counts_and_an_old_one_is_asked_again() {
    use crate::application::provider_registry::plan::codex_reading_choice;
    let min = 60_000;
    let at = |u: f64, ms: u64| Some((PlanUsage::single("five_hour", u, None), ms));
    let (newest, ask) = codex_reading_choice(at(0.2, 100 * min), at(0.3, 98 * min), 101 * min);
    assert_eq!((newest.map(|(p, _)| p.utilization), ask), (Some(0.2), false), "a fetch a minute old beats an older session file");
    let (newest, ask) = codex_reading_choice(at(0.2, 90 * min), at(0.3, 98 * min), 101 * min);
    assert_eq!((newest.map(|(p, _)| p.utilization), ask), (Some(0.3), false), "a session file written since the fetch wins");
    let (newest, ask) = codex_reading_choice(None, at(0.3, 60 * min), 101 * min);
    assert_eq!((newest.map(|(p, _)| p.utilization), ask), (Some(0.3), true), "an hour-old reading still shows, and is asked again");
    assert_eq!(codex_reading_choice(None, None, 101 * min), (None, true));
}

#[test]
fn a_codex_session_file_dated_in_the_future_is_shown_but_does_not_stop_asking() {
    use crate::application::provider_registry::plan::codex_reading_choice;
    let min = 60_000;
    let at = |u: f64, ms: u64| Some((PlanUsage::single("five_hour", u, None), ms));
    let (newest, ask) = codex_reading_choice(None, at(0.3, 200 * min), 101 * min);
    assert_eq!((newest.map(|(p, _)| p.utilization), ask), (Some(0.3), true), "shown, but its age cannot be trusted");
    let (newest, _) = codex_reading_choice(at(0.2, 99 * min), at(0.3, 200 * min), 101 * min);
    assert_eq!(newest.map(|(p, _)| p.utilization), Some(0.2), "a fetch with a real time wins");
    let (newest, ask) = codex_reading_choice(at(0.2, 99 * min), at(0.3, 101 * min + 30_000), 101 * min);
    assert_eq!((newest.map(|(p, at)| (p.utilization, at)), ask), (Some((0.3, 101 * min)), false), "half a minute ahead is a clock that rounds: read as now");
}

#[test]
fn a_fetched_codex_reading_older_than_the_noted_one_does_not_hide_it() {
    let mut rt = runtime();
    *rt.codex_plan.reading.lock().unwrap() = Some(PlanUsage::single("five_hour", 0.05, None));
    rt.codex_plan.answered_ms.store(1_000, std::sync::atomic::Ordering::Relaxed);
    rt.note_plan(Codex, PlanUsage::single("five_hour", 0.4, None));
    rt.codex_noted_ms = 2_000;
    assert_eq!(rt.plan_utilization(Codex), Some(0.4));
    rt.codex_plan.answered_ms.store(3_000, std::sync::atomic::Ordering::Relaxed);
    assert_eq!(rt.plan_utilization(Codex), Some(0.05));
}

#[tokio::test]
async fn refresh_clears_cached_plan_readings_and_persists_empty_store() {
    let dir = std::env::temp_dir().join(format!("jev-plan-refresh-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("plan-usage.json");
    let mut rt = runtime();
    rt.plan_path = Some(path.clone());
    rt.note_plan(Claude, PlanUsage::single("five_hour", 0.4, None));
    *rt.codex_plan.reading.lock().unwrap() = Some(PlanUsage::single("five_hour", 0.3, None));
    rt.codex_plan.answered_ms.store(5_000, std::sync::atomic::Ordering::Relaxed);
    *rt.gemini_plan.reading.lock().unwrap() = Some(PlanUsage::single("seven_day", 0.7, None));
    rt.gemini_third_party_exhausted.store(true, std::sync::atomic::Ordering::Relaxed);
    assert_eq!(crate::infrastructure::plan_store::load(&path).len(), 1);

    rt.refresh().await;

    assert!(rt.plan.is_empty());
    assert!(crate::infrastructure::plan_store::load(&path).is_empty());
    assert_eq!(rt.plan_utilization(Claude), None);
    assert_eq!(rt.plan_utilization(Codex), None);
    assert_eq!(rt.plan_utilization(Gemini), None);
    assert!(!rt.gemini_third_party_exhausted.load(std::sync::atomic::Ordering::Relaxed));
    let _ = std::fs::remove_dir_all(&dir);
}

#[derive(Debug)]
struct GeminiUsageHost {
    gemini_state: std::sync::Mutex<State>,
    gemini_detail: std::sync::Mutex<String>,
    cached: std::sync::Mutex<Option<Vec<Availability>>>,
    fundings: std::sync::Mutex<crate::domain::funding::Fundings>,
    usage_calls: std::sync::Arc<std::sync::atomic::AtomicUsize>,
}

impl GeminiUsageHost {
    fn new(state: State, usage_calls: std::sync::Arc<std::sync::atomic::AtomicUsize>) -> Self {
        Self {
            gemini_state: std::sync::Mutex::new(state),
            gemini_detail: std::sync::Mutex::new(String::new()),
            cached: std::sync::Mutex::new(None),
            fundings: std::sync::Mutex::new(Default::default()),
            usage_calls,
        }
    }
}

impl crate::application::ports::ReadinessHost for GeminiUsageHost {
    fn readiness_key(&self, _provider: ProviderId) -> crate::domain::readiness::ReadinessKey {
        Default::default()
    }
    fn project_key(&self, _provider: ProviderId, _dir: &std::path::Path) -> String {
        String::new()
    }
    fn handshake(&self, _provider: ProviderId, _dir: std::path::PathBuf) -> crate::application::ports::BoxFuture<crate::domain::handshake::Handshake> {
        Box::pin(std::future::ready(crate::domain::handshake::Handshake::unverified("ok")))
    }
    fn load_readiness(&self, _path: &std::path::Path) -> crate::domain::readiness::Readiness {
        Default::default()
    }
    fn save_readiness(&self, _path: &std::path::Path, r: &crate::domain::readiness::Readiness) -> std::io::Result<crate::domain::readiness::Readiness> {
        Ok(r.clone())
    }
}

impl crate::application::ports::ProviderHost for GeminiUsageHost {
    fn probe(&self, provider: ProviderId) -> crate::application::ports::BoxFuture<Availability> {
        let state = if provider == Gemini {
            *self.gemini_state.lock().unwrap()
        } else {
            State::NotInstalled
        };
        let detail = if provider == Gemini {
            self.gemini_detail.lock().unwrap().clone()
        } else {
            String::new()
        };
        Box::pin(std::future::ready(Availability { detail, ..availability(provider, state) }))
    }
    fn load_probe_cache(&self, _path: &std::path::Path, _now_ms: u64, _fp: u64) -> Option<Vec<Availability>> {
        self.cached.lock().unwrap().clone()
    }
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
    fn load_plans(&self, _path: &std::path::Path) -> std::collections::HashMap<ProviderId, PlanUsage> { Default::default() }
    fn save_plans(&self, _path: &std::path::Path, _plans: &std::collections::HashMap<ProviderId, PlanUsage>) {}
    fn plan_is_current(&self, _plan: &PlanUsage, _now_s: u64) -> bool { true }
    fn latest_codex_plan(&self) -> Option<(PlanUsage, u64)> { None }
    fn fetch_gemini_usage(&self) -> crate::application::ports::BoxFuture<Option<(PlanUsage, bool)>> {
        let calls = self.usage_calls.clone();
        Box::pin(async move {
            calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Some((PlanUsage::single("five_hour", 0.25, None), false))
        })
    }
    fn fetch_credit(&self, _provider: ProviderId, _key: String) -> crate::application::ports::BoxFuture<Option<crate::domain::credit::Credit>> {
        Box::pin(std::future::ready(None))
    }
    fn env(&self, _name: &str) -> Option<String> { None }
    fn now_ms(&self) -> u64 { NOW }
    fn state_dir(&self) -> Option<std::path::PathBuf> { None }
    fn fundings(&self) -> crate::domain::funding::Fundings {
        self.fundings.lock().unwrap().clone()
    }
}

#[tokio::test]
async fn gemini_usage_is_never_fetched_unless_gemini_is_ready() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    for state in [State::NotLoggedIn, State::NotInstalled, State::Unknown] {
        let calls = Arc::new(AtomicUsize::new(0));
        let host = Arc::new(GeminiUsageHost::new(state, calls.clone()));
        let mut rt = Runtime::start(host).await;
        rt.refresh_gemini_plan();
        rt.after_turn(Gemini);
        rt.refresh().await;
        tokio::task::yield_now().await;
        assert_eq!(calls.load(Ordering::SeqCst), 0, "state {state:?} must not invoke agy /usage");
    }

    let calls = Arc::new(AtomicUsize::new(0));
    let host = Arc::new(GeminiUsageHost::new(State::NotLoggedIn, calls.clone()));
    let mut rt = Runtime::start(host.clone()).await;
    tokio::task::yield_now().await;
    assert_eq!(calls.load(Ordering::SeqCst), 0);

    *host.gemini_state.lock().unwrap() = State::Ready;
    rt.refresh().await;
    while calls.load(Ordering::SeqCst) == 0 {
        tokio::task::yield_now().await;
    }
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn cached_gemini_hit_does_not_fire_usage_before_live_verification() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use crate::application::provider_registry::ProbeCache;
    use crate::domain::probe_source::ProbeSource;

    let cached_avail = vec![Availability { detail: "agy login".into(), ..availability(Gemini, State::Ready) }];
    let calls = Arc::new(AtomicUsize::new(0));
    let host = Arc::new(GeminiUsageHost::new(State::NotLoggedIn, calls.clone()));
    *host.cached.lock().unwrap() = Some(cached_avail.clone());
    *host.gemini_detail.lock().unwrap() = "agy login".into();

    let cache = Some(ProbeCache { path: std::path::PathBuf::from("/unused"), fingerprint: 1 });
    let (mut rt, src) = Runtime::start_cached(cache, host.clone()).await;
    assert_eq!(src, ProbeSource::Cache);
    tokio::task::yield_now().await;
    assert_eq!(calls.load(Ordering::SeqCst), 0, "stale cached hit must not fire agy -p /usage");

    while rt.late.is_some() {
        rt.absorb_late();
        tokio::task::yield_now().await;
    }
    assert_eq!(calls.load(Ordering::SeqCst), 0, "logged-out live refresh must not fire agy -p /usage");

    let calls_ok = Arc::new(AtomicUsize::new(0));
    let host_ok = Arc::new(GeminiUsageHost::new(State::Ready, calls_ok.clone()));
    *host_ok.cached.lock().unwrap() = Some(cached_avail);
    *host_ok.gemini_detail.lock().unwrap() = "agy login".into();
    let cache_ok = Some(ProbeCache { path: std::path::PathBuf::from("/unused"), fingerprint: 1 });
    let (mut rt_ok, src_ok) = Runtime::start_cached(cache_ok, host_ok).await;
    assert_eq!(src_ok, ProbeSource::Cache);
    tokio::task::yield_now().await;
    assert_eq!(calls_ok.load(Ordering::SeqCst), 0, "must still wait for live confirmation");

    while rt_ok.late.is_some() {
        rt_ok.absorb_late();
        tokio::task::yield_now().await;
    }
    while calls_ok.load(Ordering::SeqCst) == 0 {
        tokio::task::yield_now().await;
    }
    assert_eq!(calls_ok.load(Ordering::SeqCst), 1, "live confirmation triggers agy -p /usage");
}

#[tokio::test]
async fn api_key_only_gemini_does_not_fire_usage() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use crate::domain::funding::{Funding, Fundings};

    let calls = Arc::new(AtomicUsize::new(0));
    let host = Arc::new(GeminiUsageHost::new(State::Ready, calls.clone()));
    *host.gemini_detail.lock().unwrap() = "API key in environment".into();
    *host.fundings.lock().unwrap() = Fundings::default().with(Gemini, Funding::ApiKey);

    let mut rt = Runtime::start(host.clone()).await;
    rt.refresh_gemini_plan();
    rt.after_turn(Gemini);
    rt.refresh().await;
    tokio::task::yield_now().await;
    assert_eq!(calls.load(Ordering::SeqCst), 0, "API-key-only Gemini must not fire agy -p /usage");
}
