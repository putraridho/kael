use super::*;

#[test]
fn enter_sends_and_shift_or_alt_enter_or_ctrl_j_or_backslash_adds_a_line() {
    let mut a = app();
    typed(&mut a, "one");
    a.on_key(with(KeyCode::Enter, KeyModifiers::SHIFT), Instant::now());
    typed(&mut a, "two");
    a.on_key(with(KeyCode::Enter, KeyModifiers::ALT), Instant::now());
    a.on_key(with(KeyCode::Char('j'), KeyModifiers::CONTROL), Instant::now());
    typed(&mut a, "three\\");
    a.on_key(key(KeyCode::Enter), Instant::now());
    typed(&mut a, "four");
    let out = a.on_key(key(KeyCode::Enter), Instant::now());
    assert_eq!(submitted(&out), Some("one\ntwo\n\nthree\nfour"));
    assert!(a.editor.is_empty());
}

#[test]
fn a_message_the_model_took_into_the_turn_leaves_the_queue() {
    let mut a = app();
    a.on_front(FrontMsg::TurnStarted);
    a.queue.extend(["first".to_string(), "second".to_string()]);
    a.on_front(FrontMsg::Steered("first".into()));
    assert_eq!(a.queue.iter().cloned().collect::<Vec<_>>(), vec!["second".to_string()]);
    a.on_front(FrontMsg::Steered("other".into()));
    assert_eq!(a.queue.len(), 1);
}

#[test]
fn typing_during_a_turn_queues_and_esc_stops_sending_the_text_first() {
    let mut a = app();
    a.on_front(FrontMsg::TurnStarted);
    typed(&mut a, "later");
    assert!(matches!(a.on_key(key(KeyCode::Enter), Instant::now()).as_slice(), [Action::Steer(t)] if t == "later"));
    typed(&mut a, "now");
    let out = a.on_key(key(KeyCode::Esc), Instant::now());
    assert!(matches!(out.as_slice(), [Action::Stop]));
    assert_eq!(a.queue.iter().cloned().collect::<Vec<_>>(), vec!["now".to_string(), "later".to_string()]);
}

#[test]
fn ctrl_c_stops_a_turn_and_drops_the_queue_and_twice_on_an_empty_box_exits() {
    let mut a = app();
    let ctrl_c = with(KeyCode::Char('c'), KeyModifiers::CONTROL);
    a.on_front(FrontMsg::TurnStarted);
    a.queue.push_back("queued".into());
    let out = a.on_key(ctrl_c, Instant::now());
    assert!(matches!(out.as_slice(), [Action::Unsteer(text), Action::Print(_), Action::Stop] if text == "queued"));
    assert!(a.queue.is_empty());
    a.on_front(FrontMsg::TurnEnded);
    a.ending = false;

    typed(&mut a, "draft");
    assert!(a.on_key(ctrl_c, Instant::now()).is_empty());
    assert!(a.editor.is_empty(), "the first Ctrl-C clears the text");
    let t = Instant::now();
    assert!(a.on_key(ctrl_c, t).is_empty());
    assert_eq!(a.notice.as_ref().map(|n| n.0.as_str()), Some("Press Ctrl-C again to exit"));
    assert!(matches!(a.on_key(ctrl_c, t + Duration::from_millis(500)).as_slice(), [Action::Quit]));
}

#[test]
fn up_browses_history_and_down_comes_back() {
    let mut a = app();
    typed(&mut a, "draft");
    a.on_key(key(KeyCode::Up), Instant::now());
    assert_eq!(a.editor.text(), "older message");
    a.on_key(key(KeyCode::Down), Instant::now());
    assert_eq!(a.editor.text(), "draft");
}

