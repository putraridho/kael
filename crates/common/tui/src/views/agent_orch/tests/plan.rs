use super::*;
use crate::render::{display_width, strip_ansi};
use crate::views::agent_orch::plan::*;

fn plan() -> Vec<PlanStep> {
    vec![
        PlanStep::new("parser", &[], StepState::Done),
        PlanStep::new("lexer", &[], StepState::Running),
        PlanStep::new("integrate", &[0, 1], StepState::Pending),
    ]
}

#[test]
fn waves_put_independent_steps_together_and_ignore_bad_dependencies() {
    assert_eq!(waves(&plan()), vec![0, 0, 1]);
    let bad = [PlanStep::new("a", &[5, 0], StepState::Pending), PlanStep::new("b", &[0], StepState::Pending)];
    assert_eq!(waves(&bad), vec![0, 1]);
}

#[test]
fn plan_view_ticks_marks_parallel_steps_and_collapses_when_done() {
    let v = plan_view(&plan(), true, 60, OFF);
    let rows: Vec<&str> = v.lines().collect();
    assert_eq!(rows[0], format!("       PLAN {} 1 of 3 done", "─".repeat(53 - 17)));
    assert_eq!(&rows[1..], ["         in parallel · 2", "       ✓ 1  parser", "       ▶ 2  lexer", "       ○ 3  integrate   after 1, 2"]);
    let all_done: Vec<PlanStep> = plan().into_iter().map(|mut s| { s.state = StepState::Done; s }).collect();
    assert_eq!(plan_view(&all_done, true, 80, OFF), "       ✓ plan · 3 steps done");
    assert!(plan_view(&all_done, false, 80, OFF).contains("3 of 3 done"));
    assert!(plan_view(&[PlanStep::new("x", &[], StepState::Skipped)], false, 80, OFF).contains("− 1  x   skipped"));
    assert_eq!(strip_ansi(&plan_view(&plan(), true, 60, ON)), v);
}

#[test]
fn approve_card_lists_the_plan_and_the_four_choices_as_keycaps() {
    let c = approve_plan_card(&plan(), 80, OFF);
    let rows: Vec<&str> = c.lines().collect();
    assert!(rows[0].starts_with("       PLAN ─") && rows[0].ends_with(" 3 parts"), "{c}");
    assert!(c.contains("▶ 2  lexer") && c.contains("◆ waiting for you · approve this plan before workers start"), "{c}");
    assert_eq!(rows[rows.len() - 1], "       [enter] start team   [e] edit plan   [x] skip a step   [esc] cancel");
    for l in approve_plan_card(&plan(), 30, ON).lines() {
        assert!(display_width(l) <= 30, "{l:?}");
    }
}
