use super::*;
use crate::app::screen_state::tests_support::app_for_view;
use crate::render::Style;
use kael_session::domain::plan_text::steps_in;
use kael_session::domain::work_plan::{PersonChange, WorkPlan};

fn plan_of(texts: &[&str]) -> WorkPlan {
    let mut plan = WorkPlan::default();
    plan.rewrite(&steps_in(&texts.iter().map(|t| format!("1. {t}\n")).collect::<String>()).1);
    plan
}

fn set(plan: &mut WorkPlan, id: u32, state: StepState) {
    plan.change_by_person(&PersonChange::Set { id, state }).unwrap();
}

fn rows(app: &App, w: usize, budget: usize) -> Vec<String> {
    plan_rows(app, w, budget, &Theme::new(Style::off())).0
}

fn shown(plan: WorkPlan) -> App {
    let mut app = app_for_view();
    app.plan_panel.begins(plan);
    app
}

#[test]
fn a_plan_shows_its_steps_with_their_states_and_how_to_start() {
    let mut plan = plan_of(&["Read the parser", "Write the importer", "Add tests", "Docs"]);
    plan.entitle("Add a CSV importer");
    set(&mut plan, 1, StepState::Done);
    set(&mut plan, 2, StepState::Doing);
    set(&mut plan, 4, StepState::Skipped);
    let app = shown(plan);
    assert_eq!(
        rows(&app, 72, 40),
        [
            "  PLAN  Add a CSV importer ────────────────────── 1 of 4 done, 1 skipped",
            "  ✓  1  Read the parser",
            "  ●  2  Write the importer   not finished",
            "  ○  3  Add tests",
            "  –  4  Docs · skipped",
            "  [ctrl g] go on building   [ctrl o] change it",
        ]
    );
}

#[test]
fn what_the_agent_changed_since_the_last_message_is_marked() {
    let mut app = shown(plan_of(&["one", "two", "three"]));
    let mut plan = app.plan_panel.plan.clone();
    plan.change_by_agent(&kael_session::domain::work_plan::AgentChange {
        remove: vec![1],
        edit: vec![(2, "two and a half".into())],
        add: vec![kael_session::domain::work_plan::NewStep { text: "four".into(), ..Default::default() }],
        ..Default::default()
    });
    app.plan_panel.is_now(plan);
    let rows = rows(&app, 72, 40);
    assert!(rows[1].contains("two and a half   changed"), "{rows:#?}");
    assert!(rows[3].contains("four   new"), "{rows:#?}");
    assert!(rows[4].contains("removed: one"), "{rows:#?}");
}

#[test]
fn a_long_plan_shows_the_steps_around_the_one_at_work() {
    let texts: Vec<String> = (1..=30).map(|n| format!("step {n}")).collect();
    let mut plan = plan_of(&texts.iter().map(String::as_str).collect::<Vec<_>>());
    set(&mut plan, 15, StepState::Doing);
    let rows = rows(&shown(plan), 60, 60);
    assert_eq!(rows.iter().filter(|r| r.contains("  step ")).count(), 8);
    assert!(rows.iter().any(|r| r.contains("step 15")));
    assert!(rows.iter().any(|r| r.contains("… 10 more above, 12 below")), "{rows:#?}");
}

#[test]
fn a_low_screen_and_a_finished_plan_take_one_row() {
    let mut plan = plan_of(&["one", "two"]);
    assert_eq!(rows(&shown(plan.clone()), 60, 12), ["  PLAN  0 of 2 done  ○ one"]);
    set(&mut plan, 1, StepState::Done);
    set(&mut plan, 2, StepState::Skipped);
    assert!(rows(&shown(plan.clone()), 60, 40).len() > 1, "a skipped step stays in view");
    set(&mut plan, 2, StepState::Done);
    assert_eq!(rows(&shown(plan), 60, 40).len(), 1);
}

#[test]
fn no_row_is_wider_than_the_screen_and_the_cursor_is_in_the_line_typed() {
    let long = "a step whose text goes on and on, past every edge a narrow terminal could have 日本語日本語日本語";
    for w in [24, 40, 79, 200] {
        let mut app = shown(plan_of(&[long, "two"]));
        app.on_key(crossterm::event::KeyEvent::new(crossterm::event::KeyCode::Char('o'), crossterm::event::KeyModifiers::CONTROL), std::time::Instant::now());
        for typing in [false, true] {
            let (rows, cursor) = plan_rows(&app, w, 40, &Theme::new(Style::off()));
            assert!(rows.iter().all(|r| display_width(r) <= w), "{w}: {rows:#?}");
            if let Some((r, c)) = cursor {
                assert!(typing && r < rows.len() && c <= w, "{w}: {r} {c}");
            }
            assert_eq!(cursor.is_some(), typing && app.plan_panel.typing().is_some());
            app.on_key(crossterm::event::KeyEvent::new(crossterm::event::KeyCode::Char('e'), crossterm::event::KeyModifiers::NONE), std::time::Instant::now());
        }
    }
}

#[test]
fn without_a_plan_there_is_nothing() {
    assert!(rows(&app_for_view(), 80, 40).is_empty());
}

#[test]
fn a_step_says_which_worker_has_it_and_when_nobody_does_any_more() {
    let mut plan = plan_of(&["one", "two"]);
    plan.give_to_worker(1, "w1a-3");
    let mut app = shown(plan.clone());
    let row = |app: &App| rows(app, 72, 40)[1].clone();
    assert!(row(&app).ends_with("one   w3 · gone"), "{}", row(&app));
    app.workers.push(crate::app::screen_state::WorkerChip { id: "w1a-3".into(), running: true, ..Default::default() });
    assert!(row(&app).ends_with("one   w3"), "{}", row(&app));
    plan.worker_ended("w1a-3", StepState::Doing, None);
    app.plan_panel.is_now(plan);
    assert!(row(&app).ends_with("one   w3 · to merge"), "{}", row(&app));
}
