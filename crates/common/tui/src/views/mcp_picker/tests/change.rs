use super::*;
use crossterm::event::KeyCode;

fn said(done: bool, text: &str) -> Said {
    Said { done, half: false, text: text.into() }
}

#[test]
fn d_asks_and_only_y_deletes() {
    let mut list = servers();
    list[0].held[0].values = vec!["LUNA_KEY".into()];
    list[0].held[1].target = "https://other.example/mcp?key=••••".into();
    list[0].held.push(held(Grok, "https://luna.example/mcp", McpHealth::Unknown));
    let mut p = McpPicker::new(list, around(None));
    p.press(Key::Char('d'));
    let t = text(&p);
    assert!(t.starts_with("━━ DELETE LUNA? ─") && t.contains("https://luna.example/mcp"), "{t}");
    assert!(t.contains("▸ ✗ claude  goes from ~/.claude.json") && t.contains("  ✗ codex   goes from ~/.codex/config.toml\n            https://other.example/mcp?key=••••"), "{t}");
    assert!(t.contains("LUNA_KEY goes too, with what it is set to. Kael keeps no copy.") && t.contains("✗ grok    goes from ~/.grok/config.toml") && t.contains("[y] delete from 3"), "{t}");
    p.press(Key::Down);
    p.press(Key::Down);
    p.press(Key::Char(' '));
    p.press(Key::Up);
    p.press(Key::Up);
    for key in [Key::Enter, Key::Right, Key::Char('d')] {
        assert_eq!(p.press(key), Outcome::Continue);
        assert!(text(&p).contains("DELETE LUNA?"), "{key:?}");
    }
    for event in [Event::Text("dy".into()), Event::Paste("y".into())] {
        assert_eq!(p.take(event), Outcome::Continue, "what was pasted is no answer");
    }
    assert_eq!(p.render(40, Style::off()).split_off(p.render(40, Style::off()).len() - 2), ["[y] delete from 2", "[space] leave one out   [n] keep it"]);
    p.press(Key::Char(' '));
    let t = text(&p);
    assert!(t.contains("▸ ○ claude  stays in ~/.claude.json") && !t.contains("LUNA_KEY") && t.contains("The key in it goes too") && t.contains("[y] delete "), "{t}");
    p.press(Key::Down);
    p.press(Key::Char(' '));
    assert!(!text(&p).contains("[y]"));
    assert_eq!(p.press(Key::Char('y')), Outcome::Continue, "nothing is left to delete");
    p.press(Key::Char(' '));
    let Outcome::Change(change) = p.press(Key::Char('Y')) else { panic!("y deletes") };
    let Change::Remove { name, from, .. } = &change else { panic!("{change:?}") };
    assert_eq!((name.as_str(), from.iter().map(|(place, held)| (*place, held.provider)).collect::<Vec<_>>()), ("luna", vec![(Place::Everywhere, Codex)]));
    assert!(!p.changed(&change, vec![said(true, "removed luna from codex"), said(false, "not removed from claude: why")], servers()[1..].to_vec(), around(None)));
    let t = text(&p);
    assert!(t.contains("✓ removed luna from codex\n✗ not removed from claude: why") && t.contains("▸ pw"), "{t}");
    p.press(Key::Char('d'));
    p.press(Key::Cancel);
    assert!(!text(&p).contains("removed luna"), "it was seen");
    assert_eq!(p.take_said().len(), 2, "but is told again once the list is closed");
    for no in [Key::Char('n'), Key::Cancel, Key::Left] {
        p.press(Key::Char('d'));
        assert!(text(&p).contains("DELETE PW?") && !text(&p).contains("leave one out"));
        p.press(no);
        assert!(text(&p).contains("▸ pw"));
    }
}

#[test]
fn a_short_window_shows_where_it_goes_from_and_how_to_answer() {
    let mut list = servers();
    list[0].held = [Claude, Codex, Antigravity, Grok].map(|provider| held(provider, &format!("https://{}.example", provider.name()), McpHealth::Unknown)).to_vec();
    let around = |rows| Around { providers: Provider::ALL.to_vec(), ..around(Some(rows)) };
    let mut p = McpPicker::new(list, around(12));
    p.press(Key::Char('d'));
    let t = text(&p);
    assert!(["claude", "codex", "antigravity", "grok"].iter().all(|name| t.contains(&format!("✗ {name}"))) && t.contains("[y] delete from 4"), "{t}");
    p = McpPicker::new(p.list.clone(), around(7));
    p.press(Key::Char('d'));
    (0..3).for_each(|_| { p.press(Key::Down); });
    let t = text(&p);
    assert!(t.contains("4 of 4") && t.contains("▸ ✗ grok") && !t.contains("✗ claude") && t.contains("[y] delete from 4") && t.lines().count() <= 5, "{t}");
}

