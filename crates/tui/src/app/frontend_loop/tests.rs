use super::*;
use crossterm::event::KeyEvent;
use kael_approval::domain::mode::Mode;

#[test]
fn up_does_not_withdraw_a_message_already_taken_by_the_model() {
    let mut app = App::new(PathBuf::from("/nonexistent"), History::default(), Mode::Edit, "auto".into(), Vec::new());
    app.on_front(FrontMsg::TurnStarted);
    app.queue.extend(["still waiting".to_string(), "already taken".to_string()]);
    let (tx, mut rx) = mpsc::unbounded_channel();
    tx.send(FrontMsg::Steered("already taken".into())).unwrap();

    let actions = key_after_updates(&mut app, &mut rx, KeyEvent::new(KeyCode::Up, KeyModifiers::NONE), Instant::now());

    assert_eq!(app.editor.text(), "still waiting");
    assert!(app.queue.is_empty());
    assert!(matches!(actions.as_slice(), [Action::TakeBack(text)] if text == "still waiting"));
}

#[test]
fn ctrl_c_withdraws_each_waiting_message_before_stopping() {
    let mut app = App::new(PathBuf::from("/nonexistent"), History::default(), Mode::Edit, "auto".into(), Vec::new());
    app.on_front(FrontMsg::TurnStarted);
    app.queue.extend(["waiting".to_string(), "already taken".to_string(), "waiting".to_string()]);
    let (tx, mut rx) = mpsc::unbounded_channel();
    tx.send(FrontMsg::Steered("already taken".into())).unwrap();

    let actions = key_after_updates(&mut app, &mut rx, KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL), Instant::now());

    assert!(app.queue.is_empty());
    assert!(matches!(actions.as_slice(), [Action::Unsteer(first), Action::Unsteer(second), Action::Print(_), Action::Stop] if first == "waiting" && second == "waiting"));
}

#[test]
fn a_problem_stays_in_the_conversation_as_well_as_the_footer() {
    let mut app = App::new(PathBuf::from("/nonexistent"), History::default(), Mode::Edit, "auto".into(), Vec::new());
    let action = problem_action(&mut app, "line 3: unknown key \x1b]0;x\x07`hyper-q`", Style::off());
    assert!(app.notice.as_ref().is_some_and(|(n, _)| n.contains("unknown key")), "the footer says it for a moment");
    match action {
        Action::Print(line) => assert_eq!(line, "\u{2717} line 3: unknown key `hyper-q`", "kept, marked and cleaned"),
        _ => panic!("the problem is printed"),
    }
}
