use super::*;

fn ask(always: bool) -> (ApprovalAsk, oneshot::Receiver<AnswerKey>) {
    let (reply, rx) = oneshot::channel();
    let ask = ApprovalAsk {
        tool: "Bash".into(),
        notes: Vec::new(),
        lines: vec!["cargo test".into()],
        always: always.then(|| "Bash(cargo test:*)".to_string()),
        note: None,
        reply,
    };
    (ask, rx)
}

#[test]
fn the_approval_card_answers_by_number_letter_arrows_or_esc() {
    for (keys, expected) in [
        (vec![key(KeyCode::Char('1'))], AnswerKey::Yes),
        (vec![key(KeyCode::Char('2'))], AnswerKey::Always),
        (vec![key(KeyCode::Char('3'))], AnswerKey::No),
        (vec![key(KeyCode::Char('a'))], AnswerKey::Always),
        (vec![key(KeyCode::Esc)], AnswerKey::No),
        (vec![key(KeyCode::Right), key(KeyCode::Enter)], AnswerKey::Always),
        (vec![key(KeyCode::Left), key(KeyCode::Enter)], AnswerKey::No),
        (vec![key(KeyCode::Down), key(KeyCode::Enter)], AnswerKey::Yes),
        (vec![key(KeyCode::Up), key(KeyCode::Down), key(KeyCode::Down), key(KeyCode::Enter)], AnswerKey::Yes),
        (vec![with(KeyCode::Char('c'), KeyModifiers::CONTROL)], AnswerKey::Interrupt),
    ] {
        let mut a = app();
        let (q, mut rx) = ask(true);
        a.on_front(FrontMsg::Approval(Box::new(q)));
        let later = Instant::now() + CARD_GRACE;
        for k in keys {
            a.on_key(k, later);
        }
        assert_eq!(rx.try_recv().ok(), Some(expected));
        assert!(a.approval.is_none());
    }
}

#[test]
fn without_always_on_offer_a_and_2_do_not_save_a_rule() {
    let mut a = app();
    let (q, mut rx) = ask(false);
    a.on_front(FrontMsg::Approval(Box::new(q)));
    let later = Instant::now() + CARD_GRACE;
    a.on_key(key(KeyCode::Char('a')), later);
    assert!(rx.try_recv().is_err(), "a is not an answer");
    a.on_key(key(KeyCode::Char('2')), later);
    assert_eq!(rx.try_recv().ok(), Some(AnswerKey::No), "2 is the second choice: No");
}

#[test]
fn keys_typed_ahead_never_answer_a_card_that_just_appeared_but_ctrl_c_stops() {
    let mut a = app();
    let (q, mut rx) = ask(true);
    a.on_front(FrontMsg::Approval(Box::new(q)));
    a.on_key(key(KeyCode::Enter), Instant::now());
    a.on_key(key(KeyCode::Char('y')), Instant::now());
    assert!(rx.try_recv().is_err() && a.approval.is_some(), "Enter or y right away is typing ahead");
    a.on_key(with(KeyCode::Char('c'), KeyModifiers::CONTROL), Instant::now());
    assert_eq!(rx.try_recv().ok(), Some(AnswerKey::Interrupt));
}

#[test]
fn a_withdrawn_question_is_dropped_and_the_key_goes_to_the_box() {
    let mut a = app();
    let (q, rx) = ask(true);
    a.on_front(FrontMsg::Approval(Box::new(q)));
    drop(rx);
    typed(&mut a, "y");
    assert!(a.approval.is_none());
    assert_eq!(a.editor.text(), "y");
}

#[test]
fn a_confirm_defaults_to_no_and_takes_y() {
    let mut a = app();
    let (reply, rx) = std_mpsc::channel();
    a.on_front(FrontMsg::Confirm { question: "Revert 2 files?".into(), reply });
    a.on_key(key(KeyCode::Char('y')), Instant::now());
    assert!(rx.try_recv().is_err(), "a letter typed before it could be read is no answer");
    a.on_key(key(KeyCode::Enter), Instant::now() + CARD_GRACE);
    assert_eq!(rx.try_recv().ok(), Some(false));
    let (reply, rx) = std_mpsc::channel();
    a.on_front(FrontMsg::Confirm { question: "Revert?".into(), reply });
    a.on_key(key(KeyCode::Char('y')), Instant::now() + CARD_GRACE);
    assert_eq!(rx.try_recv().ok(), Some(true));
}