#[test]
fn a_file_that_kael_can_t_change_is_named() {
    let dir = std::env::temp_dir().join(format!("kael-by-hand-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("mcp_config.json");
    std::fs::write(&file, "{} // mine").unwrap();
    let mut list = servers();
    list[0].held.push(Held { file: Some(file.clone()), ..held(Antigravity, "x", McpHealth::Unknown) });
    let mut p = McpPicker::new(list, around(None));
    p.press(Key::Char('d'));
    let t = p.render(200, Style::off()).join("\n");
    let _ = std::fs::remove_dir_all(&dir);
    assert!(t.contains(&format!("It stays in {}: take it out there by hand.", file.display())) && t.contains("[y] delete from 2"), "{t}");
}

#[test]
fn what_is_managed_elsewhere_opens_its_card_instead() {
    let mut p = McpPicker::new(vec![server("claude.ai Mail", Place::ClaudeAi, vec![Held { file: None, ..held(Claude, "x", McpHealth::Connected) }])], around(None));
    p.press(Key::Char('d'));
    let t = text(&p);
    assert!(t.contains("━━ CLAUDE.AI MAIL ") && t.contains("on claude.ai") && !t.contains("Delete"), "{t}");
    p.press(Key::Char('d'));
    assert!(text(&p).contains("━━ CLAUDE.AI MAIL "));
}

#[test]
fn a_plugins_server_is_changed_where_its_plugin_is() {
    let list = || vec![server("plugin:kit:maps", Place::Plugin, vec![Held { file: None, ..held(Claude, "x", McpHealth::Connected) }, Held { file: None, hidden: Some("another runs"), ..held(Codex, "x", McpHealth::Checking) }])];
    let mut p = McpPicker::new(list(), around(None));
    assert_eq!(p.press(Key::Char('d')), Outcome::Plugin("kit".into()));
    p.press(Key::Enter);
    let t = text(&p);
    assert!(t.contains("from a plugin") && t.contains("Open its plugin") && t.contains("another runs") && t.contains("– grok") && !t.contains("Delete") && !t.contains("also reads"), "{t}");
    assert_eq!((p.press(Key::Char('d')), p.press(Key::Enter)), (Outcome::Plugin("kit".into()), Outcome::Plugin("kit".into())));
}

#[test]
fn a_card_deletes_too_and_a_name_in_two_places_is_one_question() {
    let mut list = servers();
    list.push(server("luna", Place::Project, vec![Held { file: Some("/p/.mcp.json".into()), ..held(Claude, "npx luna", McpHealth::Checking) }]));
    let mut p = McpPicker::new(list, around(None));
    p.press(Key::Enter);
    (0..3).for_each(|_| { p.press(Key::Down); });
    assert!(text(&p).contains("▸ Delete"));
    p.press(Key::Enter);
    let t = text(&p);
    assert!(t.contains("DELETE LUNA?") && t.contains("all my projects") && !t.contains(".mcp.json"), "{t}");
    p.ask_to_delete("luna");
    let t = text(&p);
    assert!(t.contains("in more than one place") && t.contains("goes from .mcp.json") && t.contains("shared in git") && t.contains("[y] delete from 3"), "{t}");
    p.ask_to_delete("nobody");
}

#[test]
fn e_opens_the_form_with_what_is_there_and_a_card_where_nothing_can_be_changed() {
    let dir = std::env::temp_dir().join(format!("kael-edit-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("config.toml");
    std::fs::write(&file, "[mcp_servers.luna]\nurl = \"https://luna.example/mcp\"\n").unwrap();
    let mut list = servers();
    list[0].held = vec![Held { file: Some(file.clone()), ..held(Codex, "https://luna.example/mcp", McpHealth::Unknown) }];
    for card in [false, true] {
        let mut p = McpPicker::new(list.clone(), around(None));
        if card {
            p.press(Key::Enter);
            p.press(Key::Char('e'));
        } else {
            p.press(Key::Char('e'));
        }
        assert!(p.is_adding() && p.draw(77, Style::off()).rows.concat().contains("EDIT LUNA"));
        assert_eq!(p.take(event(KeyCode::Enter)), Outcome::Continue, "nothing was changed");
        assert!(text(&p).contains("▸ luna"));
    }
    std::fs::write(&file, "[mcp_servers.other]\n").unwrap();
    let mut p = McpPicker::new(list, around(None));
    p.press(Key::Char('e'));
    let _ = std::fs::remove_dir_all(&dir);
    assert!(text(&p).contains("✗ luna is not there any more"), "{}", text(&p));
    let mut p = McpPicker::new(vec![server("plugin:kit:maps", Place::Plugin, vec![Held { file: None, ..held(Claude, "x", McpHealth::Connected) }])], around(None));
    p.press(Key::Char('e'));
    assert!(text(&p).contains("Open its plugin"));
}

#[test]
fn a_opens_the_form_and_the_new_server_is_under_the_cursor() {
    let mut p = picker();
    assert_eq!(p.take(event(KeyCode::Char('a'))), Outcome::Continue);
    let drawn = p.draw(77, Style::off());
    assert!(drawn.rows[0].contains("ADD AN MCP SERVER") && drawn.cursor == Some((1, 2)), "{drawn:?}");
    p.take(event(KeyCode::Esc));
    assert!(text(&p).contains("▸ luna"), "Esc goes back to the list");
    p.take(Event::Paste("just words".into()));
    assert!(text(&p).contains("▸ luna"));
    p.take(Event::Paste(r#"{"new": {"command": "x"}, "next": {"command": "y"}}"#.into()));
    let Outcome::Change(change) = p.take(event(KeyCode::Enter)) else { panic!("Enter adds") };
    assert!(matches!(&change, Change::Add(add) if add.name == "new" && add.providers == [Claude, Codex]), "{change:?}");
    assert!(p.changed(&change, vec![said(false, "not added to claude: why")], servers(), around(None)));
    assert!(p.draw(200, Style::off()).rows.join(" ").contains("✗ not added to claude: why"), "saved nowhere: the form stays");
    let mut half = picker();
    half.ask_to_add();
    assert!(!half.changed(&change, vec![Said { half: true, ..said(false, "claude: it is in the file, but waits for your yes") }], servers(), around(None)) && half.take_said().len() == 1, "a file was changed: it is told");
    let mut list = servers();
    list.insert(1, server("new", Place::Everywhere, vec![held(Claude, "x", McpHealth::Checking)]));
    assert!(p.changed(&change, vec![said(true, "added new"), said(false, "not added to codex: why")], list.clone(), around(None)), "the next one of the paste");
    let drawn = p.draw(200, Style::off()).rows.join(" ");
    assert!(drawn.contains("2 of 2") && drawn.contains("✗ The last one: not added to codex: why"), "{drawn}");
    let Outcome::Change(change) = p.take(event(KeyCode::Enter)) else { panic!("Enter adds") };
    list.insert(2, server("next", Place::Everywhere, vec![held(Claude, "y", McpHealth::Checking)]));
    assert!(!p.changed(&change, vec![said(true, "added next")], list, around(None)));
    let t = text(&p);
    assert!(t.contains("▸ next") && t.contains("✓ added new\n✗ not added to codex: why\n✓ added next"), "{t}");
}

#[test]
fn an_empty_list_says_what_to_do() {
    let mut p = McpPicker::new(vec![server("kael", Place::Kael, vec![])], around(None));
    let t = text(&p);
    assert!(t.contains("none yet") && t.contains("Press a, then paste") && t.contains("[a] add a server   [esc] close"), "{t}");
    type_in(&mut p, "/a");
    assert!(text(&p).contains("/ a"), "a letter of the search");
    p.take(Event::Paste("two words".into()));
    assert!(text(&p).contains("/ atwo words"), "{}", text(&p));
}

#[test]
fn letters_that_come_together_are_a_search_only_after_a_slash() {
    let mut p = picker();
    p.take(Event::Text("dy".into()));
    assert!(text(&p).contains("▸ luna"));
    p.take(Event::Text("/pw".into()));
    let t = text(&p);
    assert!(t.contains("/ pw") && t.contains("▸ pw") && !t.contains("luna"), "{t}");
    assert_eq!(p.draw(77, Style::off()).cursor.map(|(_, column)| column), Some(4), "the cursor is in the search");
    p.take(Event::Text("x".repeat(45) + "end"));
    let drawn = p.draw(40, Style::off());
    assert!(drawn.rows.concat().contains("xend") && drawn.cursor.is_some_and(|(_, column)| column < 40), "the end of a long one shows: {drawn:?}");
}

#[test]
fn a_paste_that_is_too_long_is_said_in_the_form() {
    let mut p = picker();
    p.take(Event::TooLong);
    assert!(text(&p).contains("▸ luna"));
    p.ask_to_add();
    p.take(Event::TooLong);
    assert!(p.draw(200, Style::off()).rows.concat().contains("far too long"));
}