#[test]
fn up_takes_the_last_queued_message_back_into_the_box() {
    let mut a = app();
    a.on_front(FrontMsg::TurnStarted);
    typed(&mut a, "first");
    a.on_key(key(KeyCode::Enter), Instant::now());
    typed(&mut a, "second");
    a.on_key(key(KeyCode::Enter), Instant::now());
    assert_eq!(a.queue.iter().cloned().collect::<Vec<_>>(), vec!["first".to_string(), "second".to_string()]);

    let out = a.on_key(key(KeyCode::Up), Instant::now());
    assert!(matches!(out.as_slice(), [Action::TakeBack(t)] if t == "second"), "{out:?}");
    assert_eq!(a.editor.text(), "second", "↑ pops the newest queued message");
    assert_eq!(a.queue.iter().cloned().collect::<Vec<_>>(), vec!["first".to_string()]);

    a.on_key(with(KeyCode::Char('u'), KeyModifiers::CONTROL), Instant::now());
    a.on_key(key(KeyCode::Up), Instant::now());
    assert_eq!(a.editor.text(), "first");
    assert!(a.queue.is_empty());

    a.on_key(with(KeyCode::Char('u'), KeyModifiers::CONTROL), Instant::now());
    a.on_key(key(KeyCode::Up), Instant::now());
    assert_eq!(a.editor.text(), "second");
}

#[test]
fn a_message_already_sent_to_the_turn_goes_back_to_the_queue_and_says_so() {
    let mut a = app();
    a.on_front(FrontMsg::TurnStarted);
    typed(&mut a, "first");
    a.on_key(key(KeyCode::Enter), Instant::now());
    typed(&mut a, "second");
    a.on_key(key(KeyCode::Enter), Instant::now());
    let out = a.on_key(key(KeyCode::Up), Instant::now());
    let [Action::TakeBack(text)] = out.as_slice() else { panic!("{out:?}") };

    a.already_sent(text.clone());

    assert_eq!(a.editor.text(), "", "the box is left empty, not holding a copy that would run twice");
    assert_eq!(a.queue.iter().cloned().collect::<Vec<_>>(), vec!["first".to_string(), "second".to_string()], "back where it was");
    assert!(a.notice.as_ref().is_some_and(|(n, _)| n.contains("can't be taken back")));
}

#[test]
fn a_draft_in_the_box_is_not_thrown_away_for_a_queued_message() {
    let mut a = app();
    a.on_front(FrontMsg::TurnStarted);
    a.queue.push_back("queued".into());
    typed(&mut a, "draft");
    a.on_key(key(KeyCode::Up), Instant::now());
    assert_eq!(a.editor.text(), "older message", "↑ is history while the box has a draft");
    assert_eq!(a.queue.len(), 1);
}

#[test]
fn shift_tab_cycles_the_mode() {
    let mut a = app();
    let out = a.on_key(key(KeyCode::BackTab), Instant::now());
    assert!(matches!(out.as_slice(), [Action::Mode(Mode::Plan)]), "edit → plan");
}

#[test]
fn a_question_mark_on_an_empty_box_opens_the_cheat_sheet_but_is_text_elsewhere() {
    let mut a = app();
    assert_eq!(submitted(&a.on_key(key(KeyCode::Char('?')), Instant::now())), Some("/keys"));
    let mut b = app();
    typed(&mut b, "why?");
    assert_eq!(b.editor.text(), "why?");
}

#[test]
fn alt_o_opens_the_link_from_the_last_answer() {
    let mut a = app();
    let alt_o = with(KeyCode::Char('o'), KeyModifiers::ALT);
    assert!(a.on_key(alt_o, Instant::now()).is_empty());
    assert_eq!(a.notice.as_ref().map(|n| n.0.as_str()), Some("No link in the last answer."));
    a.last_answer = Some("See https://example.com/docs for details.".into());
    let out = a.on_key(alt_o, Instant::now());
    assert!(matches!(out.as_slice(), [Action::Open(url)] if url == "https://example.com/docs"), "{out:?}");
}

