use super::*;
use crate::app::screen_state::{Away, Need, QuestionRoom};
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

/// `code`, long enough after what is on screen that it is meant for it.
fn press(a: &mut App, code: KeyCode) -> Vec<Action> {
    press_after(a, code, Duration::from_secs(1))
}

fn press_after(a: &mut App, code: KeyCode, wait: Duration) -> Vec<Action> {
    a.note_question(Instant::now());
    a.on_key(key(code), Instant::now() + wait)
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
    a.agent_view.as_mut().unwrap().peek = Some(WorkerView { id: id.into(), steps: Vec::new(), scroll: 0, question, stop_asked: None });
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
        send(&mut a, "/worker zz");
        send(&mut a, old);
        assert!(said(&a, "is now /agents"), "{old}, also right after another note: {:?}", a.notice);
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
    a.workers_are(false, Instant::now());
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
    read(&mut a, "w7-1", 4);
    assert!(press_after(&mut a, KeyCode::Char('y'), Duration::from_millis(100)).is_empty(), "too soon to be meant for it");
    let out = press(&mut a, KeyCode::Char('n'));
    assert!(matches!(out.as_slice(), [Action::Pilot { worker, message: PilotMessage::Answer { question: 4, allow: false } }] if worker == "w7-1"), "{out:?}");
    assert!(said(&a, "w1: refused"));
    assert!(press_after(&mut a, KeyCode::Char('n'), Duration::from_millis(1100)).is_empty() && a.editor.is_empty(), "one press too many is no message");
    assert!(press_after(&mut a, KeyCode::Char('y'), Duration::from_secs(5)).is_empty(), "it cannot be answered twice");
    assert!(a.agent_answered.contains_key("w7-1"), "and it is not read again while the worker still has it up");
    let mut workers = a.workers.clone();
    workers[0].asks = None;
    a.set_workers(workers, Instant::now());
    assert!(a.agent_answered.is_empty(), "a later question may have the same number");
}

#[test]
fn y_answers_only_what_the_person_could_read_and_only_where_the_cursor_is() {
    let mut a = app();
    open(&mut a);
    read(&mut a, "w7-1", 4);
    a.question_room = QuestionRoom { cut: true, ..Default::default() };
    let t = Instant::now() + Duration::from_secs(1);
    let ms = Duration::from_millis;
    a.note_question(Instant::now());
    let y = |a: &mut App, at: Instant| {
        a.note_question(at);
        a.on_key(key(KeyCode::Char('y')), at)
    };
    assert!(y(&mut a, t).is_empty());
    assert_eq!(a.worker_view.as_ref().map(|v| v.id.as_str()), Some("w7-1"), "it opens, to be read whole");
    a.worker_view.as_mut().unwrap().question = Some(PilotQuestion { number: 4, tool: "Bash".into(), detail: "rm -rf target".into() });
    let room = |from| QuestionRoom { cut: true, all: 50, width: 78, from, page: 20, covered: false };
    a.note_question(t);
    a.question_drawn(room(0));
    for held in 1..40 {
        assert!(y(&mut a, t + ms(held * 40)).is_empty(), "a key held down allows nothing");
    }
    assert!(y(&mut a, t + ms(3000)).is_empty() && said(&a, "read all of it first"), "its end was not on the screen");
    let from = |a: &App| a.asking_worker.as_ref().unwrap().from;
    for _ in 0..5 {
        a.on_key(key(KeyCode::PageDown), t + ms(3100));
    }
    assert_eq!(from(&a), 20, "many presses before one frame skip nothing");
    a.question_drawn(room(20));
    a.on_key(key(KeyCode::PageDown), t + ms(3200));
    assert_eq!(from(&a), 30, "never past the end");
    let mut wider = a.question_room;
    (wider.width, wider.all, wider.from) = (150, 25, 5);
    a.question_drawn(wider);
    assert!(y(&mut a, t + ms(3300)).is_empty(), "other rows at another width, and the first ones not seen");
    a.question_drawn(room(0));
    a.question_drawn(room(20));
    a.question_drawn(room(30));
    a.question_drawn(QuestionRoom { covered: true, ..room(30) });
    assert!(y(&mut a, Instant::now()).is_empty(), "something hid it a moment ago");
    a.on_key(key(KeyCode::Up), t + ms(3400));
    assert_eq!(from(&a), 29);
    assert_eq!(a.worker_view.as_ref().unwrap().scroll, 0, "the question scrolls, not the steps");
    assert_eq!(y(&mut a, t + ms(3500)).len(), 1, "it was read to its end");
    let mut a = app();
    open(&mut a);
    read(&mut a, "w7-1", 4);
    press(&mut a, KeyCode::Down);
    assert!(press(&mut a, KeyCode::Char('y')).is_empty());
    assert_eq!(a.editor.text(), "y", "a worker that asks nothing takes no answer");
}

