use super::*;

#[test]
fn arrows_and_text_decode_to_keys() {
    assert_eq!(decode(b"\x1b[A"), vec![Key::Up]);
    assert_eq!(decode(b"\x1bOB"), vec![Key::Down]);
    assert_eq!(decode(b"\x1b[C"), vec![Key::Right]);
    assert_eq!(decode(b"\x1bOD"), vec![Key::Left]);
    assert_eq!(decode(b"\x1b[5~"), vec![Key::PageUp]);
    assert_eq!(decode(b"\x1b"), vec![Key::Cancel]);
    assert_eq!(decode(b"\x1b[H"), vec![]);
    assert_eq!(decode(b"\r"), vec![Key::Enter]);
    assert_eq!(decode(b"\x03"), vec![Key::Interrupt]);
    assert_eq!(decode(b"\x1b[B\x1b[Bx\x1b[200~\x1bq\x1b"), vec![Key::Down, Key::Down, Key::Char('x'), Key::Cancel], "a held key");
    assert_eq!(decode(b"\x1b\x1b"), vec![Key::Cancel, Key::Cancel], "two quick ones");
    assert_eq!(decode(b"lu"), vec![Key::Char('l'), Key::Char('u')]);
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
