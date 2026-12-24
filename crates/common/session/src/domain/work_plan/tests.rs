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
    assert_eq!((p.title.as_str(), ids(&p)), ("Another job", vec![3]));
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
    assert_eq!(turn.states, [StoodAt { id: 2, state: StepState::Todo, note: None }]);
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
    assert_eq!(p.tell(), ["changed step s1 to: only", "changed the order of the steps"]);
    assert!(p.tell().is_empty());
    assert_eq!(ids(&p), [2, 1]);
}

#[test]
fn what_the_agent_was_told_in_a_turn_that_failed_is_told_again() {
    let mut p = plan(&["one", "two"]);
    p.change_by_person(&PersonChange::Remove(1)).unwrap();
    let told = p.tell_again();
    p.change_by_person(&PersonChange::Set { id: 2, state: StepState::Done }).unwrap();
    assert_eq!(p.tell(), ["set step s2 to done"], "the tool tells only what is new since");
    assert_eq!((told.len(), p.tell_again()), (1, vec![told[0].clone(), "set step s2 to done".into()]));
    p.heard();
    assert!(p.tell_again().is_empty());
}

#[test]
fn the_steps_of_the_next_plan_have_other_ids() {
    let mut p = plan(&["one", "two"]);
    p.change_by_agent(&AgentChange { start: Some("Next".into()), add: vec![new("three")], ..AgentChange::default() });
    assert_eq!(ids(&p), [3]);
    p.end();
    p.change_by_agent(&AgentChange { add: vec![new("four")], ..AgentChange::default() });
    assert_eq!(ids(&p), [4], "who still speaks of s3 changes nothing");
}

#[test]
fn a_new_plan_takes_back_neither_a_failure_nor_the_persons_own_steps_unasked() {
    let next = |asked| AgentChange { start: Some("Next".into()), add: vec![new("one")], user_asked: asked, ..AgentChange::default() };
    let mut failed = plan(&["one"]);
    failed.change_by_agent(&set(1, StepState::Failed));
    let out = failed.change_by_agent(&next(false));
    assert!(!out.changed && out.refused[0].contains("s1") && out.refused[0].contains("failed"), "{out:?}");
    assert!(failed.change_by_agent(&next(true)).changed);
    let mut cut = plan(&["one", "two"]);
    cut.change_by_person(&PersonChange::Remove(1)).unwrap();
    let out = cut.change_by_agent(&next(false));
    assert!(out.refused[0].contains("the user removed that step"), "{out:?}");
}

#[test]
fn a_whole_other_list_keeps_what_failed() {
    let mut p = plan(&["one", "two", "three"]);
    p.change_by_agent(&set(1, StepState::Done));
    p.change_by_agent(&set(2, StepState::Failed));
    p.rewrite(&[row("look at the log", StepState::Todo)]);
    let left: Vec<&str> = p.steps.iter().map(|s| s.text.as_str()).collect();
    assert_eq!(left, ["two", "look at the log"]);
}

#[test]
fn what_the_person_said_of_a_step_outlives_its_worker() {
    let mut p = plan(&["one", "two"]);
    p.change_by_person(&PersonChange::Set { id: 1, state: StepState::Skipped }).unwrap();
    p.give_to_worker(1, "w1-1");
    assert_eq!((p.steps[0].state, &p.steps[0].worker), (StepState::Skipped, &None));
    p.give_to_worker(2, "w1-2");
    p.change_by_person(&PersonChange::Set { id: 2, state: StepState::Skipped }).unwrap();
    p.worker_ended("w1-2", StepState::Done, None);
    assert_eq!((p.steps[1].state, &p.steps[1].worker), (StepState::Skipped, &None));
}

#[test]
fn undo_leaves_a_running_worker_its_step_and_brings_a_reason_back() {
    let mut p = plan(&["one", "two"]);
    let before = p.clone();
    p.give_to_worker(1, "w1-1");
    p.put_back(&p.states_moved_since(Some(&before)));
    assert!(p.steps[0].held_by().is_some(), "undo stops no worker");
    p.change_by_agent(&set(2, StepState::Failed));
    let failed = p.clone();
    p.change_by_agent(&set(2, StepState::Done));
    p.put_back(&p.states_moved_since(Some(&failed)));
    assert_eq!((p.steps[1].state, &p.steps[1].note), (StepState::Failed, &failed.steps[1].note));
}

#[test]
fn characters_that_hide_or_turn_text_around_are_left_out() {
    let p = plan(&["safe \u{202e}gnp.exe\u{202c} \u{200b}x"]);
    assert_eq!(p.steps[0].text, "safe gnp.exe x");
}

#[test]
fn a_list_that_names_a_step_twice_does_not_grow() {
    let mut p = WorkPlan::default();
    let list = [row("Run tests", StepState::Done), row("Fix it", StepState::Done), row("Run tests", StepState::Done), row("Commit", StepState::Doing)];
    p.rewrite(&list);
    let once = p.clone();
    p.rewrite(&list);
    assert_eq!((p.steps.len(), &p), (4, &once));
}

