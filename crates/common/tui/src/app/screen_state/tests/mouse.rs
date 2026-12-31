use super::*;
use crate::app::screen_state::mouse::WHEEL_LINES;
use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};

fn mouse(kind: MouseEventKind, row: u16, column: u16) -> MouseEvent {
    MouseEvent { kind, column, row, modifiers: KeyModifiers::NONE }
}

fn screen(a: &mut App) {
    a.fullscreen = true;
    a.screen_rows = vec!["  first line of text".into(), "  see https://example.com/x now".into(), "  ▶ w7-1  codex · gpt   running".into()];
    a.workers = vec![WorkerChip { id: "w7-1".into(), provider: "codex".into(), model: "gpt".into(), running: true, age_ms: 0, tools: 0, activity: None, ..Default::default() }];
}

#[test]
fn a_drag_selects_and_copies_and_a_key_clears_it() {
    let mut a = app();
    screen(&mut a);
    let now = Instant::now();
    assert!(a.on_mouse(mouse(MouseEventKind::Down(MouseButton::Left), 0, 2), now).is_empty());
    a.on_mouse(mouse(MouseEventKind::Drag(MouseButton::Left), 0, 6), now);
    assert!(a.selection.is_some());
    let out = a.on_mouse(mouse(MouseEventKind::Up(MouseButton::Left), 0, 6), now);
    assert!(matches!(out.as_slice(), [Action::Copy(t)] if t == "first"), "{out:?}");
    assert!(a.selection.is_some(), "the highlight stays after copying");
    a.on_key(key(KeyCode::Char('x')), now);
    assert!(a.selection.is_none());
}

#[test]
fn a_drag_in_the_chat_copies_the_chat_only_when_a_panel_stands_beside_it() {
    use crate::views::screen_selection::Pane;
    let mut a = app();
    a.fullscreen = true;
    a.screen_rows = vec!["KAEL ── header".into(), "  first answer   ┊ TEAM ──".into(), "  second line    ┊ codex 71%".into()];
    a.screen_panes = vec![Pane { top: 1, bottom: 3, left: 0, right: 16 }, Pane { top: 1, bottom: 3, left: 19, right: usize::MAX }];
    let now = Instant::now();
    a.on_mouse(mouse(MouseEventKind::Down(MouseButton::Left), 1, 2), now);
    a.on_mouse(mouse(MouseEventKind::Drag(MouseButton::Left), 2, 27), now);
    let out = a.on_mouse(mouse(MouseEventKind::Up(MouseButton::Left), 2, 27), now);
    assert!(matches!(out.as_slice(), [Action::Copy(t)] if t == "first answer\nsecond line"), "{out:?}");

    a.on_mouse(mouse(MouseEventKind::Down(MouseButton::Left), 1, 19), now + Duration::from_secs(2));
    a.on_mouse(mouse(MouseEventKind::Drag(MouseButton::Left), 2, 0), now + Duration::from_secs(2));
    a.on_mouse(mouse(MouseEventKind::Drag(MouseButton::Left), 2, 40), now + Duration::from_secs(2));
    let out = a.on_mouse(mouse(MouseEventKind::Up(MouseButton::Left), 2, 40), now + Duration::from_secs(2));
    assert!(matches!(out.as_slice(), [Action::Copy(t)] if t == "TEAM ──\ncodex 71%"), "{out:?}");
}

#[test]
fn a_double_click_copies_the_word() {
    let mut a = app();
    screen(&mut a);
    let now = Instant::now();
    for _ in 0..2 {
        a.on_mouse(mouse(MouseEventKind::Down(MouseButton::Left), 0, 9), now);
    }
    let out = a.on_mouse(mouse(MouseEventKind::Up(MouseButton::Left), 0, 9), now);
    assert!(out.is_empty(), "already copied on the press");
    assert_eq!(a.selection.map(|s| s.ordered()), Some(((0, 8), (0, 11))));
}

