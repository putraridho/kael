//! The plan beside the chat: the person's keys in it, and what the agent changes meanwhile.

use super::*;
use kael_session::domain::work_plan::{AgentChange, NewStep, PersonChange, StepState, WorkPlan};

struct Nowhere;

impl kael_session::application::ports::PlanStore for Nowhere {
    fn load(&self, _conversation: &str) -> std::io::Result<Option<WorkPlan>> {
        Err(std::io::Error::other("busy"))
    }
    fn change(&self, _conversation: &str, edit: &mut dyn FnMut(&mut WorkPlan)) -> std::io::Result<WorkPlan> {
        let mut plan = WorkPlan::default();
        edit(&mut plan);
        Ok(plan)
    }

    fn note_turn(&self, _: &str, _: u64) -> std::io::Result<()> {
        Ok(())
    }

    fn at_turn(&self, _: &str, _: u64) -> std::io::Result<Option<WorkPlan>> {
        Ok(None)
    }

    fn copy_turns(&self, _: &str, _: &str, _: Option<u64>) -> std::io::Result<()> {
        Ok(())
    }
}

pub(crate) fn plan_of(texts: &[&str]) -> WorkPlan {
    let mut plan = WorkPlan::default();
    for text in texts {
        plan.change_by_person(&PersonChange::Add { after: None, text: (*text).into() }).unwrap();
    }
    plan
}

fn with_plan(texts: &[&str]) -> App {
    let mut a = app();
    a.plan_panel.store = Some(std::sync::Arc::new(Nowhere));
    a.on_front(FrontMsg::PlanBegins(Box::new(plan_of(texts))));
    a
}

fn press(a: &mut App, code: KeyCode) -> Vec<Action> {
    a.on_key(key(code), Instant::now())
}

fn control(a: &mut App, c: char) -> Vec<Action> {
    a.on_key(with(KeyCode::Char(c), KeyModifiers::CONTROL), Instant::now())
}

/// The change the keys asked for, done as the loop does it.
fn done(a: &mut App, actions: &[Action]) -> Option<PersonChange> {
    let Some(Action::Plan(change)) = actions.first() else { return None };
    let mut plan = a.plan_panel.plan.clone();
    plan.change_by_person(change).unwrap();
    a.plan_panel.changed(Some("170-1"), plan);
    a.plan_panel.read(Some("170-1"));
    Some(change.clone())
}

fn texts(a: &App) -> Vec<&str> {
    a.plan_panel.plan.steps.iter().map(|s| s.text.as_str()).collect()
}

#[test]
fn a_step_is_rewritten_in_place_and_escape_leaves_it_as_it_was() {
    let mut a = with_plan(&["one", "two"]);
    control(&mut a, 'o');
    press(&mut a, KeyCode::Down);
    press(&mut a, KeyCode::Char('e'));
    typed(&mut a, " more");
    assert!(press(&mut a, KeyCode::Esc).is_empty());
    assert_eq!(texts(&a), ["one", "two"]);
    press(&mut a, KeyCode::Enter);
    typed(&mut a, " more");
    let actions = press(&mut a, KeyCode::Enter);
    assert_eq!(done(&mut a, &actions), Some(PersonChange::Edit { id: 2, text: "two more".into() }));
    assert!(a.editor.is_empty(), "nothing of it reached the box");
}

#[test]
fn new_steps_follow_each_other_under_the_selected_one_until_an_empty_line() {
    let mut a = with_plan(&["one", "two"]);
    control(&mut a, 'o');
    press(&mut a, KeyCode::Char('a'));
    for text in ["b", "c"] {
        typed(&mut a, text);
        let actions = press(&mut a, KeyCode::Enter);
        assert!(done(&mut a, &actions).is_some());
    }
    assert!(press(&mut a, KeyCode::Enter).is_empty());
    assert!(a.plan_panel.typing().is_none());
    assert_eq!(texts(&a), ["one", "b", "c", "two"]);
}

#[test]
fn the_first_step_of_a_plan_can_be_the_persons() {
    let mut a = with_plan(&[]);
    control(&mut a, 'o');
    typed(&mut a, "write it");
    let actions = press(&mut a, KeyCode::Enter);
    assert_eq!(done(&mut a, &actions), Some(PersonChange::Add { after: None, text: "write it".into() }));
    press(&mut a, KeyCode::Esc);
    assert_eq!(a.plan_panel.selected(), Some(1), "back in the list");
}

