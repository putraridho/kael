use super::*;
use kael_backend::infrastructure::mcp_discovery::McpTransport;
use kael_backend::infrastructure::mcp_server::group;

use crate::render::display_width;

#[test]
fn one_row_per_server_with_its_providers() {
    let t = text(&McpPicker::new(servers(), 10));
    assert!(t.contains("▸ · luna"), "{t}");
    assert!(t.contains("claude · codex   http"), "{t}");
    assert!(t.contains("claude           stdio"), "{t}");
    assert_eq!(t.lines().filter(|l| l.contains("· luna")).count(), 1, "{t}");
    assert!(t.contains("checking servers…"), "{t}");
}

#[test]
fn answers_fill_in_the_dots() {
    let mut p = McpPicker::new(servers(), 10);
    p.set_health("luna", McpScope::Claude, McpHealth::Connected);
    p.set_health("luna", McpScope::Codex, McpHealth::Unknown);
    p.set_health(
        "pw",
        McpScope::Claude,
        McpHealth::Failed("spawn npx ENOENT".into()),
    );
    p.set_health("posthog", McpScope::Claude, McpHealth::NeedsLogin);
    p.set_health("nobody", McpScope::Claude, McpHealth::Connected);
    let t = text(&p);
    assert!(t.contains("▸ ● luna"), "{t}");
    assert!(t.contains("✗ pw") && t.contains("failed"), "{t}");
    assert!(t.contains("◌ posthog") && t.contains("needs login"), "{t}");
    assert!(!t.contains("checking servers…"), "{t}");
    assert!(t.starts_with("━━ MCP SERVERS ─") && t.lines().next().unwrap().ends_with(" 1 connected · 1 needs login · 1 failed"), "{t}");
}

#[test]
fn the_list_opens_under_a_bright_rule_with_a_filter_and_the_selected_server_below() {
    let mut p = McpPicker::new(servers(), 10);
    p.set_health("luna", McpScope::Claude, McpHealth::Connected);
    p.set_health("luna", McpScope::Codex, McpHealth::Connected);
    let lines = p.render(70, Style::off());
    assert!(lines[0].starts_with("━━ MCP SERVERS ─") && lines[0].ends_with("1 connected · checking servers…"), "{lines:?}");
    assert_eq!(lines[2], "› filter servers");
    assert_eq!(lines[3], "─".repeat(70));
    assert!(lines[4].starts_with("▸ ● luna") && lines[4].ends_with("connected"), "{lines:?}");
    let rule = lines.iter().position(|l| l.starts_with('┄')).expect("dashed rule");
    assert!(lines[rule + 1].starts_with("luna  https://luna.example/mcp · http"), "{lines:?}");
    assert_eq!(lines[rule + 2], "via claude connected · codex connected");
    assert_eq!(lines.last().unwrap(), "[↑↓] move   [⏎] open   [esc] close   /mcp add adds a server");
}

#[test]
fn colour_follows_the_state() {
    use crate::render::look_tests::sgr::{DECIDE, RESET};
    let mut p = McpPicker::new(servers(), 10);
    p.set_health("posthog", McpScope::Claude, McpHealth::NeedsLogin);
    let row = p.render(70, Style::on()).into_iter().find(|l| l.contains("posthog") && l.contains("needs login")).unwrap();
    assert!(row.contains(&format!("{DECIDE}needs login{RESET}")), "a login to make is amber: {row:?}");
}

#[test]
fn a_stdio_server_has_no_login() {
    let mut p = McpPicker::new(servers(), 10);
    p.press(Key::Down);
    p.press(Key::Enter);
    let t = text(&p);
    assert!(
        t.contains("No login needed") && t.contains("▸ Back") && !t.contains("Log in"),
        "{t}"
    );
}

#[test]
fn the_card_says_why_a_provider_failed() {
    let mut p = McpPicker::new(servers(), 10);
    p.set_health(
        "luna",
        McpScope::Codex,
        McpHealth::Failed("connection refused".into()),
    );
    p.press(Key::Enter);
    let t = text(&p);
    assert!(t.contains("· claude  checking"), "{t}");
    assert!(t.contains("✗ codex   failed — connection refused"), "{t}");
}

#[test]
fn hostile_names_cannot_drive_the_terminal_or_overflow() {
    let long = format!("go\x1b[2J{}", "x".repeat(200));
    let mut rows = vec![row(&long, McpScope::Claude, McpTransport::Http)];
    rows[0].target = format!("https://\x1b[31m{}", "y".repeat(300));
    let mut p = McpPicker::new(group(&rows), 10);
    p.set_health(
        &long,
        McpScope::Claude,
        McpHealth::Failed(format!("bad\x1b]0;title\x07{}", "z".repeat(300))),
    );
    for width in [24, 40, 70] {
        let lines = p.render(width, Style::off());
        assert!(
            lines
                .iter()
                .all(|l| !l.contains('\x1b') && display_width(l) <= width),
            "{width}: {lines:?}"
        );
    }
    p.press(Key::Enter);
    for width in [24, 40, 70] {
        let lines = p.render(width, Style::off());
        assert!(
            lines
                .iter()
                .all(|l| !l.contains('\x1b') && display_width(l) <= width),
            "{width}: {lines:?}"
        );
    }
}