#[test]
fn a_click_opens_a_link_or_a_worker() {
    let mut a = app();
    screen(&mut a);
    let t0 = Instant::now();
    a.on_mouse(mouse(MouseEventKind::Down(MouseButton::Left), 1, 12), t0);
    let out = a.on_mouse(mouse(MouseEventKind::Up(MouseButton::Left), 1, 12), t0);
    assert!(matches!(out.as_slice(), [Action::Open(u)] if u == "https://example.com/x"), "{out:?}");
    let t1 = t0 + Duration::from_secs(1);
    a.on_mouse(mouse(MouseEventKind::Down(MouseButton::Left), 2, 6), t1);
    a.on_mouse(mouse(MouseEventKind::Up(MouseButton::Left), 2, 6), t1);
    assert_eq!(a.worker_view.as_ref().map(|v| v.id.as_str()), Some("w7-1"));
    a.on_key(key(KeyCode::Esc), t1);
    assert!(a.worker_view.is_none(), "Esc goes back to the chat");
}

#[test]
fn ctrl_t_watches_the_newest_running_worker() {
    let mut a = app();
    screen(&mut a);
    let ctrl_t = with(KeyCode::Char('t'), KeyModifiers::CONTROL);
    let out = a.on_key(ctrl_t, Instant::now());
    assert!(out.is_empty(), "{out:?}");
    assert_eq!(a.worker_view.as_ref().map(|v| v.id.as_str()), Some("w7-1"));
    a.worker_view = None;
    a.workers.clear();
    a.on_key(ctrl_t, Instant::now());
    assert!(a.worker_view.is_none() && a.notice.is_some());
}

#[test]
fn the_wheel_scrolls_the_worker_view_when_it_is_open() {
    let mut a = app();
    screen(&mut a);
    a.open_worker("w7-1");
    a.on_mouse(mouse(MouseEventKind::ScrollUp, 0, 0), Instant::now());
    assert_eq!(a.worker_view.as_ref().map(|v| v.scroll), Some(WHEEL_LINES as usize));
    assert_eq!(a.scroll_pending, 0);
}

#[test]
fn left_and_right_go_to_the_other_workers_when_the_box_is_empty() {
    let mut a = app();
    a.fullscreen = true;
    let wk = |id: &str| WorkerChip { id: id.into(), provider: "codex".into(), running: true, ..Default::default() };
    a.workers = vec![wk("w7-1"), wk("w7-2"), wk("w7-3")];
    let now = Instant::now();
    typed(&mut a, "/agents w2");
    a.on_key(key(KeyCode::Enter), now);
    assert_eq!(a.worker_view.as_ref().map(|v| v.id.as_str()), Some("w7-2"), "the short id the panel shows opens the worker");
    a.on_key(key(KeyCode::Right), now);
    assert_eq!(a.worker_view.as_ref().map(|v| v.id.as_str()), Some("w7-3"));
    a.on_key(key(KeyCode::Right), now);
    assert_eq!(a.worker_view.as_ref().map(|v| v.id.as_str()), Some("w7-3"), "the last worker has nobody after it");
    a.on_key(key(KeyCode::Left), now);
    a.on_key(key(KeyCode::Left), now);
    assert_eq!(a.worker_view.as_ref().map(|v| v.id.as_str()), Some("w7-1"));
    a.on_key(key(KeyCode::Char('x')), now);
    a.on_key(key(KeyCode::Left), now);
    assert_eq!(a.worker_view.as_ref().map(|v| v.id.as_str()), Some("w7-1"));
    a.editor.take();
    a.on_key(key(KeyCode::Left), now);
    assert!(a.worker_view.is_none(), "← from the first worker goes back to the chat");
}

