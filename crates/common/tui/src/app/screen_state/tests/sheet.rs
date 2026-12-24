use super::*;

const COST: &str = "━━ COST THIS SESSION ────\n\nmodel   turns\nclaude  2\n";

#[test]
fn full_screen_a_sheet_opens_over_the_screen_and_esc_closes_it() {
    let mut a = app();
    a.fullscreen = true;
    assert!(a.on_front(FrontMsg::Sheet(COST.into())).is_empty(), "nothing goes into the chat");
    let sheet = a.sheet.as_ref().expect("the sheet is open");
    assert_eq!(sheet.rows.len(), 4, "trailing blank rows are dropped: {:?}", sheet.rows);
    assert!(a.on_key(key(KeyCode::Esc), Instant::now()).is_empty());
    assert!(a.sheet.is_none());
    assert_eq!(a.transcript.len(), 0, "closing puts the screen back as it was");
}

#[test]
fn q_closes_a_sheet_and_other_keys_close_it_and_carry_on() {
    let mut a = app();
    a.fullscreen = true;
    a.on_front(FrontMsg::Sheet(COST.into()));
    a.on_key(key(KeyCode::Char('q')), Instant::now());
    assert!(a.sheet.is_none());
    assert_eq!(a.editor.text(), "", "q only closed the sheet");
    a.on_front(FrontMsg::Sheet(COST.into()));
    typed(&mut a, "hi");
    assert!(a.sheet.is_none());
    assert_eq!(a.editor.text(), "hi", "what is typed is not lost");
}

#[test]
fn the_arrows_and_page_keys_scroll_a_tall_sheet_within_it() {
    let mut a = app();
    a.fullscreen = true;
    let tall: Vec<String> = (0..30).map(|i| format!("row {i}")).collect();
    a.on_front(FrontMsg::Sheet(format!("━━ CONFIG ──\n{}", tall.join("\n"))));
    a.sheet.as_mut().unwrap().page = 10;
    a.on_key(key(KeyCode::Down), Instant::now());
    assert_eq!(a.sheet.as_ref().unwrap().scroll, 1);
    a.on_key(key(KeyCode::PageDown), Instant::now());
    assert_eq!(a.sheet.as_ref().unwrap().scroll, 11);
    a.on_key(key(KeyCode::End), Instant::now());
    assert_eq!(a.sheet.as_ref().unwrap().scroll, 21, "the last row stops at the bottom");
    a.on_key(key(KeyCode::PageDown), Instant::now());
    assert_eq!(a.sheet.as_ref().unwrap().scroll, 21);
    a.on_key(key(KeyCode::Home), Instant::now());
    assert_eq!(a.sheet.as_ref().unwrap().scroll, 0);
    a.on_key(key(KeyCode::Up), Instant::now());
    assert_eq!(a.sheet.as_ref().unwrap().scroll, 0);
}

#[test]
fn inline_a_sheet_is_printed_with_a_blank_line_after_it() {
    let mut a = app();
    let out = a.on_front(FrontMsg::Sheet(COST.into()));
    assert!(matches!(out.as_slice(), [Action::Print(t), Action::Print(blank)] if t == COST && blank.is_empty()));
    assert!(a.sheet.is_none());
}

#[test]
fn a_question_takes_the_screen_from_an_open_sheet() {
    let mut a = app();
    a.fullscreen = true;
    a.on_front(FrontMsg::Sheet(COST.into()));
    let (reply, _answer) = std::sync::mpsc::channel();
    a.on_front(FrontMsg::Confirm { question: "Revert?".into(), reply });
    assert!(a.sheet.is_none());
    assert!(a.confirm.is_some());
}
