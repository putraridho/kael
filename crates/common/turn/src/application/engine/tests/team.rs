//! Who picks how a message's work is run: the person's words, else Jev, and whether another
//! worker grills it.

use kael_backend::{PlanUsage, PlanWindow};
use kael_judgment::domain::orchestration::Orchestration;
use kael_providers::domain::funding::{Funding, Fundings};
use super::orchestration::orchestrating;
use super::*;
use crate::domain::team_choice::{GrillQuestion, Grilling};

const LATER_S: u64 = 4_000_000_000;

/// Work for a top model that Jev scored `parts`, `swarm` and `risky`.
fn judged(parts: f64, swarm: f64, risky: f64) -> ProviderWant {
    ProviderWant { orchestration: Orchestration::new(parts, 0.1).with_team(Some(swarm), Some(risky)), continues_p: 0.1, ..want(TaskType::Review) }
}

/// A session with somebody to ask.
fn session() -> Rig {
    let mut r = orchestrating(rig(&[Claude, Codex]));
    r.engine.set_calls_back(true);
    r
}

/// What the workers of the last planner are told about grilling.
fn grill_arg(r: &Rig) -> Option<String> {
    let args = r.attached.lock().unwrap().last()?.1.args.clone();
    let at = args.iter().position(|a| a == "--grill")?;
    args.get(at + 1).cloned()
}

/// The question the last planner's workers wait on.
fn question(r: &Rig) -> Option<GrillQuestion> {
    let key = grill_arg(r)?.strip_prefix("ask:")?.to_string();
    Some(GrillQuestion { key, ..Default::default() })
}

fn planners(r: &Rig) -> usize {
    r.attached.lock().unwrap().len()
}

#[tokio::test]
async fn jev_picks_a_swarm_for_many_small_pieces_and_a_few_workers_otherwise() {
    let mut r = session();
    r.turn("port every handler", judged(0.9, 0.97, 0.1)).await;
    assert!(r.ui.routes[0].contains("swarming"), "{:?}", r.ui.routes);
    let prompt = r.started()[0].prompt.clone();
    assert!(prompt.contains("[swarm]") && !prompt.contains("The user asked for a swarm"), "{prompt}");
    r.turn("add the endpoint and the page", judged(0.9, 0.5, 0.1)).await;
    assert!(r.ui.routes[1].contains("orchestrating") && !r.started()[1].prompt.contains("[swarm]"), "{:?}", r.ui.routes);
    r.turn("fix the typo", judged(0.2, 0.97, 0.9)).await;
    assert_eq!(planners(&r), 2, "one small job is one model's, however the other answers read");
}

#[tokio::test]
async fn words_in_the_message_win_over_jev() {
    let mut r = session();
    r.turn("orchestrate this: rename the field", judged(0.1, 0.1, 0.1)).await;
    assert!(r.ui.routes[0].contains("orchestrating") && r.started()[0].prompt.contains("[orchestrate]"), "{:?}", r.ui.routes);
    r.turn("port every handler, no swarm", judged(0.9, 0.97, 0.1)).await;
    assert!(r.ui.routes[1].contains("orchestrating") && !r.started()[1].prompt.contains("[swarm]"), "{:?}", r.ui.routes);
    r.turn("port every handler, no orchestration", judged(0.9, 0.97, 0.9)).await;
    assert_eq!(planners(&r), 2);
}

#[tokio::test]
async fn with_orchestrate_off_jev_picks_nothing_and_asking_still_works() {
    let mut r = session();
    r.engine.set_orchestrate(false);
    r.turn("port every handler", judged(0.9, 0.97, 0.9)).await;
    assert_eq!(planners(&r), 0);
    r.turn("orchestrate this", judged(0.9, 0.97, 0.1)).await;
    assert_eq!(planners(&r), 1);
    r.turn("move the login check and grill it", judged(0.1, 0.1, 0.1)).await;
    assert_eq!((planners(&r), grill_arg(&r).as_deref()), (2, Some("on")), "grilling takes a worker");
}

#[tokio::test]
async fn risky_work_asks_once_and_the_workers_start_meanwhile() {
    let mut r = session();
    r.turn("rewrite the login and the payments", judged(0.9, 0.1, 0.9)).await;
    let asked = question(&r).expect("the workers wait for an answer, not the planner");
    assert!(!asked.plans_low());
    assert!(r.started()[0].prompt.contains("if the user wants that"));
    r.turn("add two pages", judged(0.9, 0.1, 0.2)).await;
    assert_eq!(grill_arg(&r), None, "nothing risky, nothing asked");
}

#[tokio::test]
async fn in_auto_mode_the_planner_is_told_to_review_risky_work_itself() {
    let mut r = session();
    r.engine.set_mode(Mode::Auto);
    r.turn("rewrite the login and the payments", judged(0.9, 0.1, 0.9)).await;
    assert!(question(&r).is_some(), "the question is there should the person leave auto mode meanwhile");
    let prompt = r.started()[0].prompt.clone();
    assert!(prompt.contains("come to you for review") && !prompt.contains("if the user wants that"), "{prompt}");
}

