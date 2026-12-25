use super::*;
use crate::render::display_width;

#[test]
fn a_row_for_each_server_with_a_column_for_each_provider() {
    let mut p = picker();
    answer(&mut p, Claude, "luna", McpHealth::Connected);
    answer(&mut p, Codex, "luna", McpHealth::Unknown);
    answer(&mut p, Claude, "pw", McpHealth::Failed("spawn npx ENOENT".into()));
    answer(&mut p, Claude, "posthog", McpHealth::NeedsLogin);
    answer(&mut p, Claude, "repotool", McpHealth::Connected);
    assert_eq!(
        p.render(77, Style::off()),
        [
            "━━ MCP SERVERS ────────────────────────── 1 connected · 2 need you · 1 failed",
            "",
            "            claude  codex  grok",
            "ALL MY PROJECTS",
            "▸ luna        ●       ○     –    connected",
            "  pw          ✗       –     –    failed",
            "  posthog     ◌       –     –    needs login",
            "THIS PROJECT",
            "  repotool    ◌       –     –    needs your yes",
            &"┄".repeat(77),
            "https://luna.example/mcp",
            "claude connected · codex set up",
            "",
            "[⏎] open   [a] add   [e] edit   [d] delete   [/] find   [esc] close",
        ],
        "an answer about a server that waits for a yes changes nothing"
    );
}

#[test]
fn a_narrow_screen_keeps_the_state_and_drops_the_columns() {
    let mut p = picker();
    assert!(text(&p).lines().next().is_some_and(|top| top.ends_with("1 needs you · checking…")), "{}", text(&p));
    answer(&mut p, Claude, "luna", McpHealth::NeedsLogin);
    let lines = p.render(40, Style::off());
    assert!(lines.contains(&"▸ luna      ◌ needs login".to_string()), "{lines:#?}");
    let mut long = servers();
    long[0].name = "a-very-long-server-name".into();
    let mut p = McpPicker::new(long, Around { providers: vec![Claude, Codex, Antigravity, Grok], ..around(None) });
    assert!(p.render(60, Style::off()).iter().any(|l| l.contains("a-very-long-server-name")), "the name can be read: {}", p.render(60, Style::off()).join("\n"));
    p.press(Key::Enter);
    assert!(p.render(40, Style::off()).iter().any(|l| l.trim() == "~/.codex/config.toml"), "so can the file: {}", p.render(40, Style::off()).join("\n"));
}

#[test]
fn colour_follows_the_state() {
    use crate::render::look_tests::sgr::{DECIDE, RESET};
    let mut p = picker();
    answer(&mut p, Claude, "posthog", McpHealth::NeedsLogin);
    let row = p.render(77, Style::on()).into_iter().find(|l| l.contains("posthog") && l.contains("needs login")).unwrap();
    assert!(row.contains(&format!("{DECIDE}needs login{RESET}")), "a login to make is amber: {row:?}");
}

#[test]
fn the_card_has_the_whole_address_each_file_and_each_reason() {
    let mut list = servers();
    list[0].held[1].target = "https://other.example/mcp".into();
    let mut p = McpPicker::new(list, around(None));
    answer(&mut p, Claude, "luna", McpHealth::Failed("ENOENT: no such file or directory, posix_spawn '/nope/missing-binary' in this folder".into()));
    answer(&mut p, Codex, "luna", McpHealth::Unknown);
    p.press(Key::Enter);
    assert_eq!(
        p.render(60, Style::off()),
        [
            "━━ LUNA ──────────────────────────────────── all my projects",
            "",
            "https://luna.example/mcp",
            "",
            "PROVIDERS ──────────────────────────────────────────────────",
            "  ✗ claude  failed          ~/.claude.json",
            "            ENOENT: no such file or directory, posix_spawn",
            "            '/nope/missing-binary' in this folder",
            "  ○ codex   set up          ~/.codex/config.toml",
            "            https://other.example/mcp",
            "  – grok    not added       but it also reads Claude's",
            "",
            "ACTIONS ────────────────────────────────────────────────────",
            "▸ Log in with claude",
            "  Log in with codex",
            "  Edit, or add it to more providers",
            "  Delete",
            "  Back",
            "",
            "[↑↓] choose   [⏎] run   [esc] back",
        ]
    );
}