#[test]
fn a_key_meant_for_a_card_over_the_list_never_answers_a_worker() {
    let mut a = app();
    open(&mut a);
    read(&mut a, "w7-1", 4);
    let (reply, _answer) = std::sync::mpsc::channel();
    a.on_front(crate::console::front::FrontMsg::Confirm { question: "undo?".into(), reply });
    a.note_question(Instant::now());
    a.confirm = None;
    assert!(press_after(&mut a, KeyCode::Char('y'), Duration::from_millis(150)).is_empty(), "the second of two quick presses");
    assert_eq!(press(&mut a, KeyCode::Char('y')).len(), 1);
}

#[test]
fn s_stops_a_running_worker_when_it_is_pressed_again_while_the_warning_shows() {
    let mut a = app();
    open(&mut a);
    let s = |a: &mut App, at: Instant| a.on_key(key(KeyCode::Char('s')), at);
    let t = Instant::now();
    let ms = Duration::from_millis;
    assert!(s(&mut a, t).is_empty() && said(&a, "press s again"));
    for held in 1..40 {
        assert!(s(&mut a, t + ms(held * 50)).is_empty(), "a key held down is one press");
    }
    assert!(s(&mut a, t + ms(1950) + NOTICE_FOR).is_empty(), "the warning is gone, so it asks again");
    press(&mut a, KeyCode::Down);
    assert!(a.notice.is_none(), "and so is what it was about");
    assert!(s(&mut a, t + ms(10_000)).is_empty(), "another worker asks again");
    let out = s(&mut a, t + ms(11_000));
    assert!(matches!(out.as_slice(), [Action::Pilot { worker, message: PilotMessage::Stop }] if worker == "w7-2"), "{out:?}");
}

#[test]
fn a_sentence_typed_on_the_list_is_a_message_and_reaches_no_worker() {
    for line in ["use the class from main", "stop using the class", "please pass yes"] {
        let mut a = app();
        open(&mut a);
        let mut at = Instant::now();
        for c in line.chars() {
            at += Duration::from_millis(120);
            assert!(a.on_key(key(KeyCode::Char(c)), at).is_empty(), "{line}: {c}");
        }
        assert_eq!(a.editor.text(), line);
        assert_eq!(submitted(&a.on_key(key(KeyCode::Enter), at)), Some(line));
        assert!(a.agent_view.is_none(), "the chat shows the answer");
    }
}

#[test]
fn a_second_enter_after_the_one_that_opened_the_list_turns_nothing() {
    let mut a = app();
    a.fullscreen = true;
    send(&mut a, "/agents");
    assert_eq!(at(&a), &At::Switch);
    assert!(press_after(&mut a, KeyCode::Enter, Duration::from_millis(150)).is_empty());
    assert_eq!(submitted(&press(&mut a, KeyCode::Enter)), Some("/agents on"));
    a.workers_are(false, Instant::now());
    assert!(a.orchestrate, "the session may still say off for a moment");
    assert!(press(&mut a, KeyCode::Enter).is_empty(), "one change at a time");
    a.workers_are(true, Instant::now());
    assert_eq!(submitted(&press(&mut a, KeyCode::Enter)), Some("/agents off"));
    a.workers_are(true, Instant::now() + Duration::from_secs(3));
    assert!(a.orchestrate, "a session that did not do it is believed in the end");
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
    press(&mut a, KeyCode::Char('/'));
    a.on_paste("zz\n");
    assert_eq!((a.agent_view.as_ref().unwrap().find.as_str(), at(&a)), ("finishedzz", &At::Nothing));
    assert!(press(&mut a, KeyCode::Enter).is_empty() && press(&mut a, KeyCode::Enter).is_empty(), "nothing is found, so Enter turns nothing");
    press(&mut a, KeyCode::Esc);
    assert_eq!(at(&a), &on("w7-1"));
    assert_eq!(a.agent_view.as_ref().unwrap().listed(&a.workers).len(), 3);
    press(&mut a, KeyCode::Esc);
    assert!(a.agent_view.is_none());
}

#[test]
fn a_paste_opens_the_box() {
    let mut a = app();
    open(&mut a);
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

#[test]
fn enter_on_the_start_of_an_old_name_runs_the_row_the_menu_shows() {
    for typed_so_far in ["/work", "/orch", "/agentv"] {
        let mut a = app();
        a.fullscreen = true;
        assert!(send(&mut a, typed_so_far).is_empty(), "{typed_so_far}");
        assert!(a.agent_view.is_some(), "{typed_so_far}: {:?}", a.notice);
    }
}

#[test]
fn a_worker_opened_from_the_list_keeps_the_question_the_list_showed() {
    let mut a = app();
    open(&mut a);
    read(&mut a, "w7-1", 4);
    press(&mut a, KeyCode::Enter);
    assert!(press_after(&mut a, KeyCode::Char('y'), Duration::ZERO).is_empty() && a.editor.is_empty(), "too soon, and no text for the box");
    assert_eq!(press(&mut a, KeyCode::Char('y')).len(), 1);
    a.open_worker("w7-2");
    assert!(a.worker_view.as_ref().unwrap().question.is_none(), "another worker's question stays its own");
    a.open_worker("w7-1");
    assert!(a.worker_view.as_ref().unwrap().question.is_none(), "what was answered does not come back");
}
