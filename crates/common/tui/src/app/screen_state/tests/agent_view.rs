use super::*;
use crate::app::screen_state::{Away, Need};
use crate::views::agent_view::At;
use kael_orchestration::domain::worker_pilot::{PilotMessage, PilotQuestion};

fn wk(id: &str, running: bool, asks: bool) -> WorkerChip {
    WorkerChip { id: id.into(), provider: "codex".into(), model: "gpt".into(), running, asks: asks.then(|| crate::app::screen_state::Asked { tool: "Bash".into(), detail: "rm -rf target".into(), answers_in_ms: None }), ..Default::default() }
}

fn open(a: &mut App) {
    a.fullscreen = true;
    a.orchestrate = true;
    a.workers = vec![wk("w7-1", true, true), wk("w7-2", true, false), wk("w7-3", false, false)];
    send(a, "/agents");
}

fn send(a: &mut App, line: &str) -> Vec<Action> {
    typed(a, line);
    a.on_key(key(KeyCode::Enter), Instant::now())
}

fn press(a: &mut App, code: KeyCode) -> Vec<Action> {
    a.on_key(key(code), Instant::now())
}

fn at(a: &App) -> &At {
    &a.agent_view.as_ref().expect("the list is open").at
}

fn on(id: &str) -> At {
    At::Worker(id.into())
}

/// What the loop reads for the selected worker.
fn read(a: &mut App, id: &str, number: u64) {
    let question = Some(PilotQuestion { number, tool: "Bash".into(), detail: "rm -rf target".into() });
    a.agent_view.as_mut().unwrap().peek = Some(WorkerView { id: id.into(), steps: Vec::new(), scroll: 0, question, answered: None, stop_asked: None });
}

fn said(a: &App, what: &str) -> bool {
    a.notice.as_ref().is_some_and(|(n, _)| n.contains(what))
}

#[test]
fn agents_opens_the_list_on_who_needs_you_and_outside_the_full_screen_the_session_prints_it() {
    let mut a = app();
    a.workers = vec![wk("w7-1", true, true)];
    let out = send(&mut a, "/agents");
    assert_eq!(submitted(&out), Some("/agents"));
    assert!(a.agent_view.is_none());
    open(&mut a);
    assert_eq!(at(&a), &on("w7-1"));
    assert!(a.notice.is_none(), "nothing to say about the name that was typed");
}

#[test]
fn the_names_it_took_over_open_it_and_say_its_name() {
    for old in ["/workers", "/workflows", "/agentview s:needs", "/orchestration", "/worker", "/orchestrate"] {
        let mut a = app();
        a.fullscreen = true;
        assert!(send(&mut a, old).is_empty(), "{old}");
        assert!(a.agent_view.is_some(), "{old}");
        assert!(said(&a, "is now /agents"), "{old}: {:?}", a.notice);
    }
    let mut a = app();
    a.fullscreen = true;
    assert_eq!(submitted(&send(&mut a, "/orchestrate off")), Some("/orchestrate off"), "the session turns it off");
    assert!(a.agent_view.is_none());
}

#[test]
fn arrows_move_enter_opens_the_worker_and_esc_comes_back_to_the_list() {
    let mut a = app();
    open(&mut a);
    press(&mut a, KeyCode::Down);
    assert_eq!(at(&a), &on("w7-2"));
    press(&mut a, KeyCode::Enter);
    assert_eq!(a.worker_view.as_ref().map(|v| v.id.as_str()), Some("w7-2"));
    assert!(!a.agents_have_keys(), "what is typed now goes to the worker");
    press(&mut a, KeyCode::Right);
    press(&mut a, KeyCode::Esc);
    assert_eq!(at(&a), &on("w7-3"), "back on the worker that was watched last");
    press(&mut a, KeyCode::Esc);
    assert!(a.agent_view.is_none());
}

#[test]
fn the_switch_is_above_the_workers_and_enter_or_space_turns_it() {
    let mut a = app();
    open(&mut a);
    press(&mut a, KeyCode::Up);
    assert_eq!(at(&a), &At::Switch);
    assert_eq!(submitted(&press(&mut a, KeyCode::Enter)), Some("/agents off"));
    assert!(!a.orchestrate, "it shows at once");
    assert_eq!(submitted(&press(&mut a, KeyCode::Char(' '))), Some("/agents on"));
    assert!(a.agent_view.is_some(), "and the list stays");
    press(&mut a, KeyCode::Down);
    assert!(press(&mut a, KeyCode::Char(' ')).is_empty() && a.orchestrate, "on a worker, space turns nothing");
}

