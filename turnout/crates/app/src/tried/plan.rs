//! The plan over the message box, changed with the mouse and with keys while the AI changes it.

use gpui::{point, px, Pixels, Point, Result};
use turnout_core::application::{Command, Update};
use turnout_core::domain::plan::{Plan, PlanChange, PlanStep, StepState};
use turnout_core::domain::session::Mode;

use super::{chat, turns, Tried};

fn step(id: u32, text: &str, state: StepState) -> PlanStep {
    PlanStep { id, text: text.into(), state, ..PlanStep::default() }
}

fn three() -> Plan {
    Plan {
        title: "Export".into(),
        steps: vec![
            step(1, "find it", StepState::Done),
            step(2, "write it", StepState::Todo),
            step(3, "test it", StepState::Todo),
        ],
        removed: Vec::new(),
    }
}

/// One and Two, saved, with One on screen, whose engine says it has a plan.
fn planned() -> Result<(Tried, usize)> {
    let w = Tried::with(vec![
        chat("One", "/w/repo", 5, turns(1, "first")),
        chat("Two", "/w/repo", 6, turns(1, "second")),
    ])?;
    w.click(w.row("One")?);
    let n = w.newest_engine();
    w.says(n, Update::Ready { came: Vec::new(), context: None });
    w.says(n, Update::Plan(three()));
    a_moment_later(&w)?;
    Ok((w, n))
}

/// The rows have been still for a while, so a press on one counts.
fn a_moment_later(w: &Tried) -> Result<()> {
    w.look(|w, _, _| w.plan_presses.moved_ms = 0)
}

/// The AI's change moved the rows, and however long the test takes, that was just now.
fn moved_just_now(w: &Tried) -> Result<()> {
    let moved = w.look(|w, _, _| std::mem::replace(&mut w.plan_presses.moved_ms, u64::MAX))?;
    assert!(moved > 0, "nothing moved");
    Ok(())
}

/// The changes to its plan the `n`th engine was asked for.
fn changes(w: &Tried, n: usize) -> Vec<PlanChange> {
    let engines = w.engines.borrow();
    let told = engines.get(n).map(|e| e.told.iter()).into_iter().flatten();
    told.filter_map(|c| match c {
        Command::Plan(change) => Some(change.clone()),
        _ => None,
    })
    .collect()
}

/// `x` pixels into the row of step `at`, or from its right end when less than nothing.
fn on(w: &Tried, at: usize, x: f32) -> Result<Point<Pixels>> {
    w.look(|w, _, _| {
        let row = w.plan_scroll.bounds_for_item(at).unwrap_or_default();
        let x = if x < 0.0 { row.right() + px(x) } else { row.left() + px(x) };
        point(x, row.top() + px(17.0))
    })
}

fn writing(w: &Tried) -> Result<bool> {
    w.look(|w, window, cx| w.step_field(cx).is_some_and(|f| f.is_focused(window)))
}

#[test]
fn a_press_ticks_a_step_and_a_second_one_puts_it_back() -> Result<()> {
    let (w, n) = planned()?;
    w.click(on(&w, 1, 50.0)?);
    w.click(on(&w, 0, 50.0)?);
    assert_eq!(
        changes(&w, n),
        [
            PlanChange::Set { id: 2, state: StepState::Done },
            PlanChange::Set { id: 1, state: StepState::Todo },
        ]
    );
    Ok(())
}

#[test]
fn a_step_is_rewritten_where_it_is() -> Result<()> {
    let (w, n) = planned()?;
    w.types("my draft");
    w.click(on(&w, 1, 120.0)?);
    assert!(writing(&w)?);
    w.types(" now");
    w.keys("enter")?;
    let edited = PlanChange::Edit { id: 2, text: "write it now".into() };
    assert_eq!(changes(&w, n), [edited]);
    assert_eq!((w.keyboard_on()?, w.typed()?.as_str()), ("message", "my draft"));
    // Esc keeps the step as it was, and stops nothing.
    w.click(on(&w, 1, 120.0)?);
    assert!(writing(&w)?);
    w.types(" never");
    assert!(writing(&w)?);
    w.keys("escape")?;
    assert_eq!((changes(&w, n).len(), w.keyboard_on()?), (1, "message"));
    Ok(())
}

