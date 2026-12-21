use super::*;
use kael_approval::domain::question::{Answer, Question, QuestionOption, QuestionRequest};

fn question(text: &str, multi: bool) -> Question {
    let option = |l: &str| QuestionOption { value: l.into(), label: l.into(), description: format!("about {l}") };
    Question { id: text.into(), allow_other: true, header: "Pick".into(), text: text.into(), options: vec![option("A"), option("B"), option("C")], multi_select: multi }
}

/// Opens the card for `questions`; the returned time is past the grace period.
fn ask(a: &mut App, questions: Vec<Question>) -> (oneshot::Receiver<Vec<Answer>>, Instant) {
    let (reply, rx) = oneshot::channel();
    a.on_front(FrontMsg::Questions { request: QuestionRequest { id: "q".into(), questions, input: Default::default() }, reply });
    (rx, Instant::now() + CARD_GRACE)
}

fn press(a: &mut App, now: Instant, code: KeyCode) {
    a.on_key(key(code), now);
}

fn type_text(a: &mut App, now: Instant, text: &str) {
    for c in text.chars() {
        press(a, now, KeyCode::Char(c));
    }
}

#[test]
fn a_number_key_picks_a_single_choice_at_once() {
    let mut a = app();
    a.editor.set("my draft");
    let (mut rx, now) = ask(&mut a, vec![question("Which?", false)]);
    assert!(a.asking.is_some());
    press(&mut a, now, KeyCode::Char('2'));
    assert_eq!(rx.try_recv().unwrap(), vec![Answer::label("B")]);
    assert!(a.asking.is_none());
    assert_eq!(a.editor.text(), "my draft", "the message box is untouched");
}

#[test]
fn arrows_and_enter_pick_a_single_choice_and_the_cursor_wraps() {
    let mut a = app();
    let (mut rx, now) = ask(&mut a, vec![question("Which?", false)]);
    press(&mut a, now, KeyCode::Up); // wraps to "Other"
    assert_eq!(a.asking.as_ref().unwrap().cursor, 3);
    press(&mut a, now, KeyCode::Down); // and back to the first
    press(&mut a, now, KeyCode::Down);
    press(&mut a, now, KeyCode::Down);
    press(&mut a, now, KeyCode::Enter);
    assert_eq!(rx.try_recv().unwrap(), vec![Answer::label("C")]);
}

#[test]
fn space_toggles_a_multiple_choice_and_enter_sends_the_labels_in_option_order() {
    let mut a = app();
    let (mut rx, now) = ask(&mut a, vec![question("Which?", true)]);
    press(&mut a, now, KeyCode::Char('3')); // C on, the cursor is on it
    press(&mut a, now, KeyCode::Up);
    press(&mut a, now, KeyCode::Char(' ')); // B on
    assert!(rx.try_recv().is_err(), "toggling answers nothing");
    press(&mut a, now, KeyCode::Char('1'));
    press(&mut a, now, KeyCode::Char('1')); // toggled twice: off again
    press(&mut a, now, KeyCode::Enter);
    assert_eq!(rx.try_recv().unwrap(), vec![Answer::Picked { labels: vec!["B".into(), "C".into()], other: None }]);
}

#[test]
fn enter_on_a_multiple_choice_with_nothing_on_does_nothing() {
    let mut a = app();
    let (mut rx, now) = ask(&mut a, vec![question("Which?", true)]);
    press(&mut a, now, KeyCode::Enter);
    assert!(rx.try_recv().is_err());
    assert!(a.asking.is_some());
}

#[test]
fn the_other_row_takes_free_text() {
    let mut a = app();
    let (mut rx, now) = ask(&mut a, vec![question("Which?", false)]);
    press(&mut a, now, KeyCode::Char('4'));
    assert!(a.asking.as_ref().unwrap().typing);
    type_text(&mut a, now, "my own");
    a.on_paste(" idea");
    press(&mut a, now, KeyCode::Enter);
    assert_eq!(rx.try_recv().unwrap(), vec![Answer::other("my own idea")]);
}

