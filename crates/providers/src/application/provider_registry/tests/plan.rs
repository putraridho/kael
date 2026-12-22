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