#[test]
fn a_command_typed_over_an_approval_does_not_answer_it() {
    let mut a = app();
    a.on_front(FrontMsg::TurnStarted);
    let (q, mut rx) = ask(true);
    a.on_front(FrontMsg::Approval(Box::new(q)));
    typed(&mut a, "/mode auto");
    assert!(a.command_over_card && rx.try_recv().is_err(), "the box is back, and the a of auto is no answer");
    assert!(matches!(a.on_key(key(KeyCode::Enter), Instant::now()).as_slice(), [Action::RunNow(line)] if line == "/mode auto"));
    assert!(!a.command_over_card, "and the question is back after it");
    typed(&mut a, "/mo");
    a.on_key(key(KeyCode::Esc), Instant::now());
    assert!(!a.command_over_card && a.editor.is_empty() && rx.try_recv().is_err(), "esc drops the command, not the question");
    a.on_key(key(KeyCode::Char('y')), Instant::now() + CARD_GRACE);
    assert_eq!(rx.try_recv(), Ok(AnswerKey::Yes));
}

#[test]
fn an_approval_that_comes_while_a_command_is_typed_waits_behind_it() {
    let mut a = app();
    a.on_front(FrontMsg::TurnStarted);
    typed(&mut a, "/mode ");
    let (q, mut rx) = ask(true);
    a.on_front(FrontMsg::Approval(Box::new(q)));
    for c in "auto".chars() {
        a.on_key(key(KeyCode::Char(c)), Instant::now() + CARD_GRACE);
    }
    assert_eq!((a.editor.text(), rx.try_recv().is_err()), ("/mode auto", true));
}

#[test]
fn a_draft_waits_while_a_command_is_typed_over_an_approval() {
    for (vim, last) in [(false, KeyCode::Enter), (true, KeyCode::Enter), (false, KeyCode::Esc), (true, KeyCode::Esc)] {
        let mut a = app();
        a.on_front(FrontMsg::TurnStarted);
        typed(&mut a, "then update the changelog");
        if vim {
            let mut normal = crate::input::vim::Vim::default();
            normal.mode = crate::input::vim::VimMode::Normal;
            a.vim = Some(normal);
        }
        let (q, mut rx) = ask(true);
        a.on_front(FrontMsg::Approval(Box::new(q)));
        for c in "/new".chars() {
            a.on_key(key(KeyCode::Char(c)), Instant::now() + CARD_GRACE);
        }
        assert_eq!((a.editor.text(), rx.try_recv().is_err()), ("/new", true), "vim {vim}");
        let out = a.on_key(key(last), Instant::now() + CARD_GRACE);
        assert_eq!(out.iter().any(|x| matches!(x, Action::Stop)), last == KeyCode::Enter, "vim {vim}");
        assert_eq!((a.editor.text(), rx.try_recv().is_err()), ("then update the changelog", true), "vim {vim}, {last:?}");
    }
}

#[test]
fn shift_tab_cycles_the_mode_over_an_approval() {
    let mut a = app();
    a.on_front(FrontMsg::TurnStarted);
    let (q, mut rx) = ask(true);
    a.on_front(FrontMsg::Approval(Box::new(q)));
    let next = a.mode.next();
    assert!(matches!(a.on_key(key(KeyCode::BackTab), Instant::now()).as_slice(), [Action::Mode(m)] if *m == next));
    assert!(rx.try_recv().is_err() && a.approval.is_some());
}

#[test]
fn a_command_pasted_over_an_approval_goes_into_the_box() {
    let mut a = app();
    a.on_front(FrontMsg::TurnStarted);
    let (q, mut rx) = ask(true);
    a.on_front(FrontMsg::Approval(Box::new(q)));
    a.on_paste("yes, do it");
    assert!(a.editor.is_empty() && !a.command_over_card);
    a.on_paste("/mode auto");
    a.on_key(key(KeyCode::Enter), Instant::now() + CARD_GRACE);
    assert!(rx.try_recv().is_err() && a.approval.is_some(), "Enter sent the command");
}