#[test]
fn what_is_typed_in_a_running_workers_view_goes_to_that_worker() {
    use kael_orchestration::domain::worker_pilot::{PilotMessage, PilotQuestion};
    let mut a = app();
    screen(&mut a);
    a.open_worker("w7-1");
    let now = Instant::now();
    typed(&mut a, "use the old parser");
    let out = a.on_key(key(KeyCode::Enter), now);
    assert!(matches!(out.as_slice(), [Action::Pilot { worker, message: PilotMessage::Say(t) }] if worker == "w7-1" && t == "use the old parser"), "{out:?}");
    typed(&mut a, "/restart");
    let out = a.on_key(key(KeyCode::Enter), now);
    assert!(matches!(out.as_slice(), [Action::Pilot { message: PilotMessage::Restart, .. }]), "{out:?}");
    typed(&mut a, "/stop");
    assert!(a.on_key(key(KeyCode::Enter), now).is_empty(), "the first /stop only asks, since the work is thrown away");
    assert!(a.notice.as_ref().is_some_and(|(n, _)| n.contains("send /stop again")), "{:?}", a.notice);
    typed(&mut a, "/stop");
    let out = a.on_key(key(KeyCode::Enter), now);
    assert!(matches!(out.as_slice(), [Action::Pilot { message: PilotMessage::Stop, .. }]), "the second one stops it: {out:?}");
    typed(&mut a, "/agents");
    assert!(!matches!(a.on_key(key(KeyCode::Enter), now).as_slice(), [Action::Pilot { .. }]), "other commands still run as commands");
    a.on_key(key(KeyCode::Enter), now);

    a.worker_view.as_mut().unwrap().question = Some(PilotQuestion { number: 4, tool: "Bash".into(), detail: "rm -rf target".into() });
    a.note_question(now);
    assert!(a.on_key(key(KeyCode::Char('y')), now).is_empty() && a.editor.is_empty(), "a key pressed as it came up is not meant for it");
    let out = a.on_key(key(KeyCode::Char('y')), now + CARD_GRACE);
    assert!(matches!(out.as_slice(), [Action::Pilot { message: PilotMessage::Answer { question: 4, allow: true }, .. }]), "{out:?}");
    assert!(a.worker_view.as_ref().unwrap().question.is_none());
    assert_eq!(a.agent_answered.get("w7-1").map(|q| q.number), Some(4), "kept off the screen until the worker takes the question away");

    a.workers[0].running = false;
    typed(&mut a, "too late");
    assert!(a.on_key(key(KeyCode::Enter), now).is_empty(), "a finished worker gets nothing");
    assert_eq!(a.editor.text(), "too late", "and the text is kept");
    assert!(a.notice.as_ref().is_some_and(|(n, _)| n.contains("not running")));
}

