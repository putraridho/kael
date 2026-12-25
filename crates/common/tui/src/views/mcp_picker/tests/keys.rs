use super::*;

#[test]
fn the_keys_of_the_list_are_the_same_in_every_screen() {
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    let ctrl = |c| Key::of(&KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL));
    assert_eq!([ctrl('c'), ctrl('d'), ctrl('p'), ctrl('n'), ctrl('a')], [Some(Key::Interrupt), Some(Key::Cancel), Some(Key::Up), Some(Key::Down), None]);
    let plain = |code| Key::of(&crate::views::interactive::plain(code));
    assert_eq!([plain(KeyCode::Esc), plain(KeyCode::Char('d')), plain(KeyCode::Tab)], [Some(Key::Cancel), Some(Key::Char('d')), None]);
}

#[test]
fn the_screen_is_never_overfull_and_shows_what_is_selected() {
    let long = McpHealth::Failed("a reason that goes on and on ".repeat(40));
    for rows in [10, 12, 18, 24, 50] {
        let mut list = servers();
        list.extend((0..40).map(|i| server(&format!("s{i}"), Place::Project, vec![held(Claude, "https://x", long.clone()), held(Codex, "https://x", long.clone())])));
        let notes = vec!["this project comes with an MCP server, repotool (extra tools for the model). It is off until you say yes: /mcp approve".into()];
        let mut p = McpPicker::new(list, Around { notes, ..around(Some(rows)) });
        for key in [Key::Down, Key::Char('/'), Key::Char('s'), Key::PageDown, Key::Down, Key::Enter, Key::Down, Key::Down] {
            p.press(key);
            let shown = p.render(80, Style::off()).join("\n");
            assert!(shown.lines().count() < rows - 1, "{rows} rows, after {key:?}: {shown}");
            assert!(shown.lines().last().is_some_and(|keys| keys.contains("[esc]")), "the keys stay: {shown}");
            assert!(shown.contains("▸ "), "{rows} rows, after {key:?}, no cursor: {shown}");
        }
    }
}
