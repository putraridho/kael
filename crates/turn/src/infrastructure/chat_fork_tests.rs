use super::*;
use kael_session::domain::turn_record::{TurnShown, CALL_BACK_MARK};
use kael_session::domain::work_plan::{PersonChange, StepState};
use kael_session::infrastructure::session_file::{new_session_file, project_key};
use kael_shared::ProviderId;
use kael_testkit::temp_folder::Dir;

fn turn(prompt: &str, asked_ms: u64) -> TurnRecord {
    TurnRecord { prompt: prompt.into(), provider: ProviderId::Claude, model: "m".into(), reply: "done".into(), tools: vec![], ok: true, shown: TurnShown { asked_ms, ..TurnShown::default() } }
}

/// A chat called "Port it" with `turns`, saved in `state`.
fn chat(state: &Path, project: &Path, turns: &[TurnRecord]) -> PathBuf {
    let mut sessions = Sessions::new();
    turns.iter().for_each(|t| sessions.record(t.clone()));
    sessions.set_name(Some("Port it"));
    let saved = SavedSession { project: project_key(project), saved_ms: 1_000, sessions, current: None, mode: Some(kael_approval::domain::mode::Mode::Ask) };
    session_file::save(state, &new_session_file(state, project, 1_000), &saved, None).unwrap().key
}

fn until(ms: u64) -> ForkEnd {
    ForkEnd { until_ms: Some(ms), one_runs: false }
}

const ALL: ForkEnd = ForkEnd { until_ms: None, one_runs: false };

fn prompts(key: &Path) -> Vec<String> {
    session_file::load_moved(key).unwrap().sessions.log().iter().map(|r| r.prompt.clone()).collect()
}

#[test]
fn a_copy_ends_where_the_next_message_was_asked_and_the_chat_stays() {
    let (state, project) = (Dir::new(), Dir::new());
    let called_back = format!("{CALL_BACK_MARK} ended");
    let key = chat(state.path(), project.path(), &[turn("one", 10), turn(&called_back, 12), turn("two", 20), turn("three", 30)]);
    let before = session_file::revision(&key);

    let copy = fork_chat_in(state.path(), &key, until(19)).unwrap();
    assert_eq!((copy.title.as_str(), copy.turns, &copy.project), ("Port it (fork)", 2, &PathBuf::from(project_key(project.path()))));
    assert_eq!(prompts(&copy.path), ["one", called_back.as_str()]);
    let saved = session_file::load_moved(&copy.path).unwrap();
    assert_eq!((saved.mode, saved.sessions.session_id(ProviderId::Claude)), (Some(kael_approval::domain::mode::Mode::Ask), None));

    let whole = fork_chat_in(state.path(), &key, ALL).unwrap();
    assert_eq!((whole.title.as_str(), whole.turns), ("Port it (fork 2)", 4));
    let running = fork_chat_in(state.path(), &whole.path, until(40)).unwrap();
    assert_eq!((running.title.as_str(), running.turns), ("Port it (fork 3)", 4), "the turn asked then isn't saved yet");

    assert_eq!((prompts(&key).len(), session_file::revision(&key)), (4, before), "the chat it was made from is as it was");
    assert!(fork_chat_in(state.path(), &key, until(10)).is_err(), "there is nothing before the first");
    assert!(fork_chat_in(state.path(), Path::new("/gone.json"), ALL).is_err());
}

#[test]
fn a_copy_begins_with_the_plan_as_it_was_there() {
    let (state, project) = (Dir::new(), Dir::new());
    let key = chat(state.path(), project.path(), &[turn("one", 10), turn("two", 20)]);
    let conversation = key.file_stem().unwrap().to_str().unwrap().to_string();
    let plans = super::super::plan_tool::saved_plans(state.path()).unwrap();
    let step = |text: &str| plans.change(&conversation, &mut |plan| plan.change_by_person(&PersonChange::Add { after: None, text: text.into() }).unwrap()).unwrap();
    plans.note_turn(&conversation, 10).unwrap();
    step("first");
    plans.note_turn(&conversation, 20).unwrap();
    step("second");
    plans.note_turn(&conversation, 30).unwrap();
    plans.change(&conversation, &mut |plan| plan.steps[0].state = StepState::Done).unwrap();

    let there = |end: ForkEnd| {
        let copy = fork_chat_in(state.path(), &key, end).unwrap();
        let plan = plans.load(copy.path.file_stem().unwrap().to_str().unwrap()).unwrap().unwrap_or_default();
        plan.steps.iter().map(|s| (s.text.clone(), s.state == StepState::Done)).collect::<Vec<_>>()
    };
    let steps = |all: &[(&str, bool)]| all.iter().map(|(t, done)| (t.to_string(), *done)).collect::<Vec<_>>();
    assert_eq!(there(until(15)), steps(&[("first", false)]));
    assert_eq!(there(ForkEnd { until_ms: Some(30), one_runs: true }), steps(&[("first", false), ("second", false)]), "as the turn that runs found it");
    let now = steps(&[("first", true), ("second", false)]);
    assert_eq!((there(ALL), there(until(30))), (now.clone(), now), "no model had a turn after the last one");
}
