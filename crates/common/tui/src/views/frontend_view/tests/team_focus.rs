use super::full::{panel_of, team_app};
use super::*;

fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

fn press(a: &mut App, code: KeyCode) {
    a.on_key(key(code), Instant::now());
}

fn click(a: &mut App, row: usize, col: usize) {
    use crossterm::event::{MouseButton, MouseEvent, MouseEventKind};
    for kind in [MouseEventKind::Down(MouseButton::Left), MouseEventKind::Up(MouseButton::Left)] {
        a.on_mouse(MouseEvent { kind, column: col as u16, row: row as u16, modifiers: KeyModifiers::NONE }, Instant::now());
    }
}

fn watched(a: &App) -> Option<&str> {
    a.worker_view.as_ref().map(|v| v.id.as_str())
}

#[test]
fn left_on_an_empty_box_selects_a_worker_arrows_move_enter_opens_and_esc_comes_back() {
    let mut a = team_app();
    let (f, _) = render_full(&a, 140, 30, Instant::now(), OFF);
    assert!(f.rows.last().is_some_and(|r| r.contains("[←] workers")), "the status line says how to reach the workers: {:?}", f.rows.last());

    press(&mut a, KeyCode::Left);
    assert_eq!(a.team_selected(), Some("w2"), "the newest running worker is selected first");
    let (f, _) = render_full(&a, 140, 30, Instant::now(), OFF);
    assert!(panel_of(&f).iter().any(|r| r.starts_with("› w2 agy")), "{:#?}", panel_of(&f));
    assert!(f.rows.last().is_some_and(|r| r.contains("[↑↓] move") && r.contains("[enter] open") && r.contains("[esc] back")), "{:?}", f.rows.last());

    press(&mut a, KeyCode::Up);
    assert_eq!(a.team_selected(), Some("w1"));
    press(&mut a, KeyCode::Up);
    assert_eq!(a.team_selected(), Some("w1"), "the first worker has nobody above it");
    press(&mut a, KeyCode::End);
    assert_eq!(a.team_selected(), Some("w0"));
    press(&mut a, KeyCode::Home);
    press(&mut a, KeyCode::Down);
    press(&mut a, KeyCode::Enter);
    assert_eq!(watched(&a), Some("w2"));
    assert_eq!(a.team_selected(), None, "nothing is marked in the list while a worker is watched");

    press(&mut a, KeyCode::Right);
    assert_eq!(watched(&a), Some("w0"), "→ in the view still goes to the next worker");
    press(&mut a, KeyCode::Esc);
    assert_eq!(watched(&a), None);
    assert_eq!(a.team_selected(), Some("w0"), "Esc comes back to the list, on the worker last watched");
    press(&mut a, KeyCode::Esc);
    assert_eq!(a.team_selected(), None, "a second Esc goes back to the box");
    assert!(a.editor.is_empty());
}

#[test]
fn right_also_opens_left_leaves_and_any_other_key_types_in_the_box() {
    let mut a = team_app();
    press(&mut a, KeyCode::Left);
    press(&mut a, KeyCode::Right);
    assert_eq!(watched(&a), Some("w2"), "→ opens like Enter, as in Claude Code");
    press(&mut a, KeyCode::Esc);
    press(&mut a, KeyCode::Left);
    assert_eq!(a.team_selected(), None, "← leaves the list");
    assert_eq!(watched(&a), None);

    press(&mut a, KeyCode::Left);
    typed(&mut a, "hi");
    assert_eq!(a.team_selected(), None);
    assert_eq!(a.editor.text(), "hi", "a letter leaves the list and is typed");
}

#[test]
fn left_moves_the_cursor_when_text_is_typed_and_does_nothing_new_without_workers() {
    let mut a = team_app();
    typed(&mut a, "ab");
    press(&mut a, KeyCode::Left);
    assert_eq!(a.team_selected(), None);
    assert_eq!(a.editor.cursor(), 1, "← still moves the cursor in typed text");
    let (f, _) = render_full(&a, 140, 30, Instant::now(), OFF);
    assert!(!f.rows.last().is_some_and(|r| r.contains("workers")), "no ← hint while ← moves the cursor: {:?}", f.rows.last());

    let mut b = team_app();
    b.workers.clear();
    press(&mut b, KeyCode::Left);
    assert_eq!(b.team_selected(), None);
    let (f, _) = render_full(&b, 140, 30, Instant::now(), OFF);
    assert!(!f.rows.last().is_some_and(|r| r.contains("workers")), "{:?}", f.rows.last());
}

#[test]
fn a_selected_worker_beyond_the_listed_rows_scrolls_into_the_panel() {
    use crate::app::screen_state::WorkerChip;
    let mut a = team_app();
    a.workers = (1..=9).map(|n| WorkerChip { id: format!("w5-{n}"), provider: "codex".into(), running: true, age_ms: 1000, ..Default::default() }).collect();
    a.team_focus = Some("w5-9".into());
    let (f, _) = render_full(&a, 140, 40, Instant::now(), OFF);
    let panel = panel_of(&f);
    assert!(panel.iter().any(|r| r.starts_with("› w9")), "{panel:#?}");
    assert!(!panel.iter().any(|r| r.starts_with("▶ w1 ")), "the list starts lower so the selection shows: {panel:#?}");
}

#[test]
fn a_click_anywhere_on_a_workers_row_or_the_line_under_it_opens_that_worker() {
    let mut a = team_app();
    let (f, _) = render_full(&a, 140, 30, Instant::now(), OFF);
    a.screen_rows = f.rows.clone();
    a.set_screen_panes(&f.panes);
    let row = f.rows.iter().position(|r| r.contains("▶ w1 codex")).expect("w1's row");
    let time = display_width(&f.rows[row][..f.rows[row].rfind("0:42").expect("w1's time")]);
    click(&mut a, row, time + 1);
    assert_eq!(watched(&a), Some("w1"), "a click on the time opens the worker");
    a.worker_view = None;

    let under = row + 1;
    assert!(f.rows[under].contains("└ cargo test importer"), "{:?}", f.rows[under]);
    let col = display_width(&f.rows[under][..f.rows[under].find("importer").unwrap_or_default()]);
    click(&mut a, under, col);
    assert_eq!(watched(&a), Some("w1"), "a click on what it does opens it too");
    a.worker_view = None;

    let plans = f.rows.iter().position(|r| r.contains("claude  ●")).expect("plans row");
    let col = display_width(&f.rows[plans][..f.rows[plans].find("claude  ●").unwrap_or_default()]);
    click(&mut a, plans, col + 2);
    assert_eq!(watched(&a), None, "a click on PLANS opens nothing");
}

#[test]
fn a_click_on_a_workers_piece_of_the_narrow_strip_opens_it() {
    let mut a = team_app();
    let (f, _) = render_full(&a, 80, 36, Instant::now(), OFF);
    a.screen_rows = f.rows.clone();
    a.set_screen_panes(&f.panes);
    let col = display_width(&f.rows[1][..f.rows[1].find("0:38").expect("w2's time")]);
    click(&mut a, 1, col + 1);
    assert_eq!(watched(&a), Some("w2"));
    a.worker_view = None;
    let col = display_width(&f.rows[1][..f.rows[1].find("opus").expect("the planner")]);
    click(&mut a, 1, col);
    assert_eq!(watched(&a), None, "the planner is no worker");
    press(&mut a, KeyCode::Left);
    let (f, _) = render_full(&a, 80, 36, Instant::now(), OFF);
    assert!(f.rows[1].contains("› w2"), "the strip marks the selection: {:?}", f.rows[1]);
}