#[test]
fn a_step_is_ticked_skipped_moved_and_taken_out() {
    let mut a = with_plan(&["one", "two", "three"]);
    control(&mut a, 'o');
    let actions = press(&mut a, KeyCode::Char(' '));
    assert_eq!(done(&mut a, &actions), Some(PersonChange::Set { id: 1, state: StepState::Done }));
    let actions = press(&mut a, KeyCode::Char(' '));
    assert_eq!(done(&mut a, &actions), Some(PersonChange::Set { id: 1, state: StepState::Todo }));
    let actions = a.on_key(with(KeyCode::Char('J'), KeyModifiers::SHIFT), Instant::now());
    done(&mut a, &actions);
    assert_eq!(texts(&a), ["two", "one", "three"]);
    let actions = press(&mut a, KeyCode::Char('d'));
    done(&mut a, &actions);
    assert_eq!(texts(&a), ["two", "three"]);
    assert_eq!(a.plan_panel.selected(), Some(3), "the step that took its place");
}

#[test]
fn the_agent_may_take_the_selected_step_away_while_it_is_rewritten() {
    let mut a = with_plan(&["one", "two", "three"]);
    control(&mut a, 'o');
    press(&mut a, KeyCode::Down);
    press(&mut a, KeyCode::Char('e'));
    let mut plan = a.plan_panel.plan.clone();
    plan.change_by_person(&PersonChange::Remove(2)).unwrap();
    a.on_front(FrontMsg::Plan(Box::new(plan)));
    assert!(a.plan_panel.typing().is_none());
    assert_eq!(a.plan_panel.selected(), Some(3));
}

#[test]
fn a_paste_while_a_step_is_typed_is_one_line_of_it() {
    let mut a = with_plan(&[]);
    control(&mut a, 'o');
    a.on_paste("first\n  second\n");
    assert_eq!(a.plan_panel.typing().unwrap().editor.text(), "first second");
    assert!(a.editor.is_empty());
}

#[test]
fn a_question_for_the_person_comes_before_the_plan() {
    let mut a = with_plan(&["one"]);
    control(&mut a, 'o');
    let (reply, _answer) = std_mpsc::channel();
    a.on_front(FrontMsg::Confirm { question: "Revert?".into(), reply });
    assert!(press(&mut a, KeyCode::Char('d')).is_empty());
    assert_eq!(texts(&a), ["one"]);
}

#[test]
fn the_build_goes_back_to_the_mode_the_person_worked_in_before_plan() {
    let mut a = with_plan(&["one"]);
    let t0 = Instant::now();
    let later = |s: u64| t0 + Duration::from_secs(s);
    for (mode, at) in [(Mode::Auto, 0), (Mode::Ask, 60), (Mode::Edit, 61), (Mode::Plan, 62)] {
        a.mode = mode;
        a.plan_panel.note_mode(mode, later(at));
    }
    let actions = control(&mut a, 'g');
    assert!(matches!(actions.as_slice(), [Action::BuildPlan(Mode::Auto)]), "ask and edit were passed on the way: {actions:?}");
    a.mode = Mode::Ask;
    let actions = control(&mut a, 'g');
    assert!(matches!(actions.as_slice(), [Action::BuildPlan(Mode::Ask)]), "outside Plan the mode stays: {actions:?}");
}

#[test]
fn a_build_waits_for_the_turn_and_needs_an_open_step() {
    let mut a = with_plan(&["one"]);
    a.mode = Mode::Plan;
    a.on_front(FrontMsg::TurnStarted);
    assert!(control(&mut a, 'g').is_empty());
    assert!(a.notice.as_ref().unwrap().0.contains("once this turn is over"));
    let mut a = with_plan(&[]);
    assert!(control(&mut a, 'g').is_empty());
    assert!(a.notice.as_ref().unwrap().0.contains("no plan"));
}

#[test]
fn the_command_changes_the_plan_at_once_even_while_a_turn_works() {
    let mut a = with_plan(&["one", "two"]);
    a.on_front(FrontMsg::TurnStarted);
    typed(&mut a, "/plan remove 2 ");
    let actions = press(&mut a, KeyCode::Enter);
    assert_eq!(done(&mut a, &actions), Some(PersonChange::Remove(2)));
    typed(&mut a, "/plan done 9 ");
    assert!(press(&mut a, KeyCode::Enter).is_empty());
    assert!(a.notice.as_ref().unwrap().0.contains("no step 9"));
    typed(&mut a, "/plan nope ");
    assert!(matches!(press(&mut a, KeyCode::Enter).as_slice(), [Action::Explain(_)]));
}

