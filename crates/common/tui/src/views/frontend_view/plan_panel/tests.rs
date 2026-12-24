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
            "  [ctrl g] go on building   [alt g] keep going   [ctrl o] change it",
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
fn a_long_plan_anchors_near_the_active_step_with_a_scroll_hint() {
    let texts: Vec<String> = (1..=30).map(|n| format!("step {n}")).collect();
    let mut plan = plan_of(&texts.iter().map(String::as_str).collect::<Vec<_>>());
    for id in 1..=14 {
        set(&mut plan, id, StepState::Done);
    }
    set(&mut plan, 15, StepState::Doing);
    let rows = rows(&shown(plan), 60, 60);
    assert_eq!(rows.iter().filter(|r| r.contains("  step ")).count(), 8);
    assert!(rows.iter().any(|r| r.contains("step 14")) && rows.iter().any(|r| r.contains("step 15")));
    assert!(rows.iter().any(|r| r.contains("… 13 more above, 9 below · Ctrl+O to scroll")), "{rows:#?}");
}

#[test]
fn an_out_of_order_active_step_does_not_hide_earlier_unfinished_steps() {
    let texts: Vec<String> = (1..=10).map(|n| format!("step {n}")).collect();
    let mut plan = plan_of(&texts.iter().map(String::as_str).collect::<Vec<_>>());
    set(&mut plan, 1, StepState::Done);
    set(&mut plan, 2, StepState::Done);
    set(&mut plan, 5, StepState::Doing);
    let todo_rows = rows(&shown(plan), 72, 40);
    assert!(!todo_rows.iter().any(|r| r.contains("  1  step 1")), "{todo_rows:#?}");
    for id in 2..=9 {
        assert!(todo_rows.iter().any(|r| r.contains(&format!(" {id}  step {id}"))), "step {id} missing: {todo_rows:#?}");
    }
    assert!(todo_rows.iter().any(|r| r.contains("… 1 more above, 1 below · Ctrl+O to scroll")), "{todo_rows:#?}");

    let texts20: Vec<String> = (1..=20).map(|n| format!("step {n}")).collect();
    let mut wide_gap = plan_of(&texts20.iter().map(String::as_str).collect::<Vec<_>>());
    set(&mut wide_gap, 1, StepState::Done);
    set(&mut wide_gap, 2, StepState::Done);
    set(&mut wide_gap, 10, StepState::Doing);
    let wide_rows = rows(&shown(wide_gap), 72, 40);
    assert!(wide_rows.iter().any(|r| r.contains("  2  step 2")), "{wide_rows:#?}");
    assert!(wide_rows.iter().any(|r| r.contains("  3  step 3")), "earlier todo must not be hidden: {wide_rows:#?}");
    assert!(wide_rows.iter().any(|r| r.contains("… 1 more above, 11 below · Ctrl+O to scroll")), "{wide_rows:#?}");

    let mut zero_done = plan_of(&texts20.iter().map(String::as_str).collect::<Vec<_>>());
    set(&mut zero_done, 9, StepState::Doing);
    let zero_rows = rows(&shown(zero_done), 72, 40);
    assert!(zero_rows.iter().any(|r| r.contains("  1  step 1")), "step 1 todo must stay visible: {zero_rows:#?}");
    assert!(zero_rows.iter().any(|r| r.contains("… 12 more · Ctrl+O to scroll")), "{zero_rows:#?}");
}

#[test]
fn a_plan_with_many_done_steps_keeps_unfinished_steps_visible_with_scroll_hint() {
    let texts17: Vec<String> = (1..=17).map(|n| format!("step {n}")).collect();
    let mut plan17 = plan_of(&texts17.iter().map(String::as_str).collect::<Vec<_>>());
    for id in 1..=11 {
        set(&mut plan17, id, StepState::Done);
    }
    for id in 12..=16 {
        set(&mut plan17, id, StepState::Doing);
    }
    let rows17 = rows(&shown(plan17.clone()), 72, 40);
    assert!(!rows17.iter().any(|r| r.contains(" 10  step 10")), "at most one done context row: {rows17:#?}");
    assert!(rows17.iter().any(|r| r.contains(" 11  step 11")), "{rows17:#?}");
    for id in 12..=17 {
        assert!(rows17.iter().any(|r| r.contains(&format!(" {id}  step {id}"))), "step {id} missing: {rows17:#?}");
    }
    assert!(rows17.iter().any(|r| r.contains("… 10 more above · Ctrl+O to scroll")), "{rows17:#?}");
    for w in [24, 40, 72] {
        assert!(rows(&shown(plan17.clone()), w, 40).iter().all(|r| display_width(r) <= w), "width {w}");
    }

    let mut near_done = plan_of(&texts17.iter().map(String::as_str).collect::<Vec<_>>());
    for id in 1..=16 {
        set(&mut near_done, id, StepState::Done);
    }
    set(&mut near_done, 17, StepState::Doing);
    let rows_near = rows(&shown(near_done), 72, 40);
    assert!(!rows_near.iter().any(|r| r.contains(" 15  step 15")), "at most one done context row: {rows_near:#?}");
    assert!(rows_near.iter().any(|r| r.contains(" 16  step 16")), "{rows_near:#?}");
    assert!(rows_near.iter().any(|r| r.contains(" 17  step 17")), "{rows_near:#?}");
    assert!(rows_near.iter().any(|r| r.contains("… 15 more above · Ctrl+O to scroll")), "{rows_near:#?}");

    let top = rows(&shown(plan_of(&texts17.iter().map(String::as_str).collect::<Vec<_>>())), 72, 40);
    assert!(top.iter().any(|r| r.contains("… 9 more · Ctrl+O to scroll")), "{top:#?}");
}

