use super::*;
use crate::render::look_tests::sgr::*;

#[test]
fn the_idle_screen_is_the_header_the_prompt_on_its_underline_and_the_status_line() {
    let a = app();
    let f = render(&a, 70, Instant::now(), OFF);
    assert!(f.rows[0].starts_with("KAEL ── /nonexistent ─") && f.rows[0].ends_with("─ auto · no provider ready · /doctor"), "the header: {}", f.rows[0]);
    assert_eq!(f.rows[1], "› ask anything · / commands · @ files · ! shell");
    assert_eq!(f.rows[2], "─".repeat(69), "the underline, not a box");
    assert!(f.rows[3].starts_with("EDIT   auto ") && f.rows[3].ends_with("[shift+tab] mode   [ctrl p] commands   [?] keys"), "the mode word, what's happening, the keycaps: {}", f.rows[3]);
    assert_eq!(display_width(&f.rows[3]), 69);
    assert_eq!(render(&a, 40, Instant::now(), OFF).rows[3], "EDIT   auto            [shift+tab] mode", "a hint that does not fit is left off whole");
    assert_eq!(f.rows.len(), 4, "nothing else is boxed or listed: {:?}", f.rows);
    assert_eq!(f.cursor, Some((1, 2)));
    let on = render(&a, 70, Instant::now(), ON);
    assert!(on.rows[1].ends_with(&format!("{FAINT}ask anything · / commands · @ files · ! shell{RESET}")), "{:?}", on.rows[1]);
    assert_eq!(on.rows[2], format!("{EMPTY}{}{RESET}", "─".repeat(69)));
}

#[test]
fn a_shell_command_shows_after_an_amber_dollar_and_the_status_line_says_shell() {
    let mut a = app();
    typed(&mut a, "!npm run lint");
    let f = render(&a, 90, Instant::now(), OFF);
    assert_eq!(f.rows[1], "$ npm run lint");
    assert!(f.rows[3].starts_with("SHELL   runs in /nonexistent") && f.rows[3].ends_with("[enter] run   [backspace] on empty: back to chat"), "{}", f.rows[3]);
    assert_eq!(f.cursor, Some((1, 14)), "the cursor stays after the command, the `!` left off");
    let on = render(&a, 70, Instant::now(), ON);
    assert!(on.rows[1].starts_with(&format!("{DECIDE}${RESET}")) && on.rows[3].starts_with(&format!("{DECIDE}SHELL{RESET}")), "{:?}", on.rows);
}

#[test]
fn a_suggestion_takes_the_placeholders_place_and_ghost_text_follows_the_typed_text() {
    let mut a = app();
    a.suggestion = Some("commit this and tag v1.1.0".into());
    let f = render(&a, 70, Instant::now(), OFF);
    assert!(f.rows[1].trim_end() == "› commit this and tag v1.1.0    → to accept", "{}", f.rows[1]);
    assert_eq!(f.cursor, Some((1, 2)), "the cursor sits before the suggestion");

    let mut typing = App::new(Path::new("/nonexistent").into(), History::from_entries(&["fix the parser"]), kael_approval::domain::mode::Mode::Edit, "auto".into(), Vec::new());
    typed(&mut typing, "fix t");
    let f = render(&typing, 70, Instant::now(), OFF);
    assert_eq!(f.rows[1], "› fix the parser");
    assert_eq!(f.cursor, Some((1, 7)), "the cursor stays after what was typed");
    let on = render(&typing, 70, Instant::now(), ON);
    assert!(on.rows[1].contains(&format!("{FAINT}he parser{RESET}")), "the ghost text is faint: {:?}", on.rows[1]);
}

