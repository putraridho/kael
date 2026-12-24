//! Measured benchmarks order the chain and the route line names them; observed accepted work
//! then reorders equal-tier neighbours and nothing else.

use super::*;
use crate::domain::track_record::{TrackRecord, TrackRecords};

fn good(accepted: u32) -> TrackRecord {
    TrackRecord { verified: 10, accepted, tokens_per_accepted: Some(1_000) }
}

/// Feature chain, everything usable: static first choice is claude-sonnet-5-5 and the next
/// models are of the same tier (see the catalog chains).
fn records_for(first_wins: bool) -> TrackRecords {
    let chain = default_chain(TaskType::Feature, false);
    let mut r = TrackRecords::default();
    for (i, s) in chain.iter().enumerate().filter(|(_, s)| s.tier == chain[0].tier) {
        let accepted = if (i == 0) == first_wins { 10 } else { 3 };
        r.insert(s.provider, s.id, TaskType::Feature, good(accepted));
    }
    r
}

fn decide_with(f: &mut Fixture, records: Option<TrackRecords>) -> Result<RouteDecision, NoRoute> {
    f.records = records;
    f.run(&mut RoutingState::default(), Some(&sig(TaskType::Feature)), NEW_TASK_WORDS)
}

#[test]
fn without_records_the_static_first_choice_stands() {
    let mut f = Fixture::new(&PROVIDERS);
    let base = decide_with(&mut f, None).unwrap();
    assert_eq!(base.spec.id, "claude-sonnet-5-5");
    assert_eq!(decide_with(&mut f, Some(TrackRecords::default())).unwrap().spec.id, base.spec.id);
}

#[test]
fn a_better_record_among_equal_tier_models_wins_and_says_so() {
    let mut f = Fixture::new(&PROVIDERS);
    let chain = default_chain(TaskType::Feature, false);
    let tier = chain[0].tier;
    assert!(chain.iter().filter(|s| s.tier == tier).count() >= 2, "the Feature chain needs two models of its first tier for this test");
    let got = decide_with(&mut f, Some(records_for(false))).unwrap();
    assert_ne!(got.spec.id, chain[0].id, "{}", got.reason);
    assert_eq!(got.spec.tier, tier);
    assert!(got.reason.contains("accepted work"), "{}", got.reason);
    assert!(!got.reason.contains("best measured"), "the user's own evidence decided, not the benchmarks: {}", got.reason);
    assert_eq!(decide_with(&mut f, Some(records_for(true))).unwrap().spec.id, chain[0].id);
}

#[test]
fn a_pin_a_user_chain_and_quota_steering_outrank_the_records() {
    let chain = default_chain(TaskType::Feature, false);
    let records = records_for(false);
    let mut f = Fixture::new(&PROVIDERS);
    f.pin = Pin::Model(Claude, "claude-sonnet-5-5".into());
    assert_eq!(decide_with(&mut f, Some(records.clone())).unwrap().spec.id, "claude-sonnet-5-5");
    let mut f = Fixture::new(&PROVIDERS);
    f.overrides = Overrides::from_raw(vec![("feature".into(), catalog::RawChain::of(&["claude:claude-sonnet-5-5", "codex:gpt-6.1-terra"]))]);
    assert_eq!(decide_with(&mut f, Some(records.clone())).unwrap().spec.id, "claude-sonnet-5-5");
    let mut f = Fixture::new(&PROVIDERS);
    f.plan = Some(0.95);
    let got = decide_with(&mut f, Some(records_for(true))).unwrap();
    assert_ne!(got.spec.provider, Claude, "{}", got.reason);
    let _ = chain;
}

#[test]
fn an_unusable_better_model_is_never_picked() {
    let mut f = Fixture::new(&[Claude]);
    let got = decide_with(&mut f, Some(records_for(false))).unwrap();
    assert_eq!(got.spec.provider, Claude);
}

#[test]
fn security_work_never_follows_the_records() {
    let chain = default_chain(TaskType::Security, true);
    let mut r = TrackRecords::default();
    for (i, s) in chain.iter().enumerate() {
        r.insert(s.provider, s.id, TaskType::Security, good(if i == 0 { 0 } else { 10 }));
    }
    let mut f = Fixture::new(&PROVIDERS);
    f.records = Some(r);
    let with = f.run(&mut RoutingState::default(), Some(&sig(TaskType::Security)), NEW_TASK_WORDS).unwrap();
    f.records = None;
    let without = f.run(&mut RoutingState::default(), Some(&sig(TaskType::Security)), NEW_TASK_WORDS).unwrap();
    assert_eq!(with.spec.id, without.spec.id);
}

#[test]
fn the_route_line_names_the_measured_evidence_behind_a_first_pick() {
    let f = Fixture::new(&PROVIDERS);
    let d = f.run(&mut RoutingState::default(), Some(&sig(TaskType::HardDebug)), NEW_TASK_WORDS).unwrap();
    assert_eq!(d.spec.id, "claude-opus-5-6");
    assert!(d.reason.ends_with("first turn; best measured for hard debug: Terminal-Bench 4.1 73% (Vals AI, Dec 2026)"), "{}", d.reason);
    let docs = f.run(&mut RoutingState::default(), Some(&sig(TaskType::Docs)), NEW_TASK_WORDS).unwrap();
    assert_eq!(docs.spec.id, "claude-sonnet-5-6", "{}", docs.reason);
    assert!(docs.reason.ends_with("best measured for docs: Intelligence Index 59 (Artificial Analysis, Dec 2026)"), "{}", docs.reason);
}

#[test]
fn a_warm_model_kept_by_stickiness_gets_no_evidence_note() {
    let f = Fixture::new(&PROVIDERS);
    let continues = Signals { continues_p: 0.9, ..sig(TaskType::Feature) };
    let d = f.run(&mut on("gpt-6.1-terra"), Some(&continues), 3).unwrap();
    assert_eq!(d.spec.id, "gpt-6.1-terra", "{}", d.reason);
    assert!(!d.reason.contains("measured"), "{}", d.reason);
}
