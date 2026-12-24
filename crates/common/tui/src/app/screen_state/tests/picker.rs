use super::*;
use crate::render::picker::{Choice, PickAction, PickKey, Picker};

fn modes() -> Picker {
    Picker {
        title: "mode".into(),
        choices: ["ask", "edit", "plan"].iter().map(|m| Choice::new(*m, "", *m == "edit").runs(format!("/mode {m}"))).collect(),
        enter: "use".into(),
        esc: "keep".into(),
        ..Picker::default()
    }
}

fn pick(a: &mut App, picker: Picker) -> Vec<Action> {
    a.on_front(FrontMsg::Pick { picker: Box::new(picker), text: "━━ MODE ──\n▸ edit".into() })
}

#[test]
fn full_screen_a_picker_opens_and_enter_runs_the_chosen_line() {
    let mut a = app();
    a.fullscreen = true;
    assert!(pick(&mut a, modes()).is_empty(), "nothing goes into the chat");
    assert_eq!(a.picker.as_ref().unwrap().selected().unwrap().name, "edit", "it opens on the current choice");
    assert!(a.on_key(key(KeyCode::Down), Instant::now()).is_empty());
    let out = a.on_key(key(KeyCode::Enter), Instant::now());
    assert_eq!(submitted(&out), Some("/mode plan"), "the same line typing it would send");
    assert!(a.picker.is_none());
    assert_eq!(a.editor.text(), "", "the box is untouched");
}

#[test]
fn esc_closes_a_picker_without_choosing_and_keys_do_not_reach_the_box() {
    let mut a = app();
    a.fullscreen = true;
    pick(&mut a, modes());
    typed(&mut a, "jx");
    assert_eq!(a.editor.text(), "");
    assert!(a.on_key(key(KeyCode::Esc), Instant::now()).is_empty());
    assert!(a.picker.is_none());
    assert_eq!(a.transcript.len(), 0);
    pick(&mut a, modes());
    typed(&mut a, "/mo");
    assert!(a.picker.is_none(), "/ closes it");
    assert_eq!(a.editor.text(), "/mo", "and starts a command in the box");
}

#[test]
fn inline_the_pickers_sheet_is_printed() {
    let mut a = app();
    let out = pick(&mut a, modes());
    assert!(a.picker.is_none());
    assert!(matches!(&out[0], Action::Print(t) if t.contains("MODE")), "{out:?}");
}

#[test]
fn a_choice_that_types_puts_its_text_in_the_box() {
    let mut a = app();
    a.fullscreen = true;
    let p = Picker { choices: vec![Choice::new("x", "", false).on(PickKey::Char('n'), PickAction::Type("/permissions allow ".into()))], ..modes() };
    pick(&mut a, p);
    a.on_key(key(KeyCode::Char('n')), Instant::now());
    assert!(a.picker.is_none());
    assert_eq!(a.editor.text(), "/permissions allow ");
}

#[test]
fn the_open_picker_is_drawn_over_the_screen_with_the_cursor_marked() {
    let mut a = app();
    a.fullscreen = true;
    pick(&mut a, modes());
    let (frame, _) = crate::views::frontend_view::render_full(&a, 100, 24, Instant::now(), crate::render::Style::off());
    let rows: Vec<&str> = frame.rows.iter().map(|r| r.trim()).collect();
    let top = rows.iter().position(|r| r.starts_with("━━ MODE")).expect("drawn");
    assert!(rows[top + 2].starts_with("ask"), "{rows:#?}");
    assert!(rows[top + 3].starts_with("▸ edit") && rows[top + 3].ends_with("now"), "{rows:#?}");
    assert!(rows.iter().any(|r| r.starts_with("[↑↓] move   [⏎] use   [esc] keep")), "{rows:#?}");
    assert!(frame.cursor.is_none());
}

#[test]
fn ctrl_p_opens_the_command_menu_ctrl_n_starts_a_new_session() {
    let mut a = app();
    a.on_key(with(KeyCode::Char('p'), KeyModifiers::CONTROL), Instant::now());
    assert_eq!(a.editor.text(), "/");
    assert!(a.menu.is_some(), "the command menu is open");
    a.on_key(key(KeyCode::Esc), Instant::now());
    a.editor.take();
    let out = a.on_key(with(KeyCode::Char('n'), KeyModifiers::CONTROL), Instant::now());
    assert_eq!(submitted(&out), Some("/new"));
}

#[test]
fn ctrl_t_watches_the_newest_worker_and_goes_back() {
    let mut a = app();
    a.fullscreen = true;
    a.on_key(with(KeyCode::Char('t'), KeyModifiers::CONTROL), Instant::now());
    assert!(a.worker_view.is_none());
    assert!(a.notice.as_ref().is_some_and(|(n, _)| n.contains("no worker")), "says why");
    let wk = WorkerChip { id: "w1".into(), provider: "codex".into(), model: String::new(), running: true, age_ms: 0, tools: 0, activity: None, ..Default::default() };
    a.set_workers(vec![wk], Instant::now());
    a.on_key(with(KeyCode::Char('t'), KeyModifiers::CONTROL), Instant::now());
    assert_eq!(a.worker_view.as_ref().map(|v| v.id.as_str()), Some("w1"));
    a.on_key(with(KeyCode::Char('t'), KeyModifiers::CONTROL), Instant::now());
    assert!(a.worker_view.is_none());
}

#[test]
fn choosing_a_worker_in_agents_opens_its_view_in_place() {
    let mut a = app();
    a.fullscreen = true;
    a.workers = vec![crate::app::screen_state::WorkerChip { id: "w7-1".into(), provider: "codex".into(), running: true, ..Default::default() }];
    let agents = Picker { title: "agents".into(), choices: vec![Choice::new("w7-1", "codex", true).runs("/agents w7-1")], ..Picker::default() };
    pick(&mut a, agents);
    let out = a.on_key(key(KeyCode::Enter), Instant::now());
    assert!(out.is_empty(), "nothing goes to the session: {out:?}");
    assert!(a.picker.is_none());
    assert_eq!(a.worker_view.as_ref().map(|v| v.id.as_str()), Some("w7-1"));
}