#[test]
fn vim_mode_moves_and_edits_in_normal_mode_and_sends_on_enter() {
    let mut a = app();
    a.vim = Some(Vim::default());
    typed(&mut a, "hello");
    a.on_key(key(KeyCode::Esc), Instant::now());
    typed(&mut a, "0x");
    assert_eq!(a.editor.text(), "ello");
    typed(&mut a, "A!");
    assert_eq!(a.editor.text(), "ello!");
    a.on_key(key(KeyCode::Esc), Instant::now());
    assert_eq!(submitted(&a.on_key(key(KeyCode::Enter), Instant::now())), Some("ello!"));
}

#[test]
fn a_user_binding_beats_the_default_and_runs_its_action() {
    let mut a = app();
    a.keymap = Keymap::parse("ctrl-o = clear\nf2 = quit\n").0;
    let out = a.on_key(with(KeyCode::Char('o'), KeyModifiers::CONTROL), Instant::now());
    assert!(matches!(out.as_slice(), [Action::ClearScreen]));
    assert!(matches!(a.on_key(key(KeyCode::F(2)), Instant::now()).as_slice(), [Action::Quit]));
}

#[test]
fn paste_keeps_its_lines_in_one_message() {
    let mut a = app();
    a.on_paste("line one\nline two");
    let out = a.on_key(key(KeyCode::Enter), Instant::now());
    assert_eq!(submitted(&out), Some("line one\nline two"));
}

#[test]
fn esc_while_a_team_works_asks_what_to_stop_first() {
    let mut a = app();
    a.fullscreen = true;
    a.on_front(FrontMsg::TurnStarted);
    a.workers = vec![WorkerChip { id: "w7-1".into(), provider: "codex".into(), running: true, ..Default::default() }];
    let now = Instant::now();
    assert!(a.on_key(key(KeyCode::Esc), now).is_empty());
    assert_eq!(a.stop_menu, Some(0));
    a.on_key(key(KeyCode::Down), now);
    a.on_key(key(KeyCode::Down), now);
    assert!(a.on_key(key(KeyCode::Enter), now).is_empty());
    assert_eq!(a.stop_menu, None);
    a.on_key(key(KeyCode::Esc), now);
    assert!(matches!(a.on_key(key(KeyCode::Esc), now).as_slice(), [Action::Stop]));
    assert_eq!(a.stop_menu, None);
    a.on_front(FrontMsg::TurnStarted);
    a.on_key(key(KeyCode::Esc), now);
    assert!(matches!(a.on_key(key(KeyCode::Enter), now).as_slice(), [Action::Stop]));
    a.on_key(key(KeyCode::Esc), now);
    a.on_front(FrontMsg::TurnEnded);
    assert_eq!(a.stop_menu, None);
    a.on_front(FrontMsg::TurnStarted);
    a.workers[0].running = false;
    assert!(matches!(a.on_key(key(KeyCode::Esc), now).as_slice(), [Action::Stop]));
}

#[test]
fn everything_stops_only_when_it_is_picked() {
    let mut a = app();
    a.fullscreen = true;
    a.on_front(FrontMsg::TurnStarted);
    a.workers = vec![WorkerChip { id: "w7-1".into(), provider: "codex".into(), running: true, ..Default::default() }];
    let now = Instant::now();
    a.on_key(key(KeyCode::Esc), now);
    a.on_key(key(KeyCode::Down), now);
    assert!(matches!(a.on_key(key(KeyCode::Enter), now).as_slice(), [Action::Stop, Action::StopWorkers]));
}