#[test]
fn a_step_the_person_sets_back_to_do_is_done_again_by_the_agent() {
    let mut p = plan(&["one", "two"]);
    for state in [StepState::Done, StepState::Todo] {
        p.change_by_person(&PersonChange::Set { id: 1, state }).unwrap();
    }
    p.tell_again();
    assert_eq!(p.change_by_agent(&set(1, StepState::Done)).refused, [""; 0]);
    p.change_by_person(&PersonChange::Set { id: 1, state: StepState::Todo }).unwrap();
    p.tell_again();
    p.rewrite(&[PlanRow { id: Some(1), ..row("one", StepState::Done) }, row("two", StepState::Todo)]);
    assert_eq!(p.steps[0].state, StepState::Done);
}

#[test]
fn a_row_of_a_step_the_person_took_out_does_not_bring_it_back() {
    let named = |id, text: &str| PlanRow { id: Some(id), ..row(text, StepState::Doing) };
    let mut p = plan(&["one", "two"]);
    p.change_by_person(&PersonChange::Remove(2)).unwrap();
    p.rewrite(&[named(1, "one"), named(2, "two in the new module")]);
    assert_eq!(texts(&p), ["one"]);
    p.change_by_person(&PersonChange::Clear).unwrap();
    p.rewrite(&[named(1, "one"), named(2, "two")]);
    assert!(p.is_empty(), "nor the whole plan");
}

#[test]
fn steps_that_differ_in_a_symbol_are_two() {
    let mut p = WorkPlan::default();
    let added = p.change_by_agent(&AgentChange { add: vec![new("Port the C++ client"), new("Port the C client"), new("port the `C` client.")], ..AgentChange::default() });
    assert_eq!((texts(&p).len(), added.refused.len()), (2, 1));
}

#[test]
fn a_copy_for_another_conversation_has_no_worker_at_it() {
    let mut p = plan(&["one", "two"]);
    p.give_to_worker(1, "w1");
    let copy = p.for_another_conversation();
    assert_eq!((copy.steps[0].state, &copy.steps[0].worker), (StepState::Todo, &None));
}

#[test]
fn what_the_person_does_while_the_agent_works_stands_against_an_old_list() {
    let named = |id, text: &str, state| PlanRow { id: Some(id), ..row(text, state) };
    let mut p = plan(&["one", "two", "three"]);
    p.change_by_agent(&set(1, StepState::Done));
    p.tell_again();
    p.change_by_person(&PersonChange::Set { id: 1, state: StepState::Todo }).unwrap();
    p.change_by_person(&PersonChange::Move { id: 3, up: true }).unwrap();
    assert_eq!(p.change_by_agent(&set(1, StepState::Done)).refused.len(), 1, "it has not heard yet");
    let block = [named(1, "one", StepState::Done), named(2, "two", StepState::Done), named(3, "three", StepState::Todo)];
    p.rewrite(&block);
    assert_eq!((ids(&p), p.steps[0].state), (vec![1, 3, 2], StepState::Todo));
    assert_eq!(p.put_back(&StepStates { plan: p.number, states: vec![StoodAt { id: 1, state: StepState::Done, note: None }] }).states, []);
    assert_eq!(p.change_by_agent(&AgentChange { remove: vec![1], ..AgentChange::default() }).refused.len(), 1);
    p.tell_again();
    p.rewrite(&block);
    assert_eq!((ids(&p), p.steps[0].state), (vec![1, 2, 3], StepState::Done), "now it has");
}

#[test]
fn an_id_the_agent_was_not_shown_is_a_word() {
    let s3 = PlanRow { id: Some(3), whole: "s3 sync the assets".into(), ..row("sync the assets", StepState::Todo) };
    let mut p = plan(&["one", "two", "three"]);
    p.change_by_person(&PersonChange::Clear).unwrap();
    p.rewrite_as_shown(&[s3], &mut Shown::default());
    assert_eq!(texts(&p), ["s3 sync the assets"]);
}

#[test]
fn a_list_in_the_old_words_means_the_step_the_person_reworded_or_took_out() {
    let mut p = plan(&["one", "two", "three"]);
    let mut shown = Shown::of(&p);
    p.change_by_person(&PersonChange::Edit { id: 1, text: "uno".into() }).unwrap();
    p.change_by_person(&PersonChange::Edit { id: 2, text: "dos".into() }).unwrap();
    p.change_by_person(&PersonChange::Remove(2)).unwrap();
    let list = [row("one", StepState::Done), row("two", StepState::Todo), row("four", StepState::Todo)];
    p.rewrite_as_shown(&list, &mut shown);
    assert_eq!((texts(&p), p.steps[0].state), (vec!["uno", "four"], StepState::Done));
    p.change_by_person(&PersonChange::Edit { id: 4, text: "cuatro".into() }).unwrap();
    p.rewrite_as_shown(&list, &mut shown);
    assert_eq!(texts(&p), ["uno", "cuatro"], "also one it wrote itself");
}

#[test]
fn merged_work_ticks_a_step_ticked_and_unticked_by_hand() {
    let mut p = plan(&["one", "two"]);
    p.give_to_worker(1, "w1-1");
    p.give_to_worker(2, "w1-2");
    for state in [StepState::Done, StepState::Todo] {
        p.change_by_person(&PersonChange::Set { id: 1, state }).unwrap();
    }
    p.change_by_person(&PersonChange::Set { id: 2, state: StepState::Skipped }).unwrap();
    p.worker_ended("w1-1", StepState::Done, None);
    p.worker_ended("w1-2", StepState::Done, None);
    assert_eq!((p.steps[0].state, p.steps[1].state), (StepState::Done, StepState::Skipped));
}
