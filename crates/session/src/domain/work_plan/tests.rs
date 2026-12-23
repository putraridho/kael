use super::*;

fn plan(texts: &[&str]) -> WorkPlan {
    let mut plan = WorkPlan::default();
    let out = plan.change_by_agent(&AgentChange { start: Some("Split the parser".into()), add: texts.iter().map(|t| new(t)).collect(), ..AgentChange::default() });
    assert_eq!(out.refused, Vec::<String>::new());
    plan
}

fn new(text: &str) -> NewStep {
    NewStep { text: text.into(), state: StepState::Todo }
}

fn set(id: u32, state: StepState) -> AgentChange {
    AgentChange { set: vec![SetStep { id, state, note: Some("why".into()) }], ..AgentChange::default() }
}

fn row(text: &str, state: StepState) -> PlanRow {
    PlanRow { text: text.into(), state, ..PlanRow::default() }
}

fn texts(plan: &WorkPlan) -> Vec<&str> {
    plan.steps.iter().map(|s| s.text.as_str()).collect()
}

fn ids(plan: &WorkPlan) -> Vec<u32> {
    plan.steps.iter().map(|s| s.id).collect()
}

#[test]
fn one_call_removes_edits_adds_and_ticks() {
    let mut p = plan(&["read it", "move the types", "write tests"]);
    let change = AgentChange { remove: vec![2], edit: vec![(3, "write tests for the reader".into())], add: vec![new("move the reader"), new("move the lexer")], after: Some(1), ..set(1, StepState::Done) };
    let out = p.change_by_agent(&change);
    assert_eq!((out.refused, out.changed), (Vec::new(), true));
    assert_eq!(texts(&p), ["read it", "move the reader", "move the lexer", "write tests for the reader"]);
    assert_eq!(ids(&p), [1, 4, 5, 3], "a removed step's number is not given again");
    assert_eq!(p.steps[0].state, StepState::Done);
}

#[test]
fn the_last_number_is_not_given_again_either() {
    let mut p = plan(&["one", "two"]);
    p.change_by_agent(&AgentChange { remove: vec![2], ..AgentChange::default() });
    p.change_by_agent(&AgentChange { add: vec![new("three")], ..AgentChange::default() });
    assert_eq!(ids(&p), [1, 3]);
}

#[test]
fn what_the_person_did_by_hand_stays() {
    let mut p = plan(&["one", "two", "three", "four"]);
    p.change_by_person(&PersonChange::Edit { id: 1, text: "one, my way".into() }).unwrap();
    p.change_by_person(&PersonChange::Remove(2)).unwrap();
    p.change_by_person(&PersonChange::Set { id: 3, state: StepState::Skipped }).unwrap();
    p.change_by_person(&PersonChange::Add { after: Some(1), text: "mine".into() }).unwrap();
    let change = AgentChange { remove: vec![5], edit: vec![(1, "one".into())], add: vec![new("Two.")], ..set(3, StepState::Done) };
    let out = p.change_by_agent(&change);
    assert_eq!((out.refused.len(), out.changed), (4, false), "{:?}", out.refused);
    assert_eq!(texts(&p), ["one, my way", "mine", "three", "four"]);
    assert_eq!(p.step(3).unwrap().state, StepState::Skipped);
    let out = p.change_by_agent(&AgentChange { user_asked: true, ..change });
    assert_eq!((out.refused.len(), out.changed), (0, true), "{:?}", out.refused);
    assert_eq!(texts(&p), ["one", "three", "four", "Two."]);
}

#[test]
fn the_agent_may_tick_a_step_the_person_wrote() {
    let mut p = plan(&["one"]);
    p.change_by_person(&PersonChange::Add { after: None, text: "mine".into() }).unwrap();
    assert_eq!(p.change_by_agent(&set(2, StepState::Done)).refused, Vec::<String>::new());
    assert_eq!(p.step(2).unwrap().state, StepState::Done);
}

