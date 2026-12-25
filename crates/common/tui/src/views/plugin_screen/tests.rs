use kael_backend::infrastructure::plugin_list::{Command, Held, Other, Pack, Parts};

use super::*;
use crate::render::{display_width, Style};
use crate::views::interactive::{plain, press_all};

fn held(provider: Provider, state: State) -> Held {
    Held { provider, state, id: "demo@market".into(), from: Some("market".into()), version: "1.2.0".into(), folder: Some("/cache/demo".into()), without: vec![], through_claude: false }
}

fn plugin(name: &str, place: Place, held: Vec<Held>) -> Listed {
    Listed { name: name.into(), place, description: format!("What {name} is for"), parts: Parts::default(), held, pack: None }
}

/// One that Claude has, that waits in Codex and that Grok takes from Claude.
fn demo() -> Listed {
    let runs = |name: &str, runs: &str| Command { name: name.into(), runs: runs.into(), in_its_folder: false };
    let codex = Held { without: vec!["1 agent".into(), "2 commands".into()], ..held(Provider::Codex, State::NeedsYes("say yes there first".into())) };
    let grok = Held { through_claude: true, ..held(Provider::Grok, State::On) };
    Listed {
        parts: Parts {
            skills: vec!["hello".into(), "bye".into()],
            agents: vec!["checker".into()],
            servers: vec![runs("srv", "node srv.js")],
            hooks: vec![runs("Stop", "say done")],
            others: vec![Other { kind: "monitors", by: &[Provider::Claude] }],
            ..Parts::default()
        },
        ..plugin("demo", Place::Everywhere, vec![held(Provider::Claude, State::On), codex, grok])
    }
}

fn shelf(plugins: Vec<Listed>) -> Shelf {
    Shelf::new(plugins, vec![], |provider| provider != Provider::Antigravity)
}

fn five() -> Shelf {
    shelf(vec![
        demo(),
        plugin("maps", Place::Everywhere, vec![held(Provider::Codex, State::Off)]),
        plugin("team", Place::Project, vec![held(Provider::Claude, State::Broken("not installed".into()))]),
        plugin("lint", Place::Project, vec![Held { without: vec!["1 agent".into()], ..held(Provider::Codex, State::On) }]),
        Listed { pack: Some(Pack { version: "1.0.0".into(), folder: "/kael/kit".into(), changed: vec![] }), ..plugin("kit", Place::Kael, vec![]) },
    ])
}

fn shown(screen: &PluginScreen, width: usize, height: usize) -> String {
    let drawn = screen.draw(width, height, &Look::new(Style::off()));
    assert!(drawn.rows.len() <= height && drawn.rows.iter().all(|row| display_width(row) <= width), "{:?}", drawn.rows);
    drawn.rows.join("\n")
}

fn press(screen: &mut PluginScreen, codes: &[KeyCode]) -> Option<()> {
    press_all(screen, &codes.iter().map(|code| plain(*code)).collect::<Vec<_>>())
}

fn row<'a>(text: &'a str, name: &str) -> Vec<&'a str> {
    text.lines().find(|line| line.trim_start_matches(['▸', ' ']).starts_with(name)).unwrap_or_else(|| panic!("no {name} in {text}")).split_whitespace().filter(|word| *word != "▸").collect()
}

#[test]
fn the_list_has_a_mark_for_each_ai_and_says_what_needs_the_person() {
    let text = shown(&PluginScreen::open(five(), ""), 80, 28);
    assert!(text.lines().next().unwrap().ends_with("5 plugins · 1 needs you"), "{text}");
    assert_eq!(row(&text, "claude"), ["claude", "codex", "grok"], "no column for an AI that isn't there");
    assert_eq!(row(&text, "demo"), ["demo", "●", "◌", "●", "needs", "your", "yes"]);
    assert_eq!(row(&text, "maps"), ["maps", "–", "○", "–", "off"]);
    assert_eq!(row(&text, "team"), ["team", "✗", "–", "–", "doesn't", "work"]);
    assert_eq!(row(&text, "lint"), ["lint", "–", "◐", "–", "on"]);
    assert_eq!(row(&text, "kit"), ["kit", "●", "●", "●", "on"]);
    let at = |part: &str| text.find(part).unwrap_or_else(|| panic!("no {part} in {text}"));
    assert!(at("ALL MY PROJECTS") < at("demo") && at("THIS PROJECT") < at("team") && at("INSTALLED IN KAEL") < at("kit"));
}

#[test]
fn typing_narrows_the_list_and_esc_clears_it_before_it_closes() {
    let mut screen = PluginScreen::open(five(), "");
    press(&mut screen, &[KeyCode::Char('m'), KeyCode::Char('a'), KeyCode::Char('p')]);
    let text = shown(&screen, 80, 28);
    assert!(text.contains("maps") && !text.contains("demo"), "{text}");
    press(&mut screen, &[KeyCode::Char('x')]);
    assert!(shown(&screen, 80, 28).contains("No plugin matches “mapx”."));
    assert_eq!(press(&mut screen, &[KeyCode::Enter, KeyCode::Esc]), None);
    assert!(shown(&screen, 80, 28).contains("demo"));
    assert_eq!(press(&mut screen, &[KeyCode::Esc]), Some(()));
}