#[test]
fn y_and_n_answer_the_question_on_screen_once() {
    let mut a = app();
    open(&mut a);
    assert!(press(&mut a, KeyCode::Char('y')).is_empty(), "its question is not on screen yet");
    assert!(said(&a, "isn't asking"));
    read(&mut a, "w7-1", 4);
    let out = press(&mut a, KeyCode::Char('n'));
    assert!(matches!(out.as_slice(), [Action::Pilot { worker, message: PilotMessage::Answer { question: 4, allow: false } }] if worker == "w7-1"), "{out:?}");
    assert!(press(&mut a, KeyCode::Char('y')).is_empty(), "it cannot be answered twice");
    a.open_worker("w7-1");
    assert_eq!(a.worker_view.as_ref().unwrap().answered, Some(4), "nor in the worker's own view");
}

#[test]
fn y_never_answers_for_a_worker_that_is_not_selected() {
    let mut a = app();
    open(&mut a);
    read(&mut a, "w7-1", 4);
    press(&mut a, KeyCode::Down);
    assert!(press(&mut a, KeyCode::Char('y')).is_empty());
}

#[test]
fn s_stops_a_running_worker_when_it_is_pressed_twice_in_a_row() {
    let mut a = app();
    open(&mut a);
    assert!(press(&mut a, KeyCode::Char('s')).is_empty());
    assert!(said(&a, "press s again"));
    press(&mut a, KeyCode::Down);
    assert!(press(&mut a, KeyCode::Char('s')).is_empty(), "another worker asks again");
    let out = press(&mut a, KeyCode::Char('s'));
    assert!(matches!(out.as_slice(), [Action::Pilot { worker, message: PilotMessage::Stop }] if worker == "w7-2"), "{out:?}");
    press(&mut a, KeyCode::End);
    press(&mut a, KeyCode::Char('s'));
    assert!(press(&mut a, KeyCode::Char('s')).is_empty() && said(&a, "only a worker that runs"));
}

#[test]
fn slash_finds_as_you_type_enter_keeps_it_and_esc_shows_all_before_it_closes() {
    let mut a = app();
    open(&mut a);
    press(&mut a, KeyCode::Char('/'));
    typed(&mut a, "Finished");
    assert_eq!(at(&a), &on("w7-3"), "the cursor goes to what is listed");
    assert!(a.editor.is_empty(), "none of it went to the box");
    press(&mut a, KeyCode::Enter);
    assert!(!a.agent_view.as_ref().unwrap().finding);
    press(&mut a, KeyCode::Esc);
    assert_eq!(a.agent_view.as_ref().unwrap().listed(&a.workers).len(), 3);
    press(&mut a, KeyCode::Esc);
    assert!(a.agent_view.is_none());
}

#[test]
fn letters_the_list_does_not_know_go_nowhere_and_a_paste_opens_the_box() {
    let mut a = app();
    open(&mut a);
    press(&mut a, KeyCode::Char('x'));
    assert!(a.editor.is_empty() && a.agent_view.is_some());
    a.on_paste("fix the parser");
    assert!(!a.agents_have_keys(), "the box has the keys while something is in it");
    assert_eq!(submitted(&press(&mut a, KeyCode::Enter)), Some("fix the parser"));
    assert!(a.agent_view.is_none(), "the chat shows the answer");
}

#[test]
fn a_command_typed_in_a_worker_that_was_opened_from_the_list_goes_to_the_chat() {
    let mut a = app();
    open(&mut a);
    press(&mut a, KeyCode::Enter);
    assert_eq!(submitted(&send(&mut a, "/status")), Some("/status"));
    assert!(a.worker_view.is_none() && a.agent_view.is_none());
    open(&mut a);
    press(&mut a, KeyCode::Enter);
    send(&mut a, "/agents");
    assert!(a.worker_view.is_none(), "/agents in a worker goes back to the list");
    assert_eq!(at(&a), &on("w7-1"));
}

#[test]
fn a_card_takes_the_keys_from_the_list() {
    let mut a = app();
    open(&mut a);
    let (reply, _answer) = std::sync::mpsc::channel();
    a.on_front(crate::console::front::FrontMsg::Confirm { question: "undo?".into(), reply });
    press(&mut a, KeyCode::Down);
    assert_eq!(at(&a), &on("w7-1"));
}

#[test]
fn closing_the_list_ends_what_it_said_about_the_time_away_but_not_a_question() {
    let mut a = app();
    open(&mut a);
    let mut workers = a.workers.clone();
    for w in &mut workers {
        w.away = Some(if w.running { Away::KeptRunning } else { Away::Finished });
    }
    a.set_workers(workers.clone(), Instant::now());
    assert_eq!(a.needs_you().len(), 3, "the list still marks them while it is open");
    press(&mut a, KeyCode::Esc);
    a.set_workers(workers, Instant::now());
    let left: Vec<&str> = a.needs_you().iter().map(|n| match n { Need::Asks(w, _) | Need::Away(w, _) => w.id.as_str() }).collect();
    assert_eq!(left, ["w7-1"]);
}
