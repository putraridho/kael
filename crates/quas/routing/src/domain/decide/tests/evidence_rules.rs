//! The rules that read evidence instead of the task label alone: an upgrade that waits on a
//! large warm cache, work a model has earned, and moving up after work that did not hold up.

use super::*;
use crate::domain::track_record::{TrackRecord, TrackRecords};

const SONNET: &str = "claude-sonnet-5-5";
const OPUS: &str = "claude-opus-5-6";
const BIG_CACHE: u64 = 150_000;

/// A session on Sonnet whose cache holds `tokens`.
fn warm_sonnet(tokens: u64) -> RoutingState {
    let mut st = on(SONNET);
    st.warm = Some(warm_of(Claude, SONNET, tokens));
    st
}

fn hard(f: &Fixture, st: &mut RoutingState, signals: &Signals) -> RouteDecision {
    f.run(st, Some(signals), 3).unwrap()
}

#[test]
fn an_upgrade_waits_on_a_large_warm_cache_and_says_how_it_ends() {
    let f = Fixture::new(&[Claude]);
    for words in [3, NEW_TASK_WORDS] {
        let d = f.run(&mut warm_sonnet(BIG_CACHE), Some(&sig(TaskType::HardDebug)), words).unwrap();
        assert_eq!((d.spec.id, d.adjustment), (SONNET, Adjustment::UpgradeWaiting), "{}", d.reason);
        assert!(d.reason.contains("full effort") && d.reason.contains("moves up if the check fails"), "{}", d.reason);
        assert!(d.dropped_tier);
    }
}

#[test]
fn the_upgrade_is_immediate_when_little_is_cached_the_cache_is_cold_or_waiting_is_off() {
    let mut f = Fixture::new(&[Claude]);
    let debug = sig(TaskType::HardDebug);
    let small = hard(&f, &mut warm_sonnet(stickiness::UPGRADE_WAITS_FROM_TOKENS - 1), &debug);
    assert_eq!((small.spec.id, small.adjustment), (OPUS, Adjustment::None), "{}", small.reason);
    assert_eq!(hard(&f, &mut on(SONNET), &debug).spec.id, OPUS, "no cache known");
    f.now_ms = 60 * 60 * 1000;
    assert_eq!(hard(&f, &mut warm_sonnet(BIG_CACHE), &debug).spec.id, OPUS, "the cache has expired");
    f.now_ms = 0;
    f.defer_upgrades = false;
    assert_eq!(hard(&f, &mut warm_sonnet(BIG_CACHE), &debug).spec.id, OPUS, "switched off");
}

#[test]
fn security_very_hard_work_local_rules_and_a_light_model_never_wait() {
    let f = Fixture::new(&[Claude]);
    let security = hard(&f, &mut warm_sonnet(BIG_CACHE), &sig(TaskType::Security));
    assert_eq!(security.spec.tier, catalog::Tier::Top, "{}", security.reason);
    let mut keyword = sig(TaskType::Feature);
    keyword.security_keywords = Security::Strong;
    assert_eq!(hard(&f, &mut warm_sonnet(BIG_CACHE), &keyword).spec.tier, catalog::Tier::Top);
    let mut very_hard = sig(TaskType::HardDebug);
    very_hard.very_hard_p = 0.95;
    assert_eq!(hard(&f, &mut warm_sonnet(BIG_CACHE), &very_hard).spec.tier, catalog::Tier::Top);
    let mut local = sig(TaskType::HardDebug);
    local.source = SignalSource::LocalRules;
    assert_eq!(hard(&f, &mut warm_sonnet(BIG_CACHE), &local).spec.id, OPUS, "no correction can be seen without Jev");
    let mut st = on("claude-haiku-5-5");
    st.warm = Some(warm_of(Claude, "claude-haiku-5-5", BIG_CACHE));
    assert_eq!(hard(&f, &mut st, &sig(TaskType::HardDebug)).spec.id, OPUS);
}

#[test]
fn evidence_against_the_current_model_ends_the_wait() {
    let mut f = Fixture::new(&[Claude]);
    let mut corrected = sig(TaskType::HardDebug);
    corrected.correction_p = Some(0.8);
    assert_eq!(hard(&f, &mut warm_sonnet(BIG_CACHE), &corrected).spec.id, OPUS);
    f.setback = Some(Setback::FailedCheck);
    assert_eq!(hard(&f, &mut warm_sonnet(BIG_CACHE), &sig(TaskType::HardDebug)).spec.id, OPUS);
}