#[test]
fn careless_typing_in_a_workers_view_still_does_what_was_meant() {
    use kael_orchestration::domain::worker_pilot::{PilotMessage, PilotQuestion};
    let mut a = app();
    screen(&mut a);
    a.open_worker("w7-1");
    let now = Instant::now();
    for line in ["/Stop", "/STOP", "  /stop  ", "/stop now please"] {
        typed(&mut a, line);
        assert!(a.on_key(key(KeyCode::Enter), now).is_empty(), "{line:?} asks first");
        typed(&mut a, line);
        let out = a.on_key(key(KeyCode::Enter), now);
        assert!(matches!(out.as_slice(), [Action::Pilot { message: PilotMessage::Stop, .. }]), "{line:?}: {out:?}");
    }
    typed(&mut a, "/stop");
    a.on_key(key(KeyCode::Enter), now);
    a.worker_view.as_mut().unwrap().stop_asked = Some(now - Duration::from_secs(60));
    typed(&mut a, "/stop");
    assert!(a.on_key(key(KeyCode::Enter), now).is_empty(), "a /stop long after the first asks again");
    a.worker_view.as_mut().unwrap().stop_asked = None;
    typed(&mut a, "/Restart and focus on the tests");
    let out = a.on_key(key(KeyCode::Enter), now);
    assert!(
        matches!(out.as_slice(), [Action::Pilot { message: PilotMessage::Say(t), .. }, Action::Pilot { message: PilotMessage::Restart, .. }] if t == "and focus on the tests"),
        "words after /restart go with it: {out:?}"
    );

    typed(&mut a, "/src/parser.rs is the one to change");
    let out = a.on_key(key(KeyCode::Enter), now);
    assert!(matches!(out.as_slice(), [Action::Pilot { message: PilotMessage::Say(t), .. }] if t.starts_with("/src/parser.rs")), "a path is a message, not a command: {out:?}");

    typed(&mut a, "/stpo");
    assert!(a.on_key(key(KeyCode::Enter), now).is_empty(), "a typo reaches nobody");
    assert_eq!(a.editor.text(), "/stpo", "and stays to fix");
    assert!(a.worker_view.is_some() && a.notice.as_ref().is_some_and(|(n, _)| n.contains("unknown command /stpo") && n.contains("/stop")), "{:?}", a.notice);
    a.editor.take();

    typed(&mut a, "/help");
    let out = a.on_key(key(KeyCode::Enter), now);
    assert!(a.worker_view.is_none(), "a chat command goes back to the chat, where its answer shows");
    assert!(matches!(out.as_slice(), [Action::Submit(t)] if t == "/help"), "{out:?}");

    a.open_worker("w7-1");
    a.worker_view.as_mut().unwrap().question = Some(PilotQuestion { number: 2, tool: "Bash".into(), detail: "rm -rf target".into() });
    a.note_question(now);
    let out = a.on_key(KeyEvent::new(KeyCode::Char('N'), KeyModifiers::SHIFT), now + CARD_GRACE);
    assert!(matches!(out.as_slice(), [Action::Pilot { message: PilotMessage::Answer { question: 2, allow: false }, .. }]), "caps or shift still answers: {out:?}");

    let paste = "x".repeat(40 * 1024);
    a.editor.set(&paste);
    assert!(a.on_key(key(KeyCode::Enter), now).is_empty(), "a pasted log too big to send reaches nobody");
    assert_eq!(a.editor.text(), paste, "and stays to cut down");
    assert!(a.notice.as_ref().is_some_and(|(n, _)| n.contains("40 KB") && n.contains("32 KB")), "{:?}", a.notice);
    a.editor.take();

    a.workers[0].running = false;
    typed(&mut a, "/stop");
    a.on_key(key(KeyCode::Enter), now);
    assert!(a.notice.as_ref().is_some_and(|(n, _)| n.contains("not running") && n.contains("esc goes back")), "the way out is named: {:?}", a.notice);
}

#[test]
fn ctrl_t_opens_the_worker_that_waits_on_a_question_first() {
    let mut a = app();
    a.fullscreen = true;
    let wk = |id: &str, asks: bool| WorkerChip { id: id.into(), provider: "codex".into(), running: true, asks: asks.then(|| crate::app::screen_state::Asked { tool: "Bash".into(), detail: "rm -rf target".into(), answers_in_ms: None }), ..Default::default() };
    a.workers = vec![wk("w7-1", true), wk("w7-2", false)];
    a.on_key(with(KeyCode::Char('t'), KeyModifiers::CONTROL), Instant::now());
    assert_eq!(a.worker_view.as_ref().map(|v| v.id.as_str()), Some("w7-1"));
}

#[test]
fn agents_with_a_name_opens_only_this_conversations_workers() {
    let mut a = app();
    screen(&mut a);
    a.collected = vec!["w5-2".into()];
    typed(&mut a, "/agents w9-9");
    a.on_key(key(KeyCode::Enter), Instant::now());
    assert!(a.worker_view.is_none(), "another conversation's worker is not opened");
    assert!(a.notice.as_ref().is_some_and(|(n, _)| n.contains("no worker w9-9 in this conversation") && n.contains("/agents")), "{:?}", a.notice);
    typed(&mut a, "/agents w5-2");
    a.on_key(key(KeyCode::Enter), Instant::now());
    assert_eq!(a.worker_view.as_ref().map(|v| v.id.as_str()), Some("w5-2"), "a collected worker of this conversation still opens");
    a.collected = vec!["w5-1".into(), "w7-1".into()];
    typed(&mut a, "/agents w1");
    a.on_key(key(KeyCode::Enter), Instant::now());
    assert_eq!(a.worker_view.as_ref().map(|v| v.id.as_str()), Some("w7-1"), "the open one is the w1 on screen");
}

