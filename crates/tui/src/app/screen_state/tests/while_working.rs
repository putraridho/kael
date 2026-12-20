use super::*;

/// `text` sent with Enter while a turn works.
fn sent_during_a_turn(a: &mut App, text: &str) -> Vec<Action> {
    a.on_front(FrontMsg::TurnStarted);
    typed(a, text);
    a.on_key(key(KeyCode::Enter), Instant::now())
}

#[test]
fn a_message_waits_in_the_queue_and_a_view_shows_at_once() {
    let mut a = app();
    assert!(matches!(sent_during_a_turn(&mut a, "and the tests").as_slice(), [Action::Steer(t)] if t == "and the tests"));
    for line in ["/status", "/usage", "/model", "/help", "/keys"] {
        assert!(matches!(sent_during_a_turn(&mut a, line).as_slice(), [Action::RunNow(t)] if t == line), "{line}");
    }
    assert_eq!(a.queue.iter().cloned().collect::<Vec<_>>(), vec!["and the tests".to_string()], "no command joined the queue");
}

#[test]
fn a_setting_is_said_at_once_and_kept_for_before_the_next_turn() {
    let mut a = app();
    let out = sent_during_a_turn(&mut a, "/model codex");
    assert!(matches!(out.as_slice(), [Action::Print(t)] if t.contains("/model codex") && t.contains("from the next turn")));
    assert!(a.queue.is_empty());
    assert_eq!(a.after_turn.iter().cloned().collect::<Vec<_>>(), vec!["/model codex".to_string()]);
}

#[test]
fn a_command_that_cannot_run_now_goes_back_in_the_box_with_why() {
    let mut a = app();
    assert!(sent_during_a_turn(&mut a, "/clear").is_empty());
    assert_eq!(a.editor.text(), "/clear");
    assert!(a.menu.is_none(), "the command menu stays shut over it");
    assert!(a.queue.is_empty() && a.after_turn.is_empty());
    assert!(a.notice.as_ref().is_some_and(|(n, _)| n.contains("/clear can't run while a turn works") && n.contains("another conversation")));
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
    let mut a = App::new(dir.clone(), History::from_entries(&[]), Mode::Edit, "auto".into(), Vec::new());
    assert!(matches!(sent_during_a_turn(&mut a, "/stauts").as_slice(), [Action::RunNow(t)] if t == "/stauts"));
    assert!(matches!(sent_during_a_turn(&mut a, "/ship now").as_slice(), [Action::Steer(t)] if t == "/ship now"));
    assert_eq!(a.queue.iter().cloned().collect::<Vec<_>>(), vec!["/ship now".to_string()]);
}

#[test]
fn a_command_chosen_in_a_picker_during_a_turn_follows_the_same_rules() {
    let mut a = app();
    a.on_front(FrontMsg::TurnStarted);
    assert!(matches!(a.while_working("/new".into()).as_slice(), []));
    assert!(a.queue.is_empty());
    assert_eq!(a.editor.take(), "/new", "an empty box takes the command back");
    typed(&mut a, "draft");
    a.while_working("/clear".into());
    assert_eq!(a.editor.text(), "draft", "a draft in the box is kept");
}