fn step(text: &str) -> NewStep {
    NewStep { text: text.into(), ..NewStep::default() }
}

/// `before` after the agent did `change`.
fn by_agent(before: &WorkPlan, change: &AgentChange) -> Box<WorkPlan> {
    let mut plan = before.clone();
    plan.change_by_agent(change);
    Box::new(plan)
}

#[test]
fn a_key_meant_for_a_step_of_the_old_plan_changes_nothing_in_a_new_one() {
    let mut a = with_plan(&["one", "two"]);
    control(&mut a, 'o');
    press(&mut a, KeyCode::Down);
    let next = by_agent(&a.plan_panel.plan, &AgentChange { start: Some("Fix login".into()), user_asked: true, add: vec![step("find the bug"), step("delete old sessions")], ..AgentChange::default() });
    let meant = press(&mut a, KeyCode::Char('d'));
    let [Action::Plan(change)] = meant.as_slice() else { panic!("{meant:?}") };
    assert!(next.clone().change_by_person(change).is_err(), "the key was pressed before the new plan showed");
    a.on_front(FrontMsg::Plan(next));
    assert_eq!(a.plan_panel.selected(), None);
    assert!(press(&mut a, KeyCode::Char('d')).is_empty(), "and the next one is not for the plan");
    assert_eq!(a.editor.text(), "d");
}

#[test]
fn what_is_being_typed_into_a_step_outlives_the_step() {
    let mut a = with_plan(&[]);
    let first = by_agent(&WorkPlan::default(), &AgentChange { add: vec![step("one"), step("two")], ..AgentChange::default() });
    a.on_front(FrontMsg::PlanBegins(first.clone()));
    control(&mut a, 'o');
    press(&mut a, KeyCode::Down);
    press(&mut a, KeyCode::Char('e'));
    typed(&mut a, ", and");
    a.on_front(FrontMsg::Plan(by_agent(&first, &AgentChange { remove: vec![2], ..AgentChange::default() })));
    typed(&mut a, " docs");
    let sent = press(&mut a, KeyCode::Enter);
    assert!(matches!(&sent[..], [Action::Plan(PersonChange::Add { text, .. })] if text == "two, and docs"), "{sent:?}");
}

#[test]
fn a_change_that_is_refused_gives_the_typed_words_back() {
    let mut a = with_plan(&["one"]);
    control(&mut a, 'o');
    press(&mut a, KeyCode::Char('e'));
    typed(&mut a, " more");
    assert_eq!(press(&mut a, KeyCode::Enter).len(), 1);
    assert!(a.plan_panel.typing().is_none());
    a.plan_panel.refused();
    assert_eq!(a.plan_panel.typing().map(|t| t.editor.text().to_string()).as_deref(), Some("one more"));
}

#[test]
fn a_key_does_not_hit_the_step_that_slipped_under_the_selection() {
    let mut a = with_plan(&[]);
    let first = by_agent(&WorkPlan::default(), &AgentChange { add: vec![step("one"), step("two"), step("three")], ..AgentChange::default() });
    a.on_front(FrontMsg::PlanBegins(first.clone()));
    control(&mut a, 'o');
    press(&mut a, KeyCode::Down);
    a.on_front(FrontMsg::Plan(by_agent(&first, &AgentChange { remove: vec![2], ..AgentChange::default() })));
    assert!(press(&mut a, KeyCode::Char('d')).is_empty(), "meant for step 2");
    assert!(a.notice.is_some());
    assert!(matches!(press(&mut a, KeyCode::Char('d')).as_slice(), [Action::Plan(PersonChange::Remove(3))]));
}

#[test]
fn the_mode_a_session_starts_in_counts_as_the_one_before_plan() {
    let mut a = with_plan(&["one"]);
    let now = Instant::now();
    for (mode, after) in [(Mode::Ask, 0), (Mode::Edit, 500), (Mode::Plan, 700)] {
        a.plan_panel.note_mode(mode, now + std::time::Duration::from_millis(after));
    }
    assert_eq!(a.plan_panel.build_mode(Mode::Plan), Mode::Ask);
}