#[test]
fn a_card_says_what_to_do_about_a_server_it_cannot_change() {
    let card = |server: Listed| {
        let mut p = McpPicker::new(vec![server], around(None));
        p.press(Key::Enter);
        text(&p)
    };
    let one = |place| server("one", place, vec![Held { file: None, ..held(Claude, "claude.ai connector", McpHealth::Connected) }]);
    assert!(card(servers().remove(3)).contains("/mcp approve repotool") && card(servers().remove(3)).contains(".mcp.json"));
    assert!(card(one(Place::Plugin)).contains("/plugin") && !card(one(Place::Plugin)).contains("not added"));
    assert!(card(one(Place::ClaudeAi)).contains("claude.ai") && !card(one(Place::ClaudeAi)).contains("Log in"));
    assert!(card(server("kael", Place::Kael, Vec::new())).contains("/agents off turns it off"));
    assert!(card(server("g", Place::Everywhere, vec![held(Grok, "x", McpHealth::Unknown)])).contains("~/.grok/config.toml"));
    let above = server("up", Place::Project, vec![Held { file: Some("/.mcp.json".into()), ..held(Claude, "x", McpHealth::Unknown) }]);
    assert!(card(above.clone()).contains("edit the file above") && !card(above).contains("Delete"));
}

#[test]
fn hostile_names_cannot_drive_the_terminal_or_overflow() {
    let long = format!("go\x1b[2J{}", "x".repeat(200));
    let failed = McpHealth::Failed(format!("bad\x1b]0;title\x07{}", "z".repeat(300)));
    let mut p = McpPicker::new(vec![server(&long, Place::Project, vec![held(Claude, &format!("https://\x1b[31m{}", "y".repeat(300)), failed)])], around(None));
    for opened in [false, true] {
        for width in [24, 40, 70, 120] {
            let lines = p.render(width, Style::off());
            assert!(lines.iter().all(|l| !l.contains('\x1b') && display_width(l) <= width), "{opened} {width}: {lines:?}");
        }
        p.press(Key::Enter);
    }
}

#[test]
fn a_server_that_is_off_or_not_used_says_so_and_is_not_counted() {
    let health = |health, hidden| Held { hidden, ..held(Claude, "x", health) };
    let list = vec![
        server("off", Place::Everywhere, vec![health(McpHealth::Disabled, None), held(Codex, "x", McpHealth::Unknown)]),
        server("mine", Place::Everywhere, vec![health(McpHealth::Failed("no".into()), Some("this project has one of the same name"))]),
    ];
    let mut p = McpPicker::new(list, around(None));
    let t = text(&p);
    assert!(t.contains("2 servers\n"), "none of them failed: {t}");
    assert!(t.contains("▸ off     ○       ○     –    set up") && t.contains("  mine    ○       –     –    not used"), "{t}");
    assert!(t.contains("claude off · codex set up"), "{t}");
    p.press(Key::Down);
    assert!(text(&p).contains("claude doesn't use it"), "{}", text(&p));
    p.press(Key::Enter);
    assert!(text(&p).contains("○ claude  not used") && text(&p).contains("this project has one of the same name"), "{}", text(&p));
}

#[test]
fn a_provider_that_could_not_check_leaves_its_servers_as_they_were() {
    let mut p = picker();
    p.take_in(&Answer::None { provider: Claude, why: "`claude` was not found".into() });
    let t = text(&p);
    assert!(t.contains("claude couldn't check its servers: `claude` was not found") && !t.contains("failed") && t.contains("▸ luna        ○       ·"), "{t}");
}
