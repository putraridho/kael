//! The routing trial: the draw at a session's first turn, and the facts each turn records.

use super::*;
use super::quality::FakeChecks;
use kael_orchestration::application::ports::CheckRun;
use kael_shared::domain::trial::{Arm, Judge, Override, TrialFacts};
use crate::domain::trial::CHECK_FILE;
use crate::domain::verify_mode::VerifyMode;

/// A coin that gives `draws` in turn, then repeats the last one.
fn coin(draws: &[u64]) -> crate::application::engine::Coin {
    let draws = Arc::new(Mutex::new(draws.to_vec()));
    Box::new(move || {
        let mut d = draws.lock().unwrap();
        if d.len() > 1 { d.remove(0) } else { d[0] }
    })
}

fn trial_rig(ready: &[ProviderId], control: Pin, draws: &[u64]) -> Rig {
    let mut r = rig(ready);
    r.engine = r.engine.with_trial(Some(control)).with_trial_coin(coin(draws));
    r
}

fn sonnet() -> Pin {
    Pin::parse("sonnet").unwrap()
}

#[tokio::test]
async fn outside_a_trial_a_turn_still_records_its_judge_switch_and_override() {
    let mut r = rig(&[Claude, Codex]);
    r.turn("add a retry", want(TaskType::Feature)).await;
    let first = r.engine.last_trial_facts();
    assert_eq!(first, TrialFacts { judge: Some(Judge::Jev), ..TrialFacts::default() });

    r.engine.set_pin(Pin::Provider(Codex));
    let report = r.engine.run_judged("and a test", Judged::Providers(None), &mut r.ui).await;
    assert_eq!(report.provider, Some(Codex));
    let second = r.engine.last_trial_facts();
    assert_eq!((second.arm, second.judge, second.overridden), (Arm::Off, Some(Judge::Local), Some(Override::Command)));
    assert_eq!(second.switched_provider, report.provider != r.started().first().map(|s| s.provider), "{:?}", r.started());
    assert_eq!(r.engine.trial_arm(), None);
}

#[tokio::test]
async fn the_control_side_pins_the_usual_model_for_the_whole_session() {
    let mut r = trial_rig(&[Claude, Codex], Pin::Provider(Codex), &[0, 5150]);
    r.engine.set_pin(Pin::Provider(Claude));
    let report = r.turn("add a retry", want(TaskType::Feature)).await;
    assert_eq!(report.provider, Some(Codex), "the draw replaces a pin set before it: {}", report.message);
    assert_eq!(*r.engine.pin(), Pin::Provider(Codex));
    let facts = r.engine.last_trial_facts();
    assert_eq!((facts.arm, facts.session, facts.overridden, facts.measured), (Arm::Control, 5150, None, Some(false)));
    assert_eq!(r.engine.trial_arm(), Some(Arm::Control));
    assert_eq!(r.turn("and a test", want(TaskType::Feature)).await.provider, Some(Codex));
    assert_eq!(r.engine.last_trial_facts().session, 5150, "one session, one number");
    assert!(!r.engine.last_trial_facts().switched_provider);
}

#[tokio::test]
async fn the_treatment_side_routes_automatically() {
    let mut r = trial_rig(&[Claude, Codex], sonnet(), &[1, 9]);
    r.engine.set_pin(sonnet());
    r.turn("add a retry", want(TaskType::Feature)).await;
    assert_eq!(*r.engine.pin(), Pin::Auto);
    let facts = r.engine.last_trial_facts();
    assert_eq!((facts.arm, facts.session, facts.judge, facts.overridden), (Arm::Treatment, 9, Some(Judge::Jev), None));
}

#[tokio::test]
async fn a_model_chosen_after_the_draw_is_an_override_and_the_same_pin_again_is_not() {
    let mut r = trial_rig(&[Claude, Codex], Pin::Provider(Codex), &[0, 3]);
    r.turn("add a retry", want(TaskType::Feature)).await;
    r.engine.set_pin(Pin::Provider(Codex));
    r.turn("and a test", want(TaskType::Feature)).await;
    assert_eq!(r.engine.last_trial_facts().overridden, None, "choosing the drawn model again changes nothing");
    r.engine.set_pin(Pin::Auto);
    r.turn("and docs", want(TaskType::Feature)).await;
    assert_eq!(r.engine.last_trial_facts().overridden, Some(Override::Command), "leaving the control model is an override");
    r.engine.set_pin(Pin::Provider(Codex));
    r.turn("and more", want(TaskType::Feature)).await;
    assert_eq!(r.engine.last_trial_facts().overridden, Some(Override::Command), "an override stays one for the session");
    assert_eq!(r.engine.last_trial_facts().arm, Arm::Control, "the side never changes within a session");
}