#[test]
fn a_step_leaves_with_its_button_or_emptied() -> Result<()> {
    let (w, n) = planned()?;
    let at = on(&w, 2, -22.0)?;
    w.moves_to(at);
    w.click(at);
    w.click(on(&w, 1, 120.0)?);
    w.keys("ctrl-a backspace enter")?;
    assert_eq!(changes(&w, n), [PlanChange::Remove(3), PlanChange::Remove(2)]);
    Ok(())
}

#[test]
fn what_is_being_written_outlives_the_step_the_ai_took_out() -> Result<()> {
    let (w, n) = planned()?;
    w.click(on(&w, 1, 120.0)?);
    w.types(" by hand");
    let mut plan = three();
    plan.steps.remove(1);
    w.says(n, Update::Plan(plan));
    assert!(writing(&w)?);
    w.keys("enter")?;
    assert_eq!(changes(&w, n), [PlanChange::Add("write it by hand".into())]);
    Ok(())
}

#[test]
fn a_step_only_opened_does_not_come_back_when_the_ai_takes_it_out() -> Result<()> {
    let (w, n) = planned()?;
    w.click(on(&w, 1, 120.0)?);
    let mut plan = three();
    plan.steps.remove(1);
    w.says(n, Update::Plan(plan));
    w.keys("enter")?;
    assert!(changes(&w, n).is_empty());
    Ok(())
}

#[test]
fn a_step_half_written_is_kept_in_its_own_chat() -> Result<()> {
    let (w, n) = planned()?;
    w.click(on(&w, 1, 120.0)?);
    w.types(" now");
    w.click(w.row("Two")?);
    assert_eq!(changes(&w, n), [PlanChange::Edit { id: 2, text: "write it now".into() }]);
    assert!(w.look(|w, _, _| w.session.plan.is_empty() && w.plan_edit.is_none())?);
    w.click(w.row("One")?);
    assert_eq!(w.look(|w, _, _| w.session.plan.steps.len())?, 3);
    Ok(())
}

#[test]
fn a_build_leaves_plan_for_the_mode_before_it_and_keeps_the_draft() -> Result<()> {
    let (w, n) = planned()?;
    w.types("later");
    w.look(|w, window, cx| {
        w.session.modes = Default::default();
        w.session.modes.note(Mode::Ask, 1);
        w.session.modes.note(Mode::Plan, 5_000);
        w.session.mode = Mode::Plan;
        w.build_plan(window, cx);
    })?;
    w.settle();
    let sent = w.engines.borrow().get(n).and_then(|e| match e.told.last() {
        Some(Command::Send { text, steer, .. }) => Some((text.clone(), steer.mode)),
        _ => None,
    });
    assert_eq!(sent, Some(("Build the plan.".into(), Mode::Ask)));
    assert_eq!((w.look(|w, _, _| w.session.mode)?, w.typed()?.as_str()), (Mode::Ask, "later"));
    // While that turn runs there is nothing to start.
    w.look(|w, window, cx| w.build_plan(window, cx))?;
    assert_eq!(w.look(|w, _, _| (w.session.turns.count(), w.session.queue.len()))?, (2, 0));
    Ok(())
}

#[test]
fn the_plan_of_a_chat_behind_leaves_the_step_being_written_alone() -> Result<()> {
    let other = Plan { steps: vec![step(9, "other", StepState::Doing)], ..Plan::default() };
    for behind in [Plan::default(), other] {
        let w = Tried::with(vec![
            chat("One", "/w/repo", 5, turns(1, "first")),
            chat("Two", "/w/repo", 6, turns(1, "second")),
        ])?;
        w.click(w.row("Two")?);
        let two = w.newest_engine();
        w.click(w.row("One")?);
        let one = w.newest_engine();
        w.says(one, Update::Ready { came: Vec::new(), context: None });
        w.says(one, Update::Plan(three()));
        a_moment_later(&w)?;
        w.click(on(&w, 1, 120.0)?);
        w.types(" now");
        w.says(two, Update::Plan(behind));
        w.types(" ok");
        w.keys("enter")?;
        let written = PlanChange::Edit { id: 2, text: "write it now ok".into() };
        assert_eq!(changes(&w, one), [written]);
    }
    Ok(())
}

#[test]
fn a_step_half_written_outlives_the_whole_plan() -> Result<()> {
    let (w, n) = planned()?;
    w.click(on(&w, 1, 120.0)?);
    w.types(" now");
    w.says(n, Update::Plan(Plan::default()));
    assert!(writing(&w)?);
    w.keys("enter")?;
    assert_eq!(changes(&w, n), [PlanChange::Add("write it now".into())]);
    w.keys("escape")?;
    let stops = w.engines.borrow().get(n).map(|e| e.told.iter().filter(|c| matches!(c, Command::Stop)).count());
    assert_eq!(stops, Some(0), "Esc was for the field");
    Ok(())
}