#[test]
fn a_short_id_two_workers_share_opens_neither_and_their_whole_ids_still_open_each() {
    let mut a = app();
    a.fullscreen = true;
    let wk = |id: &str| WorkerChip { id: id.into(), provider: "codex".into(), running: true, ..Default::default() };
    a.workers = vec![wk("wa1_b2_0-1"), wk("wc3_d4_0-1"), wk("wc3_d4_0-2")];
    for name in ["w1", "1"] {
        typed(&mut a, &format!("/agents {name}"));
        a.on_key(key(KeyCode::Enter), Instant::now());
        assert!(a.worker_view.is_none(), "{name} is not guessed between two workers");
        assert!(a.notice.as_ref().is_some_and(|(n, _)| n.contains(&format!("{name} names 2 workers here: wa1_b2_0-1, wc3_d4_0-1"))), "{:?}", a.notice);
    }
    typed(&mut a, "/agents w2");
    a.on_key(key(KeyCode::Enter), Instant::now());
    assert_eq!(a.worker_view.as_ref().map(|v| v.id.as_str()), Some("wc3_d4_0-2"), "a short id only one worker has still opens it");
    a.worker_view = None;
    typed(&mut a, "/agents wa1_b2_0-1");
    a.on_key(key(KeyCode::Enter), Instant::now());
    assert_eq!(a.worker_view.as_ref().map(|v| v.id.as_str()), Some("wa1_b2_0-1"));
}

#[test]
fn opening_a_worker_clears_its_while_away_mark_for_good() {
    let mut a = app();
    screen(&mut a);
    a.workers[0].away = Some(crate::app::screen_state::Away::KeptRunning);
    let id = a.workers[0].id.clone();
    a.open_worker(&id);
    assert_eq!(a.workers[0].away, None);
    let mut again = a.workers.clone();
    again[0].away = Some(crate::app::screen_state::Away::KeptRunning);
    a.set_workers(again, Instant::now());
    assert_eq!(a.workers[0].away, None, "a later read does not bring it back");
}

#[test]
fn a_conversation_started_here_was_never_away_and_a_resumed_one_was() {
    let mut a = app();
    a.opened_ms = 1_000;
    a.take_up("2000-77", 5_000, None);
    assert_eq!(a.taken_up.as_ref().map(|t| t.at_ms), Some(2_000), "started in this terminal: taken up when it started");
    a.take_up("2000-77", 9_000, None);
    assert_eq!(a.taken_up.as_ref().map(|t| t.at_ms), Some(2_000), "the same conversation is taken up once");
    a.take_up("500-12", 9_000, Some(600));
    let t = a.taken_up.clone().unwrap();
    assert_eq!((t.key.as_str(), t.at_ms, t.left_ms), ("500-12", 9_000, Some(600)), "an older one, resumed: taken up now");
    a.take_up("not-a-time", 9_500, None);
    assert_eq!(a.taken_up.as_ref().map(|t| t.at_ms), Some(9_500));
}

