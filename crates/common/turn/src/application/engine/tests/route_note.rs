//! The route record a turn's report carries: the rule, what shaped the chain and the quota
//! the decision was made against.

use super::*;
use kael_backend::PlanUsage;

/// A reset far enough ahead that the reading is current whatever the host's clock says.
const LATER_S: u64 = 4_000_000_000;

#[tokio::test]
async fn each_turn_records_the_rule_that_picked_its_model_and_the_judgment_it_trusted() {
    let ready = [Claude, Codex];
    let mut r = rig(&ready);
    let first = r.turn("add a retry to the client", want(TaskType::Feature)).await;
    let route = first.route.expect("a started turn records its route");
    assert_eq!((route.rule.as_str(), route.task.as_str(), route.confidence), ("first_turn", "feature", Some(90)));
    assert!(route.shaped_by.is_empty(), "{:?}", route.shaped_by);
    let second = r.turn("and a test for it", want(TaskType::Feature)).await;
    assert_eq!(second.route.unwrap().rule, "warm_session", "the same work stays on the warm model");
}

#[tokio::test]
async fn the_quota_seen_at_decision_time_is_recorded_and_a_steer_off_says_so() {
    let ready = [Claude, Codex];
    let mut r = rig(&ready);
    let best = first_choice(TaskType::Feature, &ready);
    let other = if best == Claude { Codex } else { Claude };
    r.engine.runtime.note_plan(best, PlanUsage::single("five_hour", 0.95, Some(LATER_S)));
    r.engine.runtime.note_plan(other, PlanUsage::single("five_hour", 0.2, None));
    let report = r.turn("add a retry to the client", want(TaskType::Feature)).await;
    assert_eq!(report.provider, Some(other), "a plan at 95% is steered off");
    let route = report.route.unwrap();
    assert_eq!(route.rule, "first_turn");
    assert_eq!(route.shaped_by, vec!["steered_off".to_string()]);
    let seen = |p: ProviderId| route.quota.iter().find(|q| q.provider == p.as_str()).cloned().unwrap_or_else(|| panic!("{p} missing: {:?}", route.quota));
    assert_eq!((seen(best).window.as_deref(), seen(best).used_pct, seen(best).resets_at_s), (Some("five_hour"), Some(95), Some(LATER_S)));
    assert_eq!((seen(other).used_pct, seen(other).resets_at_s), (Some(20), None));
}

#[tokio::test]
async fn a_failover_records_the_attempt_that_answered_with_the_limit_it_left_behind() {
    let ready = [Claude, Codex];
    let mut r = rig(&ready);
    let a = first_choice(TaskType::Feature, &ready);
    r.script(a, QUOTA);
    let report = r.turn("add a retry to the client", want(TaskType::Feature)).await;
    assert_eq!(report.status, TurnStatus::Answered);
    let route = report.route.unwrap();
    assert!(route.shaped_by.contains(&"failover".to_string()), "{:?}", route.shaped_by);
    let limited = route.quota.iter().find(|q| q.provider == a.as_str()).unwrap_or_else(|| panic!("{:?}", route.quota));
    assert!(limited.cooldown_s.is_some_and(|s| s > 0), "the provider that hit its limit is cooling down: {limited:?}");
}

#[tokio::test]
async fn a_turn_that_started_no_model_records_no_route() {
    let mut r = rig(&[]);
    let report = r.turn("add a retry to the client", want(TaskType::Feature)).await;
    assert_eq!((report.status, report.route), (TurnStatus::NoRoute, None));
}