#[test]
fn typing_a_slash_opens_the_menu_above_the_box_with_names_and_descriptions() {
    let mut a = app();
    typed(&mut a, "/");
    let f = render(&a, 80, Instant::now(), OFF);
    let s = f.rows.join("\n");
    let box_top = f.rows.iter().rposition(|r| r.starts_with("› /")).unwrap_or(0);
    let selected = f.rows.iter().position(|r| r.starts_with("▸ Pin or toggle a model") && r.ends_with(" /model")).unwrap_or(usize::MAX);
    assert!(selected < box_top, "the menu sits above the box, the first command selected: {s}");
    assert!(f.rows[1].starts_with("━━ COMMANDS ─") && f.rows[1].ends_with(" ctrl p · or / in the box"), "the title set into a bright rule: {}", f.rows[1]);
    assert_eq!(f.rows[2], "MODEL & ROUTING", "rows sit under their group, no second filter row (the input shows what was typed): {s}");
    assert_eq!(f.rows.iter().filter(|r| r.starts_with("› ")).count(), 1, "one prompt only: {s}");
    assert!(!s.contains("/effort ["), "arguments stay out of the list: {s}");
    let dashed = f.rows.iter().position(|r| r.starts_with('┄')).expect("a dashed rule before the detail");
    assert_eq!(f.rows[2..dashed].iter().filter(|r| r.starts_with("▸ ") || r.starts_with("  ")).count(), MENU_ROWS);
    assert_eq!(f.rows[dashed + 1], "/model [target]", "the detail names the selected command with its arguments: {s}");
    assert_eq!(f.rows[dashed + 2..dashed + 4].join(" "), "Pin a model or provider, auto to let the router choose, or <provider>:<model> on|off to enable or disable a model in routing", "the whole sentence over two rows, without backticks");
    assert!(f.rows[box_top - 1].starts_with("[↑↓] move   [enter] run   [esc] close") && f.rows[box_top - 1].ends_with(&format!(" {} commands", crate::render::COMMANDS.len())), "keycaps and the count close the menu: {s}");
    assert!(f.rows[2..dashed].iter().all(|r| !r.contains('`') && display_width(r) <= 79), "short rows, no backticks: {s}");
    a.on_key(KeyEvent::new(KeyCode::Down, KeyModifiers::NONE), Instant::now());
    assert!(screen(&a, 80).contains("\n/provider auto|off\n"), "the detail follows the selection");
    let on = render(&a, 80, Instant::now(), ON);
    let row = on.rows.iter().find(|r| strip_ansi(r).starts_with("▸ Route by task or by tier only")).expect("the selected row");
    assert!(!row.contains("\x1b[48;"), "{row:?}");
    assert!(on.rows.iter().all(|r| display_width(&strip_ansi(r)) <= 79), "{:?}", on.rows);
}

#[test]
fn a_long_message_wraps_above_the_underline_and_the_cursor_follows() {
    let mut a = app();
    typed(&mut a, &"word ".repeat(20));
    let f = render(&a, 40, Instant::now(), OFF);
    assert_eq!(f.rows[1], format!("› {}", "word ".repeat(7).trim_end()));
    assert_eq!(f.rows[2], format!("  {}", "word ".repeat(7).trim_end()));
    assert_eq!(f.rows[3], format!("  {}", "word ".repeat(6)));
    assert_eq!(f.rows[4], "─".repeat(39));
    assert_eq!(f.cursor, Some((3, 32)));
    typed(&mut a, &"word ".repeat(60));
    let f = render(&a, 40, Instant::now(), OFF);
    let under = f.rows.iter().position(|r| r.starts_with('─')).unwrap_or_default();
    assert_eq!(under, 1 + INPUT_ROWS, "{:?}", f.rows);
    assert!(f.rows[1].starts_with("  word"), "the first row scrolled away: {:?}", f.rows);
    assert_eq!(f.cursor.map(|c| c.0), Some(INPUT_ROWS), "the cursor on the last text row");
    assert!(f.rows[under + 1].contains("12 lin"), "{}", f.rows[under + 1]);
}

#[test]
fn a_notice_takes_the_place_of_the_keys_and_the_mode_is_named_not_only_coloured() {
    let mut a = app();
    a.notice = Some(("Press Ctrl-C again to exit".into(), Instant::now()));
    let s = screen(&a, 80);
    assert_eq!(s.lines().last(), Some("EDIT   Press Ctrl-C again to exit"), "{s}");
    a.mode = kael_approval::domain::mode::Mode::Plan;
    assert!(screen(&a, 80).lines().last().is_some_and(|l| l.starts_with("PLAN   ")));
}

