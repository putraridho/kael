//! OpenCode's Go plan beside the others: it changes nothing for who does not have it, and is the
//! last resort for work that needs a top model.

use std::collections::HashSet;

use super::*;
use crate::domain::track_record::{order_by_evidence, TrackRecord, TrackRecords};
use kael_catalog::domain::model_table::{RawChain, Tier};
use kael_shared::ProviderId::OpenCodeGo;

fn without_go(chain: &[&'static ModelSpec]) -> Vec<&'static ModelSpec> {
    chain.iter().copied().filter(|m| m.provider != OpenCodeGo).collect()
}

/// Records for some models of `task`, Go's too, never enough for one tier to stand in for another.
fn some_records(task: TaskType, seed: u64) -> TrackRecords {
    let mut records = TrackRecords::default();
    for (n, m) in models().iter().enumerate() {
        let draw = (seed + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15).wrapping_add(n as u64).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        let draw = draw ^ (draw >> 29);
        if !draw.is_multiple_of(4) {
            let verified = 3 + (draw >> 8) as u32 % 7;
            let accepted = (draw >> 16) as u32 % (verified + 1);
            records.insert(m.provider, m.id, task, TrackRecord { verified, accepted, tokens_per_accepted: Some(1000 * (1 + (draw >> 24) % 3)) });
        }
    }
    records
}

/// Every model `f` would take for `signals`, in the order it falls back on them.
fn fallbacks(f: &Fixture, signals: &Signals) -> Vec<&'static str> {
    let mut f = Fixture { usable: f.usable.clone(), overrides: Overrides::default(), pin: Pin::Auto, records: f.records.clone(), ..*f };
    let mut tried = HashSet::new();
    let mut order = Vec::new();
    while let Ok(d) = f.run(&mut RoutingState::default(), Some(signals), NEW_TASK_WORDS) {
        order.push(d.spec.id);
        tried.insert((d.spec.provider, d.spec.id.to_string()));
        f.usable = f.usable.without(&tried);
    }
    order
}

#[test]
fn without_a_usable_go_plan_every_order_is_as_if_it_did_not_exist() {
    let everyone = [Claude, DeepSeek, Codex, Gemini, Grok];
    for task in TaskType::ALL {
        for (very_hard, seed) in [false, true].into_iter().flat_map(|v| (0..6).map(move |s| (v, s))) {
            let chain = default_chain(task, very_hard);
            let records = some_records(task, seed);
            let ordered = order_by_evidence(&without_go(&chain), task, &records);
            assert_eq!(without_go(&order_by_evidence(&chain, task, &records)), ordered, "{task} very hard {very_hard} records {seed}");

            let mut f = Fixture::new(&everyone);
            f.records = Some(records);
            let signals = Signals { very_hard_p: if very_hard { 0.95 } else { 0.0 }, ..sig(task) };
            let expected: Vec<&str> = ordered.iter().filter(|m| f.usable.contains(m)).map(|m| m.id).collect();
            assert_eq!(fallbacks(&f, &signals), expected, "{task} very hard {very_hard} records {seed}");
        }
    }
}

#[test]
fn its_own_record_moves_a_go_model_among_its_equals() {
    let chain = default_chain(TaskType::Feature, false);
    let go = chain.iter().position(|m| m.provider == OpenCodeGo).unwrap();
    let before = chain[..go].iter().find(|m| m.tier == chain[go].tier).unwrap();
    let record = |accepted| TrackRecord { verified: 20, accepted, tokens_per_accepted: Some(1000) };
    let order = |go_accepted, other_accepted| {
        let mut records = TrackRecords::default();
        records.insert(OpenCodeGo, chain[go].id, TaskType::Feature, record(go_accepted));
        records.insert(before.provider, before.id, TaskType::Feature, record(other_accepted));
        let ordered = order_by_evidence(&chain, TaskType::Feature, &records);
        let at = |id: &str| ordered.iter().position(|m| m.id == id).unwrap();
        at(chain[go].id).cmp(&at(before.id))
    };
    assert_eq!((order(20, 3), order(3, 20)), (std::cmp::Ordering::Less, std::cmp::Ordering::Greater));
    let light = default_chain(TaskType::Explain, false);
    let at = light.iter().position(|m| m.provider == OpenCodeGo && m.tier == Tier::Light).unwrap();
    let mut records = TrackRecords::default();
    records.insert(OpenCodeGo, light[at].id, TaskType::Explain, record(20));
    assert_eq!(order_by_evidence(&light, TaskType::Explain, &records)[at], light[at], "a record alone moves nothing");
}

#[test]
fn work_for_a_top_model_reaches_go_last_and_security_work_never_does() {
    for task in [TaskType::Review, TaskType::HardDebug] {
        let alone = Fixture::new(&[OpenCodeGo]).run(&mut RoutingState::default(), Some(&sig(task)), NEW_TASK_WORDS).unwrap();
        assert_eq!((alone.spec.provider, alone.spec.tier), (OpenCodeGo, Tier::Everyday), "{task}");
        assert!(alone.dropped_tier && alone.reason.contains("no top model can take it now"), "{}", alone.reason);
        let order = fallbacks(&Fixture::new(&[OpenCodeGo, Claude, Codex, Grok]), &sig(task));
        let first = order.iter().position(|id| models().iter().any(|m| m.id == *id && m.provider == OpenCodeGo)).unwrap();
        assert!(order[..first].iter().all(|id| models().iter().any(|m| m.id == *id && m.tier == Tier::Top)) && first > 2, "{order:?}");
    }
    let security = Fixture::new(&[OpenCodeGo]).run(&mut RoutingState::default(), Some(&sig(TaskType::Security)), NEW_TASK_WORDS);
    assert_eq!(security.unwrap_err(), NoRoute::NothingUsable { task: TaskType::Security });
    let mut own = Fixture::new(&[OpenCodeGo]);
    own.overrides = Overrides::from_raw(vec![("review".into(), RawChain::of(&["claude:claude-opus-5-6"]))]);
    assert!(own.run(&mut RoutingState::default(), Some(&sig(TaskType::Review)), NEW_TASK_WORDS).is_err(), "a chain the person wrote is theirs");
}

#[test]
fn a_nearly_used_up_plan_still_takes_the_hardest_work_before_go_does() {
    let mut f = Fixture::new(&[Claude, OpenCodeGo]);
    f.plan = Some(0.95);
    let mut very_hard = sig(TaskType::Feature);
    very_hard.very_hard_p = 0.95;
    for signals in [sig(TaskType::Review), sig(TaskType::HardDebug), very_hard] {
        let d = f.run(&mut RoutingState::default(), Some(&signals), NEW_TASK_WORDS).unwrap();
        assert_eq!(d.spec.provider, Claude, "{}", d.reason);
    }
    assert_eq!(f.run(&mut RoutingState::default(), Some(&sig(TaskType::Feature)), NEW_TASK_WORDS).unwrap().spec.provider, OpenCodeGo);
}

#[test]
fn go_hands_the_hardest_work_back_as_soon_as_a_top_model_can_take_it() {
    let mut on_go = RoutingState { current: Some((OpenCodeGo, "glm-5.4".into())), ..RoutingState::default() };
    let d = Fixture::new(&[OpenCodeGo, Claude]).run(&mut on_go, Some(&sig(TaskType::Review)), 3).unwrap();
    assert_eq!((d.spec.provider, d.spec.tier), (Claude, Tier::Top), "{}", d.reason);
}

#[test]
fn a_plan_without_a_top_model_hands_a_setback_to_the_best_top_model() {
    let go = OpenCodeGo;
    let on_go = || RoutingState { current: Some((go, "glm-5.4".into())), ..RoutingState::default() };
    let mut f = Fixture::new(&[go, Claude]);
    f.setback = Some(Setback::FailedCheck);
    let d = f.run(&mut on_go(), Some(&sig(TaskType::Feature)), 3).unwrap();
    assert_eq!((d.spec.provider, d.spec.tier, d.adjustment), (Claude, catalog::Tier::Top, Adjustment::MovedUp), "{}", d.reason);
    let mut f = Fixture::new(&[go]);
    f.setback = Some(Setback::FailedCheck);
    assert_eq!(f.run(&mut on_go(), Some(&sig(TaskType::Feature)), 3).unwrap().spec.provider, go, "with nobody stronger it goes on");
}