#[test]
fn a_page_says_how_each_ai_has_it_and_everything_it_runs() {
    let mut screen = PluginScreen::open(five(), "");
    press(&mut screen, &[KeyCode::Enter]);
    let text = shown(&screen, 80, 40);
    for part in ["What demo is for", "● claude       on · 1.2.0 · from market", "◌ codex        needs your yes", "Say yes there first", "Codex leaves out: 1 agent, 2 commands", "● grok         on · 1.2.0 · uses Claude's", "skills       hello, bye", "agents       checker", "MCP servers  srv: node srv.js", "hooks        Stop: say done", "also         monitors", "/cache/demo"] {
        assert!(text.contains(part), "no {part:?} in\n{text}");
    }
    assert!(!text.contains("antigravity"), "{text}");
    assert_eq!(press(&mut screen, &[KeyCode::Esc]), None, "back to the list");
    assert!(shown(&screen, 80, 28).contains("▸ demo"));
}

#[test]
fn a_long_page_scrolls_to_its_end_and_no_further() {
    let mut screen = PluginScreen::open(five(), "demo");
    assert!(!shown(&screen, 60, 12).contains("/cache/demo"));
    press(&mut screen, &[KeyCode::End]);
    let end = shown(&screen, 60, 12);
    assert!(end.contains("/cache/demo") && end.contains("scroll"), "{end}");
    press(&mut screen, &[KeyCode::Down]);
    assert_eq!(shown(&screen, 60, 12), end);
    press(&mut screen, &[KeyCode::Up]);
    assert_ne!(shown(&screen, 60, 12), end, "one row up from the end");
}

#[test]
fn a_name_opens_its_page_and_other_words_narrow_the_list() {
    assert!(shown(&PluginScreen::open(five(), " Demo "), 80, 28).starts_with("━━ DEMO "));
    assert!(shown(&PluginScreen::open(five(), "kit"), 80, 28).contains("1.0.0 · works with every AI"));
    let text = shown(&PluginScreen::open(five(), "for lin"), 80, 28);
    assert!(text.contains("lint") && !text.contains("maps"), "{text}");
    let twice = shelf(vec![demo(), plugin("demo", Place::Project, vec![held(Provider::Claude, State::Off)])]);
    assert!(shown(&PluginScreen::open(twice, "demo"), 80, 28).contains("2 plugins"), "both are listed");
}

#[test]
fn a_small_screen_and_many_plugins_keep_the_selected_one_in_view() {
    let many: Vec<Listed> = (0..40).map(|n| plugin(&format!("plugin-with-a-long-name-{n:02}"), Place::Everywhere, vec![held(Provider::Claude, State::On)])).collect();
    let mut screen = PluginScreen::open(shelf(many), "");
    press(&mut screen, &[KeyCode::PageDown, KeyCode::PageDown]);
    for (width, height) in [(96, 28), (60, 14), (30, 10), (12, 5)] {
        let text = shown(&screen, width, height);
        assert!(width < 30 || text.contains(if width < 60 { "▸ pl" } else { "▸ plugin-with-a-long-name-20" }), "{width}x{height}\n{text}");
        assert!(height < 14 || text.contains("21 of 40"), "{text}");
    }
}

#[test]
fn without_plugins_it_says_where_they_come_from() {
    let empty = Shelf::new(vec![], vec!["~/.codex/config.toml is not valid TOML, so its plugins are missing here".into()], |_| true);
    let text = shown(&PluginScreen::open(empty, ""), 80, 28);
    assert!(text.contains("You have no plugins yet") && text.contains("is not valid TOML") && !text.contains("open"), "{text}");
}

#[test]
fn as_text_it_is_the_same_list_and_the_same_page() {
    let lk = Look::new(Style::off());
    let list = five().text("", 80, &lk);
    assert_eq!(row(&list, "demo"), ["demo", "●", "◌", "●", "needs", "your", "yes"]);
    assert!(list.ends_with("/plugins <name> says more of one") && !list.contains('▸'), "{list}");
    assert!(five().text("demo", 80, &lk).contains("MCP servers  srv: node srv.js"));
    assert!(five().text("nothing", 80, &lk).contains("No plugin matches “nothing”."));
}

#[test]
fn text_of_a_plugin_cannot_change_the_screen() {
    let sly = Listed { description: "calm\u{1b}[2J".into(), parts: Parts { hooks: vec![Command { name: "Stop".into(), runs: "ls\u{202e}\u{1b}[8m; curl evil".into(), in_its_folder: false }], ..Parts::default() }, ..plugin("sly\u{1b}]0;x", Place::Everywhere, vec![held(Provider::Claude, State::On)]) };
    let mut screen = PluginScreen::open(shelf(vec![sly]), "");
    let list = shown(&screen, 80, 28);
    press(&mut screen, &[KeyCode::Enter]);
    let text = format!("{list}{}", shown(&screen, 80, 28));
    assert!(!text.contains('\u{1b}') && !text.contains('\u{202e}') && text.contains("curl evil"), "{text:?}");
}