#[test]
fn a_press_just_after_the_ai_moved_the_rows_does_not_count() -> Result<()> {
    let (w, n) = planned()?;
    let at = on(&w, 1, 50.0)?;
    let mut plan = three();
    plan.steps.push(step(4, "say so", StepState::Todo));
    w.says(n, Update::Plan(plan));
    moved_just_now(&w)?;
    w.click(at);
    assert!(changes(&w, n).is_empty());
    a_moment_later(&w)?;
    w.click(on(&w, 1, 50.0)?);
    assert_eq!(changes(&w, n), [PlanChange::Set { id: 2, state: StepState::Done }]);
    Ok(())
}

#[test]
fn move_up_pressed_twice_in_one_place_moves_the_same_step_twice() -> Result<()> {
    let (w, n) = planned()?;
    // The buttons are 24 wide and end 9 from the row's end; "Move up" is the third from there.
    let at = on(&w, 2, -(9.0 + 24.0 * 2.0 + 12.0))?;
    w.click(at);
    let mut plan = three();
    plan.steps.swap(1, 2);
    w.says(n, Update::Plan(plan));
    w.click(at);
    let up = PlanChange::Move { id: 3, up: true };
    assert_eq!(changes(&w, n), [up.clone(), up]);
    Ok(())
}

#[test]
fn move_up_in_another_chat_moves_the_step_that_is_there() -> Result<()> {
    let (w, one) = planned()?;
    let at = on(&w, 2, -(9.0 + 24.0 * 2.0 + 12.0))?;
    w.click(at);
    w.click(w.row("Two")?);
    let two = w.newest_engine();
    w.says(two, Update::Ready { came: Vec::new(), context: None });
    let mut plan = three();
    plan.steps.swap(1, 2);
    w.says(two, Update::Plan(plan));
    w.look(|w, _, _| w.plan_presses.moved_ms = 0)?;
    w.click(on(&w, 2, -(9.0 + 24.0 * 2.0 + 12.0))?);
    assert_eq!(changes(&w, one), [PlanChange::Move { id: 3, up: true }]);
    assert_eq!(changes(&w, two), [PlanChange::Move { id: 2, up: true }]);
    Ok(())
}

#[test]
fn a_step_is_moved_rewritten_and_taken_out_with_keys_alone() -> Result<()> {
    let (w, n) = planned()?;
    // Back from the message box: the last step's words come first.
    w.keys("shift-tab alt-up enter")?;
    assert!(writing(&w)?);
    w.keys("escape shift-tab delete")?;
    assert_eq!(changes(&w, n), [PlanChange::Move { id: 3, up: true }, PlanChange::Remove(3)]);
    Ok(())
}

#[test]
fn the_steps_do_not_scroll_away_from_the_one_being_written() -> Result<()> {
    let (w, n) = planned()?;
    let at_work = |doing: u32| {
        let state = |i| if i == doing { StepState::Doing } else { StepState::Todo };
        Plan { steps: (1..=30).map(|i| step(i, "a step", state(i))).collect(), ..Plan::default() }
    };
    w.says(n, Update::Plan(at_work(1)));
    w.look(|w, window, cx| w.write_step(None, window, cx))?;
    w.pass(100);
    let there = w.look(|w, _, _| w.plan_scroll.offset().y)?;
    w.says(n, Update::Plan(at_work(2)));
    w.pass(100);
    assert!(there < px(-200.0));
    assert_eq!(w.look(|w, _, _| w.plan_scroll.offset().y)?, there);
    Ok(())
}

#[test]
fn a_change_of_ones_own_does_not_make_the_ais_next_one_count_as_it() -> Result<()> {
    let (w, n) = planned()?;
    // Nothing comes of it: the first step has nowhere to go.
    w.look(|w, _, cx| w.change_plan(PlanChange::Move { id: 1, up: true }, cx))?;
    w.look(|w, _, _| w.plan_presses.own_ms -= 1_000)?;
    let at = on(&w, 1, 50.0)?;
    let mut plan = three();
    plan.steps.insert(0, step(4, "ask first", StepState::Todo));
    w.says(n, Update::Plan(plan));
    moved_just_now(&w)?;
    w.click(at);
    assert_eq!(changes(&w, n).len(), 1, "the press was meant for another row");
    Ok(())
}