#[tokio::test]
async fn a_route_asked_for_in_the_message_is_an_override() {
    let mut r = trial_rig(&[Claude, Codex], sonnet(), &[1, 4]);
    r.engine.read_prompt_route("use codex for this");
    let report = r.turn("use codex for this", want(TaskType::Feature)).await;
    assert_eq!(report.provider, Some(Codex));
    assert_eq!(r.engine.last_trial_facts().overridden, Some(Override::Message));
    r.engine.read_prompt_route("don't use codex");
    r.turn("don't use codex", want(TaskType::Feature)).await;
    assert_eq!(r.engine.last_trial_facts().overridden, Some(Override::Message));
    assert!(r.engine.last_trial_facts().switched_provider, "codex answered before, claude now");
    r.engine.read_prompt_route("add a retry");
    r.turn("add a retry", want(TaskType::Feature)).await;
    assert_eq!(r.engine.last_trial_facts().overridden, None, "a one-turn ask ends with its turn");
}

#[tokio::test]
async fn a_new_session_draws_again_and_forgets_the_last_provider() {
    let mut r = trial_rig(&[Claude, Codex], Pin::Provider(Codex), &[0, 11, 1, 12]);
    r.turn("add a retry", want(TaskType::Feature)).await;
    assert_eq!(r.engine.last_trial_facts().arm, Arm::Control);
    r.engine.new_session();
    assert_eq!(r.engine.trial_arm(), None);
    r.turn("explain the build", want(TaskType::Feature)).await;
    let facts = r.engine.last_trial_facts();
    assert_eq!((facts.arm, facts.session), (Arm::Treatment, 12));
    assert!(!facts.switched_provider, "the first turn of a session switches from nothing");
    assert_eq!(*r.engine.pin(), Pin::Auto);
}

#[tokio::test]
async fn a_team_pin_does_not_move_a_drawn_side() {
    let mut r = trial_rig(&[Claude, Codex], Pin::Provider(Codex), &[0, 2]);
    r.turn("add a retry", want(TaskType::Feature)).await;
    r.engine.set_team_pin(Pin::Provider(Claude));
    assert_eq!(*r.engine.pin(), Pin::Provider(Codex));
    assert_eq!(r.turn("and a test", want(TaskType::Feature)).await.provider, Some(Codex));
    assert_eq!(r.engine.last_trial_facts().overridden, None);
}

#[tokio::test]
async fn a_turn_that_fails_over_counts_no_switch_until_another_provider_answers_a_later_turn() {
    let ready = [Claude, Codex];
    let mut r = trial_rig(&ready, sonnet(), &[1, 8]);
    r.turn("add a retry", want(TaskType::Feature)).await;
    let first = r.started()[0].provider;
    r.script(first, QUOTA);
    let report = r.turn("and a test", want(TaskType::Feature)).await;
    assert_eq!(report.status, TurnStatus::Answered, "{}", report.message);
    assert_ne!(report.provider, Some(first));
    assert!(r.engine.last_trial_facts().switched_provider, "a different provider answered this turn");
    r.script(first, QUOTA);
    r.turn("and docs", want(TaskType::Feature)).await;
    assert!(!r.engine.last_trial_facts().switched_provider, "the same provider answered again");
}

#[tokio::test]
async fn a_turn_with_no_answer_switches_nothing() {
    let mut r = trial_rig(&[Claude], sonnet(), &[1, 8]);
    r.turn("add a retry", want(TaskType::Feature)).await;
    r.script(Claude, QUOTA);
    let report = r.turn("and a test", want(TaskType::Feature)).await;
    assert_ne!(report.status, TurnStatus::Answered);
    assert!(!r.engine.last_trial_facts().switched_provider);
}

