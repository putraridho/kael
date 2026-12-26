use super::*;

/// `text` sent with Enter while a turn works.
fn sent_during_a_turn(a: &mut App, text: &str) -> Vec<Action> {
    a.on_front(FrontMsg::TurnStarted);
    typed(a, text);
    a.on_key(key(KeyCode::Enter), Instant::now())
}

#[test]
fn a_message_waits_in_the_queue_and_a_command_runs_at_once() {
    let mut a = app();
    assert!(matches!(sent_during_a_turn(&mut a, "and the tests").as_slice(), [Action::Steer(t)] if t == "and the tests"));
    for line in ["/status", "/model", "/model codex", "/mode plan", "/doctor"] {
        assert!(matches!(sent_during_a_turn(&mut a, line).as_slice(), [Action::RunNow(t)] if t == line), "{line}");
    }
    for line in ["/help", "/keys"] {
        assert!(matches!(sent_during_a_turn(&mut a, line).as_slice(), [Action::Explain(t)] if t == line), "{line}");
    }
    assert_eq!(a.queue.iter().cloned().collect::<Vec<_>>(), vec!["and the tests".to_string()], "no command joined the queue");
}

#[test]
fn a_new_conversation_stops_the_turn_first_and_drops_what_was_meant_for_the_old_one() {
    let mut a = app();
    sent_during_a_turn(&mut a, "and the tests");
    let out = sent_during_a_turn(&mut a, "/clear");
    assert!(matches!(out.as_slice(), [Action::Unsteer(_), Action::Print(said), Action::Stop] if said.contains("dropped 1 queued message (they were for this conversation")), "{out:?}");
    assert!(a.queue.is_empty());
    assert_eq!(a.after_stop, ["/clear"]);
}

#[test]
fn an_undo_stops_the_turn_first_and_keeps_the_queue() {
    let mut a = app();
    sent_during_a_turn(&mut a, "and the tests");
    assert!(matches!(sent_during_a_turn(&mut a, "/undo").as_slice(), [Action::RunNow(_)]), "a copy looks first whether there is something to undo");
    assert!(matches!(a.on_front(FrontMsg::Submit("/undo".into())).as_slice(), [Action::Stop]));
    assert_eq!((a.after_stop.len(), a.queue.len()), (1, 1));
}

#[test]
fn what_a_command_beside_the_turn_makes_for_the_session_goes_on_as_if_typed() {
    let mut a = app();
    assert!(matches!(a.on_front(FrontMsg::Submit("written in /edit".into())).as_slice(), [Action::Submit(_)]));
    a.on_front(FrontMsg::TurnStarted);
    a.on_front(FrontMsg::Submit("written in /edit".into()));
    assert_eq!(a.queue, ["written in /edit"]);
    assert!(matches!(a.on_front(FrontMsg::Submit("/resume 2".into())).as_slice(), [.., Action::Stop]));
}

#[test]
fn a_skipped_call_is_looked_at_beside_the_turn_and_then_waits_for_it() {
    let mut a = app();
    assert!(matches!(sent_during_a_turn(&mut a, "/skipped 1").as_slice(), [Action::RunNow(_)]));
    assert!(a.queue.is_empty());
    assert!(a.on_front(FrontMsg::Submit("/skipped 1".into())).is_empty());
    assert_eq!(a.queue, ["/skipped 1"]);
}

#[test]
fn quit_stops_the_turn_first_and_copy_takes_the_last_answer() {
    let mut a = app();
    assert!(matches!(sent_during_a_turn(&mut a, "/quit").as_slice(), [Action::Stop]));
    assert!(a.quit_after_turn);
    let mut a = app();
    assert!(sent_during_a_turn(&mut a, "/copy").is_empty(), "nothing to copy yet");
    a.last_answer = Some("the answer\n".into());
    assert!(matches!(sent_during_a_turn(&mut a, "/copy").as_slice(), [Action::Copy(t)] if t == "the answer"));
}