#[test]
fn a_turn_that_would_stay_moves_up_one_tier_after_a_setback() {
    let mut f = Fixture::new(&[Claude]);
    let feature = sig(TaskType::Feature);
    assert_eq!(hard(&f, &mut on(SONNET), &feature).spec.id, SONNET, "nothing against it: it stays");
    for (setback, words) in [(Setback::FailedCheck, "a failed check"), (Setback::Reverted, "an undone change")] {
        f.setback = Some(setback);
        let mut st = on(SONNET);
        let d = hard(&f, &mut st, &feature);
        assert_eq!((d.spec.id, d.adjustment), (OPUS, Adjustment::MovedUp), "{}", d.reason);
        assert!(d.reason.contains(&format!("moved up from {SONNET} after {words}")), "{}", d.reason);
        assert_eq!(st.held, 0);
    }
    let from_light = hard(&f, &mut on("claude-haiku-5-5"), &sig(TaskType::SimpleEdit));
    assert_eq!(from_light.spec.tier, catalog::Tier::Everyday, "one tier, not two: {}", from_light.reason);
    let top = hard(&f, &mut on(OPUS), &sig(TaskType::HardDebug));
    assert_eq!((top.spec.id, top.adjustment), (OPUS, Adjustment::None), "nothing above the top model");
}

#[test]
fn a_likely_correction_moves_up_too_and_a_mild_one_does_not() {
    let f = Fixture::new(&[Claude]);
    let mut feature = sig(TaskType::Feature);
    feature.correction_p = Some(0.8);
    let d = hard(&f, &mut on(SONNET), &feature);
    assert_eq!(d.spec.id, OPUS, "{}", d.reason);
    assert!(d.reason.contains("after a likely correction"), "{}", d.reason);
    feature.correction_p = Some(0.4);
    assert_eq!(hard(&f, &mut on(SONNET), &feature).spec.id, SONNET);
}

#[test]
fn moving_up_never_leaves_what_is_usable_or_the_users_own_chain() {
    let mut f = Fixture::new(&[Claude]);
    f.setback = Some(Setback::FailedCheck);
    f.usable = Usable::new([(Claude, SONNET)]);
    assert_eq!(hard(&f, &mut on(SONNET), &sig(TaskType::Feature)).spec.id, SONNET);
    let mut f = Fixture::new(&[Claude]);
    f.setback = Some(Setback::FailedCheck);
    f.overrides = Overrides::from_raw(vec![("feature".into(), catalog::RawChain::of(&["claude:claude-sonnet-5-5"]))]);
    assert_eq!(hard(&f, &mut on(SONNET), &sig(TaskType::Feature)).spec.id, SONNET);
    let mut f = Fixture::new(&[Claude]);
    f.setback = Some(Setback::FailedCheck);
    f.pin = Pin::Model(Claude, SONNET.into());
    assert_eq!(hard(&f, &mut on(SONNET), &sig(TaskType::Feature)).spec.id, SONNET, "a pin is never overridden");
}

fn debug_records(sonnet: (u32, u32), opus: (u32, u32)) -> TrackRecords {
    let mut r = TrackRecords::default();
    for (id, (accepted, verified)) in [(SONNET, sonnet), (OPUS, opus)] {
        r.insert(Claude, id, TaskType::HardDebug, TrackRecord { verified, accepted, tokens_per_accepted: Some(1_000) });
    }
    r
}

#[test]
fn a_model_that_has_earned_the_work_keeps_it_and_starts_on_it() {
    let mut f = Fixture::new(&[Claude]);
    f.records = Some(debug_records((9, 10), (9, 10)));
    let debug = sig(TaskType::HardDebug);
    let kept = hard(&f, &mut on(SONNET), &debug);
    assert_eq!((kept.spec.id, kept.adjustment, kept.dropped_tier), (SONNET, Adjustment::None, false), "{}", kept.reason);
    assert!(kept.reason.contains("as well as claude-opus-5-6 so far (9/10 accepted against 9/10)"), "{}", kept.reason);
    let first = f.run(&mut RoutingState::default(), Some(&debug), NEW_TASK_WORDS).unwrap();
    assert_eq!(first.spec.id, SONNET, "{}", first.reason);
    assert!(first.reason.contains("first turn") && first.reason.contains("as well as"), "{}", first.reason);
    assert_eq!(hard(&f, &mut on(SONNET), &sig(TaskType::Review)).spec.tier, catalog::Tier::Top, "earned for one kind of work only");
}