#[test]
fn a_step_that_failed_or_is_done_cannot_be_hidden() {
    let mut p = plan(&["one", "two"]);
    p.change_by_agent(&set(1, StepState::Failed));
    p.change_by_agent(&set(2, StepState::Done));
    let out = p.change_by_agent(&AgentChange { remove: vec![1, 2], edit: vec![(2, "other work".into())], ..AgentChange::default() });
    assert_eq!((out.refused.len(), out.changed), (3, false));
    assert!(!p.finished(), "a failed step keeps the plan open");
    assert_eq!(p.tally(), "1 of 2 done, 1 failed");
}

#[test]
fn failing_and_skipping_need_a_reason() {
    let mut p = plan(&["one"]);
    for state in [StepState::Failed, StepState::Skipped] {
        let out = p.change_by_agent(&AgentChange { set: vec![SetStep { id: 1, state, note: Some("  ".into()) }], ..AgentChange::default() });
        assert!(out.refused[0].contains("needs a note"), "{:?}", out.refused);
    }
    assert_eq!(p.steps[0].state, StepState::Todo);
}

#[test]
fn only_a_merge_ticks_a_workers_step() {
    let mut p = plan(&["one", "two"]);
    p.give_to_worker(1, "w1-1");
    assert!(p.change_by_agent(&set(1, StepState::Done)).refused[0].contains("w1-1"));
    assert!(!p.change_by_agent(&AgentChange { start: Some("next".into()), ..AgentChange::default() }).changed, "a worker's step is not thrown away");
    p.worker_ended("w1-1", StepState::Doing, None);
    assert_eq!(p.step(1).unwrap().worker, Some(StepWorker { id: "w1-1".into(), ended: true }));
    p.worker_ended("w1-1", StepState::Done, None);
    assert_eq!((p.step(1).unwrap().state, p.step(1).unwrap().held_by()), (StepState::Done, None));
    p.worker_ended("w1-1", StepState::Todo, None);
    assert_eq!((p.step(1).unwrap().state, &p.step(1).unwrap().worker), (StepState::Todo, &None), "its merge was undone");
    p.give_to_worker(1, "w1-2");
    let todo = SetStep { id: 1, state: StepState::Todo, note: None };
    assert!(p.change_by_agent(&AgentChange { set: vec![todo], ..AgentChange::default() }).changed, "a worker that is gone lets go of its step");
    assert!(p.step(1).unwrap().worker.is_none());
}

#[test]
fn a_new_plan_takes_the_place_of_the_old_one() {
    let mut p = plan(&["one", "two"]);
    let before = p.clone();
    p.change_by_agent(&AgentChange { start: Some("Another job".into()), add: vec![new("one")], ..AgentChange::default() });
    assert_eq!((p.title.as_str(), ids(&p)), ("Another job", vec![1]));
    let diff = p.changes_since(Some(&before));
    assert!(diff.started && diff.removed.is_empty(), "{diff:?}");
}

#[test]
fn the_changes_since_the_last_message_are_named() {
    let mut p = plan(&["one", "two", "three"]);
    let before = p.clone();
    let change = AgentChange { remove: vec![1], edit: vec![(2, "two and a half".into())], add: vec![new("four")], ..set(3, StepState::Done) };
    p.change_by_agent(&change);
    assert_eq!(p.changes_since(Some(&before)), PlanDiff { started: false, added: vec![4], edited: vec![2], removed: vec!["one".into()] });
    assert!(p.changes_since(Some(&p)).is_empty());
    p.change_by_person(&PersonChange::Edit { id: 4, text: "mine".into() }).unwrap();
    p.change_by_person(&PersonChange::Remove(3)).unwrap();
    assert_eq!(p.changes_since(Some(&before)), PlanDiff { edited: vec![2], removed: vec!["one".into()], ..PlanDiff::default() }, "what the person did is no news to them");
}

#[test]
fn undo_unticks_and_redo_ticks_again() {
    let mut p = plan(&["one", "two", "three"]);
    p.change_by_agent(&set(1, StepState::Done));
    let before = p.clone();
    p.change_by_agent(&set(2, StepState::Done));
    p.change_by_person(&PersonChange::Set { id: 3, state: StepState::Done }).unwrap();
    let turn = p.states_moved_since(Some(&before));
    assert_eq!(turn.states, [(2, StepState::Todo)]);
    let redo = p.put_back(&turn);
    assert_eq!(p.steps.iter().map(|s| s.state).collect::<Vec<_>>(), [StepState::Done, StepState::Todo, StepState::Done]);
    p.put_back(&redo);
    assert_eq!(p.step(2).unwrap().state, StepState::Done);
    p.end();
    p.change_by_agent(&AgentChange { add: vec![new("other"), new("work")], ..AgentChange::default() });
    p.put_back(&redo);
    assert_eq!(p.count(StepState::Done), 0, "the next plan's steps are other steps");
}

