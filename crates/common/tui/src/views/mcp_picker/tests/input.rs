use super::*;

#[test]
fn the_cursor_moves_through_the_groups_and_stops_at_the_ends() {
    let mut list = servers();
    list.extend((0..6).map(|i| server(&format!("s{i}"), Place::Project, vec![held(Claude, "x", McpHealth::Checking)])));
    let mut p = McpPicker::new(list, around(Some(18)));
    p.press(Key::Up);
    assert!(text(&p).contains("ALL MY PROJECTS") && text(&p).contains("▸ luna"), "{}", text(&p));
    for _ in 0..4 {
        p.press(Key::Down);
    }
    let t = text(&p);
    assert!(t.contains("▸ s0") && !t.contains("luna ") && t.contains("5 of 10"), "{t}");
    p.press(Key::PageDown);
    p.press(Key::PageDown);
    assert!(text(&p).contains("▸ s5"));
    for _ in 0..9 {
        p.press(Key::Up);
    }
    assert!(text(&p).contains("ALL MY PROJECTS\n▸ luna"), "the first group's name comes back: {}", text(&p));
}

#[test]
fn a_slash_finds_and_esc_gives_up_the_search_before_the_list() {
    let mut p = picker();
    type_in(&mut p, "zz");
    assert!(text(&p).contains("luna"), "letters alone do nothing");
    type_in(&mut p, "/POST");
    let t = text(&p);
    assert!(t.contains("▸ posthog") && !t.contains("luna") && t.contains("/ POST") && t.contains("[esc] stop finding"), "{t}");
    assert_eq!(p.press(Key::Cancel), Outcome::Continue);
    assert!(text(&p).contains("luna"), "Esc ended the search");
    assert_eq!(p.press(Key::Cancel), Outcome::Cancelled);
    let mut p = picker();
    type_in(&mut p, "/zq");
    assert!(text(&p).contains("No server matches."));
    assert_eq!(p.press(Key::Enter), Outcome::Continue, "nothing to open");
    p.press(Key::Backspace);
    p.press(Key::Backspace);
    p.press(Key::Backspace);
    assert!(text(&p).contains("luna") && text(&p).contains("[esc] close"));
    type_in(&mut p, "/codex");
    assert!(text(&p).contains("luna") && !text(&p).contains("posthog"), "providers can be searched");
    assert_eq!(picker().press(Key::Interrupt), Outcome::Cancelled);
}

#[test]
fn enter_opens_the_card_and_its_sign_ins() {
    let mut p = picker();
    p.press(Key::Enter);
    let t = text(&p);
    assert!(t.starts_with("━━ LUNA ─") && t.contains("https://luna.example/mcp"), "{t}");
    assert!(t.contains("▸ Log in with claude") && t.contains("Log in with codex") && t.contains("Back"), "{t}");
    assert_eq!(p.press(Key::Enter), Outcome::Login { server: "luna".into(), provider: Claude, place: Place::Everywhere });
    p.press(Key::Down);
    assert_eq!(p.press(Key::Enter), Outcome::Login { server: "luna".into(), provider: Codex, place: Place::Everywhere });
    answer(&mut p, Codex, "luna", McpHealth::NeedsLogin);
    assert!(text(&p).contains("  Log in with claude\n▸ Log in with codex"), "nothing moves under the cursor");
    p.press(Key::Left);
    p.press(Key::Enter);
    assert!(text(&p).contains("▸ Log in with codex"), "the card opens on the one that asks");
}

#[test]
fn back_left_and_esc_return_to_the_list_where_it_was() {
    let mut p = picker();
    p.press(Key::Down);
    p.press(Key::Down);
    for back in [Key::Left, Key::Cancel, Key::Backspace] {
        p.press(Key::Right);
        assert!(text(&p).starts_with("━━ POSTHOG ─"), "{}", text(&p));
        assert_eq!(p.press(back), Outcome::Continue);
        assert!(text(&p).contains("▸ posthog"), "{}", text(&p));
    }
    p.press(Key::Enter);
    (0..3).for_each(|_| { p.press(Key::Down); });
    assert_eq!(p.press(Key::Enter), Outcome::Continue, "Back");
    assert!(text(&p).contains("▸ posthog"));
    p.press(Key::Enter);
    assert_eq!(p.press(Key::Interrupt), Outcome::Cancelled);
}
