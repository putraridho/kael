//! The rule a decision names: the same branch the `[route]` line describes in words. Every
//! decision the fixture makes in any test is checked against its words
//! ([`assert_named_as_said`]); the tests here reach the rules the others do not.

use super::*;

/// What the reason says when `rule` picked the model.
fn words_of(rule: Rule) -> &'static str {
    match rule {
        Rule::FirstTurn => "first turn",
        Rule::CurrentUnavailable => "cannot serve this turn any more",
        Rule::Earned => "work as well as",
        Rule::WarmSession => "warm session",
        Rule::NotConfident => "not confident enough to switch",
        Rule::WarmCache => "cache is warm and no stronger model",
        Rule::QualityFloor => "to meet the task quality floor",
        Rule::Switched => "switched from",
        Rule::Upgrade => "upgrade within",
        Rule::HeldForCache => "for the cache, easier turn",
        Rule::SteppedDown => "stepped down after",
        Rule::UpgradeWaits => "takes this at full effort",
        Rule::MovedUp => "moved up from",
        Rule::NoJudgment => "Jev unavailable, keeping",
        Rule::SteeredOff => "for an eligible alternative",
        Rule::Situation => "best placed for this turn",
        Rule::SpareAllowance => "using spare",
        Rule::PinnedModel => "pinned model",
        Rule::PinnedProvider => "pinned provider",
    }
}

/// The decision's rule is the one its reason describes.
pub(super) fn assert_named_as_said(d: &RouteDecision) {
    assert!(d.reason.contains(words_of(d.rule)), "rule {:?} ({}) but: {}", d.rule, d.rule.as_str(), d.reason);
    if d.reason.contains("steered off ") && !matches!(d.rule, Rule::SteeredOff) {
        assert!(d.shaped_by.contains(&Shaping::SteeredOff), "{:?}: {}", d.shaped_by, d.reason);
    }
}

#[test]
fn the_common_rules_are_named() {
    let f = Fixture::new(&[Claude, Codex]);
    let mut st = RoutingState::default();
    let d = f.run(&mut st, Some(&sig(TaskType::Feature)), NEW_TASK_WORDS).unwrap();
    assert_eq!(d.rule, Rule::FirstTurn);
    record_turn(&mut st, d.spec);
    assert_eq!(f.run(&mut st, Some(&sig(TaskType::Feature)), 3).unwrap().rule, Rule::WarmSession);
    assert_eq!(f.run(&mut st, None, 3).unwrap().rule, Rule::NoJudgment);
    let mut pinned = Fixture::new(&[Claude, Codex]);
    pinned.pin = Pin::Model(Codex, "gpt-6.1-sol".into());
    assert_eq!(pinned.run(&mut RoutingState::default(), None, 3).unwrap().rule, Rule::PinnedModel);
    pinned.pin = Pin::Provider(Codex);
    assert_eq!(pinned.run(&mut RoutingState::default(), None, 3).unwrap().rule, Rule::PinnedProvider);
}

#[test]
fn holding_stepping_down_and_upgrading_are_named() {
    let f = Fixture::new(&[Claude]);
    let mut st = on("claude-opus-5-5");
    let d = f.run(&mut st, Some(&sig(TaskType::Feature)), 3).unwrap();
    assert_eq!(d.rule, Rule::HeldForCache);
    st.held = MAX_HOLD - 1;
    assert_eq!(f.run(&mut st, Some(&sig(TaskType::Feature)), 3).unwrap().rule, Rule::SteppedDown);
    let mut st = on("claude-sonnet-5-5");
    assert_eq!(f.run(&mut st, Some(&sig(TaskType::HardDebug)), 3).unwrap().rule, Rule::Upgrade);
}

#[test]
fn a_nearly_spent_plan_shapes_the_chain_or_moves_the_turn() {
    let mut f = Fixture::new(&[Claude, Codex]);
    f.plan = Some(0.95);
    let first = f.run(&mut RoutingState::default(), Some(&sig(TaskType::Feature)), NEW_TASK_WORDS).unwrap();
    assert_ne!(first.spec.provider, Claude);
    let mut st = on("claude-sonnet-5-5");
    let d = f.run(&mut st, Some(&sig(TaskType::Feature)), 3).unwrap();
    assert_eq!((d.rule, d.spec.provider), (Rule::SteeredOff, Codex), "{}", d.reason);
}

#[test]
fn a_users_own_chain_is_named_among_what_shaped_the_pick() {
    let mut f = Fixture::new(&[Claude]);
    f.overrides = catalog::Overrides::from_raw(vec![("feature".to_string(), catalog::RawChain::of(&["claude:claude-haiku-5-5"]))]);
    let d = f.run(&mut RoutingState::default(), Some(&sig(TaskType::Feature)), NEW_TASK_WORDS).unwrap();
    assert_eq!(d.shaped_by, vec![Shaping::OwnChain]);
}

#[test]
fn rule_names_are_distinct_snake_case() {
    use Rule::*;
    let all = [FirstTurn, CurrentUnavailable, Earned, WarmSession, NotConfident, WarmCache, QualityFloor, Switched, Upgrade, HeldForCache, SteppedDown, UpgradeWaits, MovedUp, NoJudgment, SteeredOff, Situation, SpareAllowance, PinnedModel, PinnedProvider];
    let names: std::collections::BTreeSet<_> = all.iter().map(|r| r.as_str()).collect();
    assert_eq!(names.len(), all.len());
    assert!(names.iter().all(|n| n.chars().all(|c| c.is_ascii_lowercase() || c == '_')), "{names:?}");
}