#[test]
fn esc_without_a_turn_offers_to_stop_the_workers_that_go_on() {
    let now = Instant::now();
    let team = || vec![WorkerChip { id: "w7-1".into(), provider: "codex".into(), running: true, ..Default::default() }];
    let mut a = app();
    a.fullscreen = true;
    assert!(a.on_key(key(KeyCode::Esc), now).is_empty() && a.stop_menu.is_none(), "nothing runs");
    a.workers = team();
    a.on_key(key(KeyCode::Esc), now);
    assert_eq!(a.stop_menu, Some(0));
    assert!(a.on_key(key(KeyCode::Esc), now).is_empty() && a.stop_menu.is_none(), "esc closes it");
    a.on_key(key(KeyCode::Esc), now);
    assert!(matches!(a.on_key(key(KeyCode::Enter), now).as_slice(), [Action::StopWorkers]));

    let mut inline = app();
    inline.workers = team();
    assert!(inline.on_key(key(KeyCode::Esc), now).is_empty() && inline.stop_menu.is_none());
    assert!(inline.notice.as_ref().unwrap().0.contains("esc again stops the worker"));
    assert!(matches!(inline.on_key(key(KeyCode::Esc), now).as_slice(), [Action::StopWorkers]));
    inline.on_key(key(KeyCode::Esc), now);
    assert!(inline.on_key(key(KeyCode::Esc), now + Duration::from_secs(60)).is_empty(), "a later esc asks again");
}

#[test]
fn quitting_as_a_turn_ends_waits_until_it_is_noted_and_a_second_press_does_not() {
    let ctrl_d = with(KeyCode::Char('d'), KeyModifiers::CONTROL);
    let mut a = app();
    a.on_front(FrontMsg::TurnStarted);
    a.on_front(FrontMsg::TurnEnded);
    assert!(a.on_key(ctrl_d, Instant::now()).is_empty(), "the turn is not noted yet");
    assert!(a.quit_after_turn, "Kael quits once it is");
    let next_part = a.on_front(FrontMsg::TurnStarted);
    assert!(matches!(next_part.as_slice(), [Action::Stop]), "a command's next part does not run");
    a.on_front(FrontMsg::TurnEnded);
    assert!(matches!(a.on_key(ctrl_d, Instant::now()).as_slice(), [Action::Quit]));

    let mut a = app();
    assert!(matches!(a.on_key(ctrl_d, Instant::now()).as_slice(), [Action::Quit]));
}

#[test]
fn esc_with_workers_and_submit_clear_plan_auto() {
    let now = Instant::now();
    let team = || vec![WorkerChip { id: "w7-1".into(), provider: "codex".into(), running: true, ..Default::default() }];

    let mut fs = app();
    fs.fullscreen = true;
    fs.plan_auto = true;
    fs.workers = team();
    fs.on_key(key(KeyCode::Esc), now);
    assert_eq!(fs.stop_menu, Some(0));
    assert!(!fs.plan_auto);

    let mut inline = app();
    inline.plan_auto = true;
    inline.workers = team();
    inline.on_key(key(KeyCode::Esc), now);
    assert!(!inline.plan_auto);

    for line in ["/compact", "/init", "/review", "!echo hi"] {
        let mut a = app();
        a.plan_auto = true;
        a.clear_plan_auto_on_submit(line);
        assert!(!a.plan_auto, "{line} should clear plan_auto");
    }

    let project = kael_testkit::scratch_dir::unique_scratch_dir("plan-auto", "init");
    std::fs::write(project.join("AGENTS.md"), "rules").unwrap();
    for (line, goes_on) in [("/init", true), ("/init edit", true), ("/memory", true), ("/init update", false)] {
        let mut a = app();
        a.project = project.clone();
        a.plan_auto = true;
        a.clear_plan_auto_on_submit(line);
        assert_eq!(a.plan_auto, goes_on, "{line} where there are instructions");
    }
    let _ = std::fs::remove_dir_all(project);
}

#[test]
fn the_start_of_memory_runs_its_choice_and_never_a_plain_init() {
    for (line, sent) in [("/me", "/memory"), ("/mem", "/memory"), ("/memory", "/memory"), ("/ini", "/init"), ("/init", "/init")] {
        let mut a = app();
        typed(&mut a, line);
        assert_eq!(a.menu.as_ref().and_then(|m| m.current()).expect("a row").label, "/init", "{line}");
        let actions = a.on_key(key(KeyCode::Enter), Instant::now());
        assert!(matches!(actions.as_slice(), [Action::Submit(ran)] if ran == sent), "{line}");
    }
}