#[test]
fn other_text_mixes_with_toggled_labels_and_empty_text_is_not_an_answer() {
    let mut a = app();
    let (mut rx, now) = ask(&mut a, vec![question("Which?", true)]);
    press(&mut a, now, KeyCode::Char('1'));
    press(&mut a, now, KeyCode::Char('4'));
    press(&mut a, now, KeyCode::Enter); // empty text: back to the list
    assert!(!a.asking.as_ref().unwrap().typing);
    assert!(!a.asking.as_ref().unwrap().is_on(3));
    press(&mut a, now, KeyCode::Char('4'));
    type_text(&mut a, now, "more");
    press(&mut a, now, KeyCode::Enter); // kept, the choice goes on
    assert!(rx.try_recv().is_err());
    assert!(a.asking.as_ref().unwrap().is_on(3));
    press(&mut a, now, KeyCode::Enter);
    assert_eq!(rx.try_recv().unwrap(), vec![Answer::Picked { labels: vec!["A".into()], other: Some("more".into()) }]);
}

#[test]
fn escape_while_typing_goes_back_to_the_list_and_escape_there_declines() {
    let mut a = app();
    let (mut rx, now) = ask(&mut a, vec![question("Which?", false)]);
    press(&mut a, now, KeyCode::Char('4'));
    type_text(&mut a, now, "x");
    press(&mut a, now, KeyCode::Esc);
    assert!(a.asking.is_some() && !a.asking.as_ref().unwrap().typing);
    assert!(rx.try_recv().is_err());
    press(&mut a, now, KeyCode::Esc);
    assert_eq!(rx.try_recv().unwrap(), vec![Answer::Declined]);
    assert!(a.asking.is_none());
}

#[test]
fn questions_are_asked_in_order_and_answered_together() {
    let mut a = app();
    let (mut rx, now) = ask(&mut a, vec![question("One?", false), question("Two?", true), question("Three?", false)]);
    press(&mut a, now, KeyCode::Char('1'));
    assert_eq!(a.asking.as_ref().unwrap().at, 1);
    assert_eq!(a.asking.as_ref().unwrap().question().text, "Two?");
    assert!(rx.try_recv().is_err(), "nothing is sent before the last answer");
    press(&mut a, now, KeyCode::Char('2'));
    press(&mut a, now, KeyCode::Enter);
    press(&mut a, now, KeyCode::Char('4'));
    type_text(&mut a, now, "free");
    press(&mut a, now, KeyCode::Enter);
    assert_eq!(rx.try_recv().unwrap(), vec![Answer::label("A"), Answer::Picked { labels: vec!["B".into()], other: None }, Answer::other("free")]);
}

#[test]
fn ctrl_c_cancels_and_stops_the_turn_and_a_withdrawal_leaves_no_answer() {
    let mut a = app();
    let (mut rx, now) = ask(&mut a, vec![question("Which?", false)]);
    let actions = a.on_key(with(KeyCode::Char('c'), KeyModifiers::CONTROL), now);
    assert!(actions.iter().any(|x| matches!(x, Action::Stop)));
    assert_eq!(rx.try_recv().unwrap(), vec![Answer::Cancelled]);
    assert!(a.asking.is_none());

    let (mut rx, _) = ask(&mut a, vec![question("Which?", false)]);
    a.on_front(FrontMsg::QuestionsGone);
    assert!(a.asking.is_none());
    assert!(rx.try_recv().is_err());
}

#[test]
fn a_choice_sends_its_value_and_other_is_absent_when_forbidden() {
    let mut a = app();
    let mut q = question("Which?", false);
    q.allow_other = false;
    q.options[0].value = "stable-value".into();
    let (mut rx, now) = ask(&mut a, vec![q]);
    press(&mut a, now, KeyCode::Char('4'));
    assert!(!a.asking.as_ref().unwrap().typing);
    press(&mut a, now, KeyCode::Char('1'));
    assert_eq!(rx.try_recv().unwrap(), vec![Answer::label("stable-value")]);
}

#[test]
fn typing_ahead_cannot_answer_before_the_grace_period() {
    let mut a = app();
    let (mut rx, now) = ask(&mut a, vec![question("Which?", false)]);
    a.on_key(key(KeyCode::Char('1')), now - CARD_GRACE);
    assert!(rx.try_recv().is_err());
    assert!(a.asking.is_some());
}

#[test]
fn the_end_of_the_turn_takes_the_card_away() {
    let mut a = app();
    let (_rx, _) = ask(&mut a, vec![question("Which?", false)]);
    a.on_front(FrontMsg::TurnEnded);
    assert!(a.asking.is_none());
}