#[test]
fn a_typo_is_said_at_once_and_a_custom_command_waits_for_the_turn() {
    let dir = kael_testkit::scratch_dir::unique_scratch_dir("while-working", "custom");
    let commands = dir.join(".jev/commands");
    std::fs::create_dir_all(&commands).unwrap();
    std::fs::write(commands.join("ship.md"), "Ship it: $ARGUMENTS\n").unwrap();
    std::fs::write(commands.join("Fix-Bug.md"), "Fix it\n").unwrap();
    let mut a = App::new(dir.clone(), History::from_entries(&[]), Mode::Edit, "auto".into(), Vec::new());
    assert!(matches!(sent_during_a_turn(&mut a, "/stauts").as_slice(), [Action::Explain(t)] if t == "/stauts"));
    assert!(matches!(sent_during_a_turn(&mut a, "/fix-bug").as_slice(), [Action::Problem(why)] if why.contains("`Fix-Bug` is not a usable name")));
    assert!(matches!(sent_during_a_turn(&mut a, "/ship now").as_slice(), [Action::Steer(t)] if t == "/ship now"));
    assert_eq!(a.queue.iter().cloned().collect::<Vec<_>>(), vec!["/ship now".to_string()]);
}

#[test]
fn a_new_conversation_stops_every_part_that_still_starts() {
    let mut a = app();
    sent_during_a_turn(&mut a, "/new");
    a.on_front(FrontMsg::TurnEnded);
    assert!(matches!(a.on_front(FrontMsg::TurnStarted).as_slice(), [Action::Stop]), "the message after the compaction, or a recipe's next step");
    assert_eq!(a.after_stop, ["/new"]);
}

#[test]
fn a_line_typed_between_two_parts_counts_as_typed_during_the_next() {
    let mut a = app();
    a.on_front(FrontMsg::TurnStarted);
    a.on_front(FrontMsg::TurnEnded);
    a.typed_while_ending("/cost".into());
    a.typed_while_ending("and the tests".into());
    assert!(matches!(a.on_front(FrontMsg::TurnStarted).as_slice(), [Action::RunNow(now), Action::Steer(later)] if now == "/cost" && later == "and the tests"));
    assert_eq!(a.queue, ["and the tests"]);
    a.on_front(FrontMsg::TurnEnded);
    a.typed_while_ending("/clear".into());
    assert!(matches!(a.on_front(FrontMsg::TurnStarted).as_slice(), [Action::Stop]));
    assert_eq!(a.after_stop, ["/clear"]);
}

#[test]
fn only_ctrl_c_presses_again_on_what_is_stopping() {
    let mut a = app();
    a.on_front(FrontMsg::TurnStarted);
    assert!(matches!(a.on_key(key(KeyCode::Esc), Instant::now()).as_slice(), [Action::Stop]));
    assert!(a.on_key(key(KeyCode::Esc), Instant::now()).is_empty(), "a second stop would close Kael");
    for line in ["/new", "/clear", "/quit"] {
        typed(&mut a, line);
        assert!(a.on_key(key(KeyCode::Enter), Instant::now()).is_empty(), "{line}");
    }
    assert_eq!(a.after_stop, ["/new", "/clear"]);
    let ctrl_c = KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL);
    assert!(a.on_key(ctrl_c, Instant::now()).iter().any(|x| matches!(x, Action::Stop)));
    a.on_front(FrontMsg::TurnEnded);
    assert!(matches!(a.on_front(FrontMsg::TurnStarted).as_slice(), [Action::Stop]), "the next part is stopped too");
}

#[test]
fn a_plugins_command_that_cannot_run_says_so_at_once() {
    let mut a = app();
    let dir = kael_testkit::scratch_dir::scratch_dir("while-working", "plugin").canonicalize().unwrap();
    for (file, text) in [(".claude-plugin/plugin.json", r#"{"name":"kit"}"#), ("commands/go.md", "Go")] {
        let file = dir.join(".claude/skills/kit").join(file);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }
    a.project = dir;
    a.on_front(FrontMsg::TurnStarted);
    typed(&mut a, "/kit:go there");
    let out = a.on_key(key(KeyCode::Enter), Instant::now());
    assert!(matches!(out.as_slice(), [Action::Problem(why)] if why == "the plugin kit waits for your yes: /plugins"), "{out:?}");
    typed(&mut a, "/kit:nope");
    let out = a.on_key(key(KeyCode::Enter), Instant::now());
    assert!(matches!(out.as_slice(), [Action::Explain(text)] if text == "/kit:nope"), "{out:?}");
}