#[tokio::test]
async fn a_message_that_says_about_grilling_is_not_asked_and_neither_is_a_setting() {
    let mut r = session();
    r.turn("rewrite the login and the payments, then grill it", judged(0.9, 0.1, 0.9)).await;
    assert_eq!(grill_arg(&r).as_deref(), Some("on"));
    r.turn("rewrite the login and the payments, no grilling", judged(0.9, 0.1, 0.9)).await;
    assert_eq!(grill_arg(&r), None);
    r.engine.set_grilling(Grilling::Always);
    r.turn("rewrite the login and the payments", judged(0.9, 0.1, 0.9)).await;
    assert_eq!(grill_arg(&r).as_deref(), Some("on"));
    assert!(r.ui.notes.iter().any(|n| n.contains("/settings grilling")), "{:?}", r.ui.notes);
    r.turn("add two pages", judged(0.9, 0.1, 0.1)).await;
    assert_eq!(grill_arg(&r), None, "always is about risky work");
    r.engine.set_grilling(Grilling::Never);
    r.turn("rewrite the login and the payments", judged(0.9, 0.1, 0.9)).await;
    assert_eq!(grill_arg(&r), None);
}

#[tokio::test]
async fn nobody_to_ask_means_no_question() {
    let mut r = orchestrating(rig(&[Claude, Codex]));
    r.turn("rewrite the login and the payments", judged(0.9, 0.1, 0.9)).await;
    assert_eq!((planners(&r), grill_arg(&r)), (1, None));
}

#[tokio::test]
async fn plan_mode_starts_no_workers_and_says_so_when_they_were_asked_for() {
    let mut r = session();
    r.engine.set_mode(kael_approval::domain::mode::Mode::Plan);
    r.turn("orchestrate this", judged(0.9, 0.97, 0.9)).await;
    assert!(r.ui.notes.iter().any(|n| n.contains("No workers start in plan mode")), "{:?}", r.ui.notes);
    let said = r.ui.notes.len();
    r.turn("rewrite the login and the payments", judged(0.9, 0.97, 0.9)).await;
    assert_eq!((planners(&r), r.ui.notes.len()), (0, said));
}

#[tokio::test]
async fn plans_nearly_used_up_mean_no_swarm_of_jevs_own_and_the_question_says_so() {
    let used = |r: &mut Rig, share: f64| {
        r.engine.runtime.fundings = Fundings::default().with(Claude, Funding::Login).with(Codex, Funding::Login);
        for p in [Claude, Codex] {
            r.engine.runtime.note_plan(p, PlanUsage { other: Some(PlanWindow { window: "week".into(), utilization: share, resets_at: Some(LATER_S) }), ..PlanUsage::single("5h", 0.1, Some(LATER_S)) });
        }
    };
    let mut r = session();
    used(&mut r, 0.85);
    r.turn("port every handler", judged(0.9, 0.97, 0.9)).await;
    assert!(r.ui.routes[0].contains("orchestrating"), "{:?}", r.ui.routes);
    assert!(r.ui.notes.iter().any(|n| n.contains("plans are nearly used up")), "{:?}", r.ui.notes);
    assert!(question(&r).unwrap().plans_low());
    r.turn("swarm this", judged(0.9, 0.97, 0.1)).await;
    assert!(r.ui.routes[1].contains("swarming"), "asked for, it runs: {:?}", r.ui.routes);

    let mut r = session();
    used(&mut r, 0.5);
    r.turn("port every handler", judged(0.9, 0.97, 0.9)).await;
    assert!(r.ui.routes[0].contains("swarming") && !question(&r).unwrap().plans_low(), "{:?}", r.ui.routes);
}

#[tokio::test]
async fn new_risky_work_beside_old_work_is_grilled_as_the_person_wants() {
    use kael_orchestration::domain::grilling::GrillMode;
    let mut r = session();
    r.engine.set_grilling(Grilling::Always);
    r.engine.read_prompt_route("swarm, collect the finished work, then rewrite the login");
    r.engine.go_on_with(&[], GrillMode::Off);
    r.turn("swarm, collect the finished work, then rewrite the login", judged(0.9, 0.1, 0.9)).await;
    assert_eq!(grill_arg(&r).as_deref(), Some("on"), "the old work was not grilled, the new work is");
}

#[tokio::test]
async fn with_orchestration_off_jev_picks_no_swarm() {
    let mut r = session();
    r.engine.set_orchestrate(false);
    r.turn("port every handler and grill it", judged(0.9, 0.97, 0.1)).await;
    assert!(r.ui.routes[0].contains("orchestrating"), "the message starts workers, and Jev does not say how many: {:?}", r.ui.routes);
    r.turn("swarm: port every handler", judged(0.9, 0.1, 0.1)).await;
    assert!(r.ui.routes[1].contains("swarming"), "a command holds: {:?}", r.ui.routes);
}

#[tokio::test]
async fn the_turn_that_collects_the_work_grills_what_it_hands_out_again_as_the_work_was() {
    use kael_orchestration::domain::grilling::GrillMode;
    let mut r = session();
    r.engine.call_planner_back("claude:claude-opus-5-5", &[], GrillMode::Ask("g1".into()));
    r.engine.run("[workers] collect them", &mut r.ui).await;
    r.engine.planner_called();
    assert_eq!(grill_arg(&r).as_deref(), Some("ask:g1"), "the question already asked");
    r.turn("add two pages", judged(0.9, 0.1, 0.1)).await;
    assert_eq!(grill_arg(&r), None, "the next message is its own");
    r.engine.read_prompt_route("swarm, collect the finished work");
    r.engine.go_on_with(&[], GrillMode::On);
    r.turn("swarm, collect the finished work", judged(0.1, 0.1, 0.1)).await;
    assert_eq!(grill_arg(&r).as_deref(), Some("on"));
}