#[test]
fn a_click_on_the_agents_list_opens_that_worker_and_a_click_on_the_switch_only_selects_it() {
    use crate::views::agent_view::At;
    let mut a = app();
    a.fullscreen = true;
    let wk = |id: &str| WorkerChip { id: id.into(), provider: "codex".into(), running: true, ..Default::default() };
    a.workers = vec![wk("w7-1"), wk("w7-2")];
    typed(&mut a, "/agents");
    a.on_key(key(KeyCode::Enter), Instant::now());
    a.screen_rows = ["header", "  Split big tasks across workers      ● on ┊", "▸ ▶ w1  gpt  Thinking ┊ → read w2", "  ▶ w2  gpt  Thinking ┊"].map(String::from).to_vec();
    a.set_screen_panes(&[crate::views::screen_selection::Pane { top: 1, bottom: 4, left: 0, right: 22 }, crate::views::screen_selection::Pane { top: 1, bottom: 4, left: 25, right: usize::MAX }]);
    let click = |a: &mut App, row: u16, column: u16| {
        for kind in [MouseEventKind::Down(MouseButton::Left), MouseEventKind::Up(MouseButton::Left)] {
            a.on_mouse(MouseEvent { kind, column, row, modifiers: KeyModifiers::NONE }, Instant::now());
        }
    };
    click(&mut a, 1, 6);
    assert_eq!(a.agent_view.as_ref().unwrap().at, At::Switch);
    assert!(a.worker_view.is_none());
    click(&mut a, 3, 12);
    assert_eq!(a.worker_view.as_ref().map(|v| v.id.as_str()), Some("w7-2"), "anywhere on its row");
}

#[test]
fn ctrl_dot_jumps_to_needs_you_and_skipped() {
    let mut a = app();
    a.fullscreen = true;
    let ctrl_dot = with(KeyCode::Char('.'), KeyModifiers::CONTROL);
    let alt_dot = with(KeyCode::Char('.'), KeyModifiers::ALT);
    assert!(a.on_key(alt_dot, Instant::now()).is_empty(), "nothing to jump to yet");
    a.on_front(FrontMsg::SkippedCount(2));
    assert_eq!(a.attention_count(), 2);
    assert!(a.can_jump_needs_you());
    let out = a.on_key(ctrl_dot, Instant::now());
    assert!(matches!(out.as_slice(), [Action::Submit(cmd)] if cmd == "/skipped"), "idle uses Submit: {out:?}");

    a.on_front(FrontMsg::TurnStarted);
    let out = a.on_key(ctrl_dot, Instant::now());
    assert!(matches!(out.as_slice(), [Action::RunNow(cmd)] if cmd == "/skipped"), "during turn uses RunNow: {out:?}");

    a.on_front(FrontMsg::Confirm { question: "Apply?".into(), reply: std::sync::mpsc::channel().0 });
    a.command_over_card = true;
    assert_eq!(a.attention_count(), 3);
    assert!(a.on_key(ctrl_dot, Instant::now()).is_empty());
    assert!(!a.command_over_card, "Ctrl-. brings an obscured card back into focus");
}

#[test]
fn clicking_does_not_toggle_transcript_folds_when_hidden_or_inline() {
    let mut a = app();
    a.pane_rows = 4;
    a.screen_rows = vec!["▸ tool output (2 lines)".into(); 4];
    a.transcript.push_collapsible_at("tool output", "line 1\nline 2", true, None);
    let before = a.transcript.window_cut(4, 40);
    let click = |a: &mut App, row: u16, column: u16| {
        for kind in [MouseEventKind::Down(MouseButton::Left), MouseEventKind::Up(MouseButton::Left)] {
            a.on_mouse(MouseEvent { kind, column, row, modifiers: KeyModifiers::NONE }, Instant::now());
        }
    };

    a.fullscreen = false;
    click(&mut a, 3, 2);
    assert_eq!(a.transcript.window_cut(4, 40), before, "inline mode does not toggle transcript folds on click");

    a.fullscreen = true;
    a.on_front(FrontMsg::Sheet("sheet".into()));
    click(&mut a, 3, 3);
    assert_eq!(a.transcript.window_cut(4, 40), before, "overlay open does not toggle hidden folds");

    a.sheet = None;
    click(&mut a, 3, 4);
    assert_eq!(a.transcript.window_cut(4, 40), vec!["", "▾ tool output", "line 1", "line 2"]);
}