#[test]
fn inside_the_editor_scrolling_centers_the_selected_step_and_hints_arrows() {
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use kael_session::application::ports::PlanStore;
    use std::sync::Arc;
    use std::time::Instant;

    struct DummyStore;
    impl PlanStore for DummyStore {
        fn load(&self, _conversation: &str) -> std::io::Result<Option<WorkPlan>> {
            Ok(None)
        }
        fn change(&self, _conversation: &str, edit: &mut dyn FnMut(&mut WorkPlan)) -> std::io::Result<WorkPlan> {
            let mut plan = WorkPlan::default();
            edit(&mut plan);
            Ok(plan)
        }
    }

    let texts: Vec<String> = (1..=25).map(|n| format!("step {n}")).collect();
    let mut app = shown(plan_of(&texts.iter().map(String::as_str).collect::<Vec<_>>()));
    app.plan_panel.store = Some(Arc::new(DummyStore));
    app.on_key(KeyEvent::new(KeyCode::Char('o'), KeyModifiers::CONTROL), Instant::now());
    for _ in 0..12 {
        app.on_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE), Instant::now());
    }
    assert_eq!(app.plan_panel.selected(), Some(13));
    let rows = rows(&app, 72, 40);
    assert_eq!(rows.iter().filter(|r| r.contains("  step ")).count(), 13);
    assert!(rows.iter().any(|r| r.contains("▸ ○ 13  step 13")), "{rows:#?}");
    assert!(rows.iter().any(|r| r.contains("… 6 more above, 6 below")) && !rows.iter().any(|r| r.contains("Ctrl+O to scroll")), "{rows:#?}");
    assert!(rows.last().unwrap().contains("[↑/↓] scroll"), "{rows:#?}");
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

#[test]
fn auto_build_shows_indicator_when_active_idle_and_working() {
    let mut app = shown(plan_of(&["first", "second"]));
    app.plan_auto = true;
    let idle = rows(&app, 72, 40);
    assert_eq!(
        idle[idle.len() - 2..],
        [
            "  auto-building",
            "  [ctrl g] start building   [alt g] stop auto   [ctrl o] change it",
        ]
    );
    app.on_front(crate::console::front::FrontMsg::TurnStarted);
    let working = rows(&app, 72, 40);
    assert_eq!(working.last().map(String::as_str), Some("  auto-building · [alt g] stop"));
    for w in [16, 24, 40, 80] {
        assert!(rows(&app, w, 40).iter().all(|r| display_width(r) <= w), "width {w}");
    }
}

#[test]
fn narrow_plan_bar_keeps_all_three_keys_at_72_cols_and_skips_empty_row_at_35_cols() {
    use kael_approval::domain::mode::Mode;
    use std::time::{Duration, Instant};

    let mut app = shown(plan_of(&["first", "second"]));
    let t0 = Instant::now();
    app.mode = Mode::Auto;
    app.plan_panel.note_mode(Mode::Auto, t0);
    app.mode = Mode::Plan;
    app.plan_panel.note_mode(Mode::Plan, t0 + Duration::from_secs(3));

    let r72 = rows(&app, 72, 40);
    let bar = r72.last().unwrap();
    assert!(bar.contains("[ctrl g]") && bar.contains("[alt g]") && bar.contains("[ctrl o]"), "{bar:?}");
    assert!(display_width(bar) <= 72, "{bar:?}");

    for w in [20, 35] {
        let narrow = rows(&app, w, 40);
        assert!(narrow.iter().all(|r| display_width(r) <= w), "width {w}: {narrow:#?}");
        assert!(narrow.iter().all(|r| !r.trim().is_empty()), "width {w} pushed blank row: {narrow:#?}");
    }
}