#[tokio::test]
async fn a_repository_with_a_trial_check_is_measured_by_it_even_with_verify_off() {
    let repo = Repo::new("trial-check", true);
    std::fs::create_dir_all(repo.0.join(".kael")).unwrap();
    std::fs::write(repo.0.join(CHECK_FILE), "# the trial's check\nmake trial-check\n").unwrap();
    let checks = FakeChecks::new(vec![CheckRun::Passed], None);
    let mut r = rig_in(repo.0.clone(), &states_for(&[Claude]), "echo more >> a.txt; printf 'FIN:edited\\n'");
    r.engine = r.engine.with_track_changes(true).with_verify(VerifyMode::Off, Some(checks.clone()), Some(checks.clone()))
        .with_trial(Some(sonnet())).with_trial_coin(coin(&[0, 6]));
    let report = r.turn("edit a", want(TaskType::Feature)).await;
    assert_eq!(checks.ran(), ["make trial-check"]);
    assert_eq!(report.verification.as_ref().and_then(crate::domain::verification::Verification::verdict), Some(kael_shared::domain::audit::Verdict::Passed));
    assert_eq!(r.engine.last_trial_facts().measured, Some(true));
}

#[tokio::test]
async fn without_a_trial_the_check_file_is_ignored() {
    let repo = Repo::new("trial-check-off", true);
    std::fs::create_dir_all(repo.0.join(".kael")).unwrap();
    std::fs::write(repo.0.join(CHECK_FILE), "make trial-check\n").unwrap();
    let checks = FakeChecks::new(vec![CheckRun::Passed], None);
    let mut r = rig_in(repo.0.clone(), &states_for(&[Claude]), "echo more >> a.txt; printf 'FIN:edited\\n'");
    r.engine = r.engine.with_track_changes(true).with_verify(VerifyMode::Off, Some(checks.clone()), Some(checks.clone()));
    r.turn("edit a", want(TaskType::Feature)).await;
    assert!(checks.ran().is_empty());
    assert_eq!(r.engine.last_trial_facts().measured, None);
}

#[tokio::test]
async fn the_turn_log_rows_carry_the_side_the_judge_and_an_override() {
    let path = std::env::temp_dir().join(format!("jev-turn-trial-{}.jsonl", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let mut r = trial_rig(&[Claude, Codex], Pin::Provider(Codex), &[0, 77]);
    r.engine = r.engine.with_turn_log(Some(path.to_string_lossy().into_owned())).with_surface(kael_shared::domain::audit::Surface::Acp);
    r.turn("add a retry", want(TaskType::Feature)).await;
    r.engine.read_prompt_route("use claude");
    r.engine.run_judged("use claude", Judged::Providers(None), &mut r.ui).await;
    let rows: Vec<Value> = std::fs::read_to_string(&path).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    let _ = std::fs::remove_file(&path);
    assert_eq!(rows.len(), 2);
    for row in &rows {
        assert_eq!((row["surface"].clone(), row["arm"].clone(), row["trial_session"].clone()), (json!("acp"), json!("control"), json!(77)));
    }
    assert_eq!((rows[0]["judge"].clone(), rows[0].get("override")), (json!("jev"), None));
    assert_eq!((rows[1]["judge"].clone(), rows[1]["override"].clone()), (json!("local"), json!("message")));
}

#[tokio::test]
async fn outside_a_trial_the_turn_log_gains_only_the_judge() {
    let path = std::env::temp_dir().join(format!("jev-turn-notrial-{}.jsonl", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let mut r = rig(&[Claude]);
    r.engine = r.engine.with_turn_log(Some(path.to_string_lossy().into_owned()));
    r.turn("add a retry", want(TaskType::Feature)).await;
    let row: Value = serde_json::from_str(std::fs::read_to_string(&path).unwrap().lines().next().unwrap()).unwrap();
    let _ = std::fs::remove_file(&path);
    for absent in ["surface", "arm", "trial_session", "override"] {
        assert!(row.get(absent).is_none(), "{absent} in {row}");
    }
    assert_eq!(row["judge"], "jev");
}

#[test]
fn a_fresh_draw_is_not_a_fixed_number() {
    let draws: std::collections::HashSet<u64> = (0..64).map(|_| crate::application::engine::fresh_draw()).collect();
    assert!(draws.len() > 60, "{draws:?}");
    let ones = (0..2000).filter(|_| crate::application::engine::fresh_draw() & 1 == 1).count();
    assert!((800..1200).contains(&ones), "a fair coin: {ones} of 2000");
}