#[test]
fn a_step_whose_merge_is_undone_is_to_do_again() {
    let mut p = plan(&["one"]);
    p.give_to_worker(1, "w1-1");
    p.worker_ended("w1-1", StepState::Doing, None);
    let before = p.clone();
    p.worker_ended("w1-1", StepState::Done, None);
    let redo = p.put_back(&p.states_moved_since(Some(&before)));
    let step = p.step(1).unwrap();
    assert_eq!((step.state, &step.worker), (StepState::Todo, &None), "its worker's work is gone too");
    p.put_back(&redo);
    assert_eq!(p.step(1).unwrap().state, StepState::Done);
}

#[test]
fn a_rewritten_list_keeps_numbers_and_what_the_person_did() {
    let mut p = plan(&["one", "two", "three", "four"]);
    p.change_by_person(&PersonChange::Remove(2)).unwrap();
    p.change_by_person(&PersonChange::Add { after: Some(3), text: "mine".into() }).unwrap();
    p.rewrite(&[row("Three", StepState::Todo), row("one", StepState::Done), row("two", StepState::Todo), row("five", StepState::Doing)]);
    assert_eq!(texts(&p), ["Three", "mine", "one", "five"]);
    assert_eq!(ids(&p), [3, 5, 1, 6]);
    assert_eq!(p.step(1).unwrap().state, StepState::Done);
}

#[test]
fn a_rewritten_list_does_not_hide_a_failure() {
    let mut p = plan(&["one", "two"]);
    p.change_by_agent(&set(1, StepState::Failed));
    p.rewrite(&[row("one", StepState::Todo), row("two", StepState::Done)]);
    assert_eq!(p.steps[0].state, StepState::Failed);
    p.rewrite(&[row("two", StepState::Done)]);
    assert_eq!(texts(&p), ["one", "two"]);
}

#[test]
fn a_list_about_something_else_is_another_plan() {
    let mut p = plan(&["one", "two"]);
    p.rewrite(&[row("paint", StepState::Todo), row("dry", StepState::Todo)]);
    assert_eq!((texts(&p), p.number), (vec!["paint", "dry"], 2));
    p.rewrite(&[]);
    assert_eq!(p.steps.len(), 2, "an empty list says nothing");
}

#[test]
fn a_step_is_one_clean_line() {
    let mut p = plan(&["a\n  b\u{1b}[31m c\t"]);
    assert_eq!(texts(&p), ["a b[31m c"]);
    p.change_by_person(&PersonChange::Edit { id: 1, text: "é".repeat(900) }).unwrap();
    assert_eq!(p.steps[0].text.chars().count(), STEP_CHARS);
    assert!(p.change_by_person(&PersonChange::Edit { id: 1, text: " \n ".into() }).is_err());
}

#[test]
fn a_plan_holds_so_many_steps() {
    let many: Vec<String> = (0..MOST_STEPS + 5).map(|n| format!("step {n}")).collect();
    let mut p = WorkPlan::default();
    let out = p.change_by_agent(&AgentChange { add: many.iter().map(|t| new(t)).collect(), ..AgentChange::default() });
    assert_eq!((p.steps.len(), out.refused.len()), (MOST_STEPS, 5));
}

#[test]
fn the_agent_is_told_once_what_the_person_did() {
    let mut p = plan(&["one", "two"]);
    p.change_by_person(&PersonChange::Edit { id: 1, text: "o".into() }).unwrap();
    p.change_by_person(&PersonChange::Edit { id: 1, text: "only".into() }).unwrap();
    p.change_by_person(&PersonChange::Move { id: 2, up: true }).unwrap();
    assert_eq!(p.take_untold(), ["changed step s1 to: only", "changed the order of the steps"]);
    assert!(p.take_untold().is_empty());
    assert_eq!(ids(&p), [2, 1]);
}