#[test]
fn work_is_not_earned_on_a_thin_or_worse_record_or_against_evidence() {
    let mut f = Fixture::new(&[Claude]);
    let debug = sig(TaskType::HardDebug);
    for records in [debug_records((9, 9), (9, 10)), debug_records((5, 10), (10, 10)), debug_records((10, 10), (4, 4))] {
        f.records = Some(records);
        assert_eq!(hard(&f, &mut on(SONNET), &debug).spec.id, OPUS);
        assert_eq!(f.run(&mut RoutingState::default(), Some(&debug), NEW_TASK_WORDS).unwrap().spec.id, OPUS);
    }
    f.records = Some(debug_records((9, 10), (9, 10)));
    f.setback = Some(Setback::FailedCheck);
    assert_eq!(hard(&f, &mut on(SONNET), &debug).spec.id, OPUS, "a failed check outranks the record");
    f.setback = None;
    f.overrides = Overrides::from_raw(vec![("hard_debug".into(), catalog::RawChain::of(&["claude:claude-opus-5-6"]))]);
    assert_eq!(hard(&f, &mut on(SONNET), &debug).spec.id, OPUS, "the user's own chain is not second-guessed");
}

#[test]
fn spare_quota_can_raise_everyday_work_but_not_a_pin_chain_or_light_task() {
    let mut f = Fixture::new(&[Claude]);
    f.spare_plan = Some(Claude);
    let feature = sig(TaskType::Feature);
    let d = f.run(&mut RoutingState::default(), Some(&feature), NEW_TASK_WORDS).unwrap();
    assert_eq!(d.spec.id, OPUS, "{}", d.reason);
    assert!(d.reason.contains("spare claude plan allowance"));
    let d = f.run(&mut RoutingState::default(), Some(&sig(TaskType::SimpleEdit)), NEW_TASK_WORDS).unwrap();
    assert_ne!(d.spec.tier, catalog::Tier::Top, "a simple edit is not boosted: {}", d.reason);
    assert!(!d.reason.contains("spare"));
    f.pin = Pin::Model(Claude, SONNET.into());
    assert_eq!(hard(&f, &mut on(SONNET), &feature).spec.id, SONNET);
    f.pin = Pin::Auto;
    f.overrides = Overrides::from_raw(vec![("feature".into(), catalog::RawChain::of(&["claude:claude-sonnet-5-5"]))]);
    assert_eq!(hard(&f, &mut on(SONNET), &feature).spec.id, SONNET);
}

#[test]
fn measured_cache_economics_control_the_hold_and_a_cold_cache_buys_none() {
    let mut f = Fixture::new(&[Claude]);
    let mut st = on(OPUS);
    st.warm = Some(warm_of(Claude, OPUS, BIG_CACHE));
    let feature = sig(TaskType::Feature);
    let after = crate::domain::switch_cost::downgrade_after(st.warm.as_ref(), catalog::find(Claude, OPUS).unwrap(), catalog::find(Claude, SONNET).unwrap(), 0);
    for _ in 1..after { assert_eq!(hard(&f, &mut st, &feature).spec.id, OPUS); }
    assert_eq!(hard(&f, &mut st, &feature).spec.id, SONNET);
    st = on(OPUS);
    st.warm = Some(warm_of(Claude, OPUS, BIG_CACHE));
    f.now_ms = 3_600_000;
    assert_eq!(hard(&f, &mut st, &feature).spec.id, SONNET);
}

#[test]
fn every_routed_opus_to_sonnet_pair_uses_the_measured_hold() {
    let spec = |id: &str| catalog::find(Claude, id).unwrap();
    let hold = |from: &str, to: &str| crate::domain::switch_cost::downgrade_after(Some(&warm_of(Claude, from, BIG_CACHE)), spec(from), spec(to), 0);
    let measured = hold(OPUS, SONNET);
    for (from, to) in [(OPUS, "claude-sonnet-5-6"), ("claude-opus-5-6", SONNET), ("claude-opus-5-6", "claude-sonnet-5-6")] {
        assert_eq!(hold(from, to), measured, "{from} to {to}");
    }
    assert_ne!(measured, hold(OPUS, "claude-haiku-5-5"), "a pair nobody measured keeps the prior");
}

#[test]
fn a_plan_without_a_top_model_hands_a_setback_to_the_best_top_model() {
    let go = kael_shared::ProviderId::OpenCodeGo;
    let on_go = || RoutingState { current: Some((go, "glm-5.4".into())), ..RoutingState::default() };
    let mut f = Fixture::new(&[go, Claude]);
    f.setback = Some(Setback::FailedCheck);
    let d = hard(&f, &mut on_go(), &sig(TaskType::Feature));
    assert_eq!((d.spec.provider, d.spec.tier, d.adjustment), (Claude, catalog::Tier::Top, Adjustment::MovedUp), "{}", d.reason);
    let mut f = Fixture::new(&[go]);
    f.setback = Some(Setback::FailedCheck);
    assert_eq!(hard(&f, &mut on_go(), &sig(TaskType::Feature)).spec.provider, go, "with nobody stronger it goes on");
}
