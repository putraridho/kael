use std::cell::RefCell;
use std::sync::{mpsc, Arc, Mutex};

use super::*;
use crate::render::{display_width, Style};
use crate::views::interactive::{plain, press_all};

/// A host whose answers are given by the test, and which says what it was asked.
#[derive(Default)]
struct Fake {
    shelf: Mutex<Vec<SkillItem>>,
    drafted: Mutex<(String, String)>,
    found: Vec<Skill>,
    fails: Mutex<Option<String>>,
    closed: bool,
    no_popular: bool,
    skill_md: String,
    did: Mutex<Vec<String>>,
}

impl Fake {
    fn did(&self, what: String) -> Result<(), String> {
        self.did.lock().unwrap().push(what);
        Ok(())
    }

    fn put(&self, name: &str, body: &str) {
        self.shelf.lock().unwrap().push(item(name, body));
    }
}

struct Host(Arc<Fake>);

fn answered<T: Send + 'static>(r: Result<T, String>) -> Answer<T> {
    let (tx, rx) = mpsc::channel();
    tx.send(r).unwrap();
    rx
}

impl SkillHost for Host {
    fn shelf(&self) -> Vec<SkillItem> {
        self.0.shelf.lock().unwrap().clone()
    }
    fn closed(&self) -> Option<String> {
        self.0.closed.then(|| "Local-only privacy is on.".into())
    }
    fn search(&self, text: &str) -> Option<Answer<Vec<Skill>>> {
        if text.is_empty() && self.0.no_popular {
            return None;
        }
        self.0.did(format!("search {text}")).unwrap();
        if let Some(e) = self.0.fails.lock().unwrap().take() {
            return Some(answered(Err(e)));
        }
        Some(answered(Ok(self.0.found.iter().filter(|s| s.skill_id.contains(text)).cloned().collect())))
    }
    fn read(&self, skill: &Skill) -> Answer<Vec<SkillFile>> {
        self.0.did(format!("read {}", skill.skill_id)).unwrap();
        if let Some(e) = self.0.fails.lock().unwrap().take() {
            return answered(Err(e));
        }
        answered(Ok(vec![SkillFile { path: "SKILL.md".into(), contents: self.0.skill_md.clone() }, SkillFile { path: "run.sh".into(), contents: "x".into() }]))
    }
    fn taken(&self, name: &str) -> Option<String> {
        let mine = self.shelf().iter().any(|s| s.name == name);
        (mine || name == "review").then(|| format!("{name} is taken"))
    }
    fn has_own_folder(&self) -> bool {
        true
    }
    fn add(&self, target: SkillTarget, name: &str, files: &[SkillFile]) -> Result<(), String> {
        self.0.put(name, "added");
        self.0.did(format!("add {name} {target:?} {}", files.len()))
    }
    fn write(&self, target: SkillTarget, name: &str, text: &str) -> Result<(), String> {
        self.0.put(name, text);
        self.0.did(format!("write {name} {target:?} {text}"))
    }
    fn turn(&self, name: &str, on: bool) -> Result<(), String> {
        self.0.shelf.lock().unwrap().iter_mut().filter(|s| s.name == name).for_each(|s| s.off = !on);
        self.0.did(format!("turn {name} {on}"))
    }
    fn deletes(&self, file: &Path) -> String {
        format!("This deletes {}.", file.display())
    }
    fn delete(&self, file: &Path) -> Result<(), String> {
        self.0.shelf.lock().unwrap().retain(|s| s.file != file);
        self.0.did(format!("delete {}", file.display()))
    }
    fn editor(&self) -> String {
        "vi".into()
    }
    fn draft(&self) -> (String, String) {
        self.0.drafted.lock().unwrap().clone()
    }
    fn keep_draft(&self, name: &str, text: &str) {
        *self.0.drafted.lock().unwrap() = (name.into(), text.into());
    }
}

fn item(name: &str, body: &str) -> SkillItem {
    SkillItem { name: name.into(), description: format!("About {name}"), from: "this project".into(), shown_file: format!(".kael/skills/{name}/SKILL.md"), file: format!("/p/.kael/skills/{name}/SKILL.md").into(), body: body.into(), ..Default::default() }
}

fn skill(id: &str) -> Skill {
    Skill { skill_id: id.into(), name: String::new(), source: "acme/skills".into(), installs: 24_500 }
}

fn fake() -> Fake {
    let shelf = vec![SkillItem { hint: "[version]".into(), ..item("release", "1. Bump it.") }, item("db", "Use psql.")];
    Fake { shelf: Mutex::new(shelf), found: vec![skill("react"), skill("review"), skill("pdf")], skill_md: "---\ndescription: Good React\n---\nWrite it well.".into(), ..Default::default() }
}

struct Rig {
    screen: SkillScreen,
    host: Arc<Fake>,
    left: RefCell<Option<Option<Leave>>>,
}

fn open(host: Fake, door: Door) -> Rig {
    let host = Arc::new(host);
    Rig { screen: SkillScreen::open(Box::new(Host(host.clone())), door), host, left: RefCell::new(None) }
}

fn home() -> Door {
    Door::Home(String::new())
}

impl Rig {
    /// Press keys, each once the page has stood for a while.
    fn press(&mut self, keys: &[KeyCode]) -> &mut Self {
        for k in keys {
            self.screen.changed = None;
            self.press_at_once(*k);
        }
        self
    }

    fn press_at_once(&mut self, k: KeyCode) -> &mut Self {
        if let Some(out) = press_all(&mut self.screen, &[plain(k)]) {
            *self.left.borrow_mut() = Some(out);
        }
        self
    }

    /// Type, and let the pause after typing pass.
    fn text(&mut self, text: &str) -> &mut Self {
        text.chars().for_each(|c| drop(self.screen.key(&plain(KeyCode::Char(c)))));
        if self.screen.find.typed.is_some() {
            self.screen.find.typed = Instant::now().checked_sub(REST);
        }
        self.poll()
    }

    /// Two ticks: one asks, one hears the answer.
    fn poll(&mut self) -> &mut Self {
        self.screen.poll();
        self.screen.poll();
        self
    }

    fn shown_at(&self, width: usize, height: usize) -> String {
        let lk = Look::with(Style::off(), crate::render::ColorDepth::TrueColor, crate::render::look::DARK);
        let drawn = self.screen.draw(width, height, &lk);
        assert!(drawn.rows.len() <= height && drawn.rows.iter().all(|r| display_width(r) <= width), "{width}x{height}: {:#?}", drawn.rows);
        assert!(drawn.cursor.is_none_or(|(r, c)| r < drawn.rows.len() && c <= width), "{width}x{height}: {:?}", drawn.cursor);
        drawn.rows.join("\n")
    }

    fn shown(&self) -> String {
        self.shown_at(96, 28)
    }

    fn shows(&self, parts: &[&str]) {
        let shown = self.shown();
        parts.iter().for_each(|p| assert!(shown.contains(p), "no {p:?} in:\n{shown}"));
    }

    fn did(&self) -> Vec<String> {
        std::mem::take(&mut *self.host.did.lock().unwrap())
    }
}

use KeyCode::{Down, Enter, Esc, Left, Right, Up};

#[test]
fn it_opens_on_the_persons_own_skills_and_asks_the_network_nothing() {
    let rig = open(fake(), home());
    rig.shows(&["━━ SKILLS ─", "2 skills", "+ Find more on skills.sh", "+ Write your own", "▸ release   About release", "  db        About db", "this project", "[↑↓] move   [enter] open   [esc] close"]);
    assert!(rig.did().is_empty() && !rig.screen.waiting());
    open(Fake::default(), home()).shows(&["▸ + Find more", "None yet."]);
}

#[test]
fn enter_opens_a_skill_to_read_and_a_second_enter_runs_it_with_what_was_added() {
    let mut rig = open(fake(), home());
    rig.press(&[Enter]).shows(&["━━ RELEASE ─", "┆ 1. Bump it.", ".kael/skills/release/SKILL.md", "add [version], or leave this empty", "▸ Run it     Edit     Turn off     Delete", "you can type /release"]);
    rig.text("1.4.0").press(&[Enter]);
    assert_eq!(rig.left.take(), Some(Some(Leave::Run { skill: Box::new(rig.host.shelf.lock().unwrap()[0].clone()), more: "1.4.0".into() })));
    let mut rig = open(fake(), home());
    rig.press(&[Down, Enter, Right]).shows(&["Edit opens the file in vi. To save and leave it, press Esc"]);
    rig.text("users").press(&[Enter]);
    assert_eq!(rig.left.take(), Some(Some(Leave::Edit { file: "/p/.kael/skills/db/SKILL.md".into(), more: "users".into() })));
}

#[test]
fn typing_narrows_the_skills_and_offers_the_same_words_on_skills_sh() {
    let mut rig = open(fake(), home());
    rig.text("psql").shows(&["▸ + Look for “psql” on skills.sh", "None of yours match."]);
    rig.press(&[Esc]).shows(&["▸ release"]);
    rig.text("react").press(&[Enter]).poll();
    rig.shows(&["━━ FIND A SKILL", "› react", "FOR “REACT”", "▸ react   by acme/skills", "added 24.5k times"]);
    assert_eq!(rig.did(), ["search react"]);
    rig.press(&[Esc, Esc, Esc]);
    assert_eq!(rig.left.take(), Some(None), "back to the narrowed list, the whole list, then out");
}

#[test]
fn a_skill_of_skills_sh_is_read_before_it_can_be_added_and_then_opens() {
    let mut rig = open(fake(), Door::Find(String::new()));
    rig.shows(&["asking skills.sh…"]);
    rig.poll().shows(&["MOST ADDED", "▸ react "]);
    rig.press(&[Enter]).shows(&["reading it from GitHub…"]);
    assert_eq!(rig.press(&[Enter]).did(), ["search ", "read react"], "Enter adds nothing that was not read");
    rig.poll().shows(&["━━ REACT ─", "Good React", "┆ Write it well.", "Also adds 1 file, not shown here: run.sh", "Anyone can share a skill", "▸ Add for all my projects     Add to this project"]);
    rig.press(&[Right]).shown_at(60, 8);
    rig.press(&[Enter]);
    assert!(rig.did().is_empty(), "nothing is added while its text has no room on the screen");
    rig.shows(&["make the window bigger"]);
    rig.press(&[Enter]).shows(&["✓ added to this project", "▸ Run it"]);
    assert_eq!(rig.did(), ["add react Project 2"]);
    rig.press(&[Esc]).shows(&["MOST ADDED", "you have one"]);
    rig.press(&[Enter]).shows(&["✗ react is taken"]);
    assert_eq!(rig.press(&[Enter]).did(), Vec::<String>::new(), "read once, and not added over the one there");
}

#[test]
fn an_enter_held_down_neither_adds_nor_runs() {
    let mut rig = open(fake(), Door::Find("react".into()));
    rig.poll().press(&[Enter]).poll().press_at_once(Enter);
    assert_eq!(rig.did(), ["search react", "read react"], "the text has only just come");
    rig.shown();
    rig.press(&[Enter]).press_at_once(Enter).press_at_once(Enter).shows(&["✓ added for all your projects"]);
    assert_eq!((rig.did().len(), rig.left.take()), (1, None), "added, and not run by the same press");
    rig.press(&[Right, Right, Enter]).press_at_once(Enter).shows(&["▸ Turn on"]);

    let hold = |rig: &mut Rig| {
        for since in [500, 100, 100, 100] {
            rig.screen.changed = rig.screen.changed.and_then(|at| at.checked_sub(Duration::from_millis(since)));
            rig.press_at_once(Enter);
        }
        assert_eq!(rig.left.take(), None, "nothing ran");
    };
    let mut rig = open(fake(), home());
    rig.press_at_once(Enter);
    hold(&mut rig);
    rig.shows(&["━━ RELEASE ─", "[enter] press again to run"]);
    let mut twice = open(fake(), home());
    twice.press_at_once(Enter);
    for since in [300, 300] {
        twice.screen.changed = twice.screen.changed.and_then(|at| at.checked_sub(Duration::from_millis(since)));
        twice.press_at_once(Enter);
    }
    assert!(matches!(twice.left.take(), Some(Some(Leave::Run { .. }))), "pressed again at a normal pace, it runs");
    rig.press(&[Right, Right, Right, Enter, Right, Enter]).shows(&["✓ deleted release"]);
    rig.press_at_once(Enter);
    hold(&mut rig);
    rig.shows(&["━━ DB ─"]);
}

#[test]
fn a_skill_that_could_not_run_is_not_offered() {
    let mut rig = open(fake(), Door::Find("review".into()));
    rig.poll().press(&[Enter]).poll().shows(&["✗ review is taken", "┆ Write it well."]);
    let mut rig = open(Fake { skill_md: "---\nmode: yolo\n---\nx".into(), ..fake() }, Door::Find("pdf".into()));
    rig.poll().press(&[Enter]).poll().shows(&["✗ Kael can't use this skill:"]);
    assert_eq!(rig.press(&[Enter]).did(), ["search pdf", "read pdf"]);
}

#[test]
fn a_failed_search_or_read_says_why_and_enter_tries_again() {
    let mut rig = open(Fake { fails: Mutex::new(Some("could not reach skills.sh".into())), ..fake() }, Door::Find("pdf".into()));
    rig.poll().shows(&["✗ could not reach skills.sh", "[enter] try again"]);
    rig.press(&[Enter]).poll().shows(&["▸ pdf"]);
    *rig.host.fails.lock().unwrap() = Some("GitHub is away".into());
    rig.press(&[Enter]).poll().shows(&["✗ GitHub is away", "[enter] try again"]);
    rig.press(&[Enter]).poll().shows(&["┆ Write it well."]);
}

#[test]
fn skills_sh_is_left_alone_when_privacy_says_so_or_there_is_too_little_to_search_for() {
    let mut rig = open(Fake { closed: true, ..fake() }, Door::Find("pdf".into()));
    rig.text("x").shows(&["Local-only privacy is on."]);
    assert!(rig.did().is_empty() && !rig.screen.waiting());
    let mut rig = open(Fake { no_popular: true, ..fake() }, Door::Find(String::new()));
    rig.text("p").shows(&["Type one more letter."]);
    assert!(rig.did().is_empty());
    rig.text("d").shows(&["▸ pdf"]);
    rig.text("q").shows(&["Nothing on skills.sh for “pdq”"]);
    assert!(!rig.screen.waiting());
}

#[test]
fn an_answer_to_older_words_does_not_stand_for_the_newer_ones() {
    let mut rig = open(fake(), Door::Find("re".into()));
    rig.screen.key(&plain(KeyCode::Char('a')));
    rig.poll().shows(&["FOR “RE”", "ASKING…"]);
    rig.text("c").shows(&["FOR “REAC”", "▸ react"]);
}

#[test]
fn enter_before_the_answer_asks_and_opens_nothing_of_the_older_list() {
    let mut rig = open(fake(), Door::Find(String::new()));
    rig.poll().shows(&["▸ react "]);
    "pdf".chars().for_each(|c| drop(rig.screen.key(&plain(KeyCode::Char(c)))));
    assert!(!rig.shown().contains("read it"));
    rig.press(&[Enter, Enter, Enter]).shows(&["━━ FIND A SKILL", "ASKING…"]);
    assert_eq!(rig.did(), ["search ", "search pdf"]);
    rig.poll().press(&[Enter]).shows(&["━━ PDF ─"]);
}

#[test]
fn a_skill_half_written_is_there_when_the_screen_opens_again() {
    let mut rig = open(fake(), Door::Write { name: "tidy".into(), text: String::new() });
    rig.press(&[Down]).text("Take out").press(&[Esc]).shows(&["+ Go on writing: tidy"]);
    rig.poll().press(&[Esc]);
    let drafted = Mutex::new(rig.host.drafted.lock().unwrap().clone());
    let mut again = open(Fake { drafted, ..fake() }, home());
    let drafted = Mutex::new(rig.host.drafted.lock().unwrap().clone());
    open(Fake { drafted, ..fake() }, Door::Write { name: "other".into(), text: String::new() }).shows(&["› tidy", "› Take out"]);
    again.press(&[Up, Enter]).shows(&["› tidy", "› Take out"]);
    again.press(&[Down, Down, Enter]).shows(&["✓ saved for all your projects"]);
    again.press(&[Esc]).shows(&["+ Write your own"]);
    again.press(&[Esc]);
    assert_eq!(*again.host.drafted.lock().unwrap(), Default::default(), "a saved one is no draft");
}

#[test]
fn a_skill_that_is_broken_can_be_mended_or_deleted_but_not_run() {
    let broken = SkillItem { broken: Some("unknown mode".into()), ..item("fast", "") };
    let mut rig = open(Fake { shelf: Mutex::new(vec![broken]), ..Default::default() }, home());
    rig.shows(&["▸ fast", "needs fixing"]);
    rig.press(&[Enter]).text("x").shows(&["✗ It can't run: unknown mode", "▸ Edit     Delete"]);
    rig.press(&[Enter]);
    assert!(matches!(rig.left.take(), Some(Some(Leave::Edit { .. }))));
}

#[test]
fn a_skill_gone_from_the_disk_leaves_no_empty_page() {
    let mut rig = open(fake(), Door::Skill("db".into()));
    rig.host.shelf.lock().unwrap().clear();
    rig.press(&[Right, Right, Enter]).shows(&["━━ SKILLS ─", "✗ db is not there any more"]);
}

#[test]
fn a_skill_is_written_in_the_screen() {
    let mut rig = open(fake(), home());
    rig.press(&[Up, Enter]).shows(&["━━ WRITE A SKILL", "[enter] next"]);
    rig.press(&[Down, Down, Enter]).shows(&["✗ give it a name first"]);
    rig.text("db").shows(&["db is taken"]);
    rig.press(&[KeyCode::Backspace, KeyCode::Backspace]).text("Tidy ü").shows(&["use a to z"]);
    rig.press(&[KeyCode::Backspace]).text("up!").shows(&["you'll type /tidy-up"]);
    rig.press(&[Enter, Enter, Enter]).shows(&["✗ say what the AI should do first"]);
    rig.screen.paste("Take out debug prints.");
    rig.screen.key(&KeyEvent::new(Enter, KeyModifiers::ALT));
    rig.text("Say which.").shows(&["› Take out debug prints.\n  Say which.\n"]);
    rig.press(&[Up]).text("!").shows(&["› Take out d!ebug prints.\n", "you'll type /tidy-up"]);
    rig.press(&[KeyCode::Backspace, Down, Enter, Enter]).shows(&["✓ saved for all your projects", "━━ TIDY-UP", "┆ Say which."]);
    assert_eq!(rig.did(), ["write tidy-up User Take out debug prints.\nSay which."]);
    let mut rig = open(fake(), Door::Write { name: "db".into(), text: "x".into() });
    rig.press(&[Down, Down, Enter]).shows(&["✗ db is taken", "› db"]);
    assert!(rig.did().is_empty());
}

#[test]
fn a_skill_is_turned_off_and_on_and_deleted_only_after_a_question() {
    let mut rig = open(fake(), Door::Skill("db".into()));
    rig.press(&[Right, Right, Enter]).shows(&["✓ turned off", "▸ Turn on     Edit     Delete"]);
    rig.press(&[Esc]).shows(&["off"]);
    rig.press(&[Down, Enter, Enter]).shows(&["✓ turned on", "▸ Run it"]);
    rig.press(&[Right, Right, Right, Enter]).shows(&["━━ DELETE DB? ─", "This deletes /p/.kael/skills/db/SKILL.md.", "▸ Keep it     Delete it"]);
    rig.press(&[Enter]).shows(&["━━ DB ─"]);
    assert_eq!(rig.did(), ["turn db false", "turn db true"]);
    rig.press(&[Right, Right, Right, Right, Enter, Right, Left, Right, Enter]).shows(&["✓ deleted db", "1 skill"]);
    assert_eq!(rig.did(), ["delete /p/.kael/skills/db/SKILL.md"]);
    let from_extension = SkillItem { from_extension: true, ..item("ext", "x") };
    let rig = open(Fake { shelf: Mutex::new(vec![from_extension]), ..Default::default() }, Door::Skill("ext".into()));
    rig.shows(&["▸ Run it     Turn off \n"]);
}

#[test]
fn long_texts_scroll_and_hidden_characters_show() {
    let body: String = (1..=80).map(|n| format!("line {n}\n")).collect::<String>() + "hid\u{200b}den";
    let mut rig = open(Fake { shelf: Mutex::new(vec![item("long", &body)]), ..Default::default() }, home());
    rig.press(&[Enter]).shows(&["┆ line 1\n", "OF 81"]);
    rig.press(&[KeyCode::End]).shows(&["┆ hid‹U+200B›den"]);
    rig.press(&[Up]);
    assert!(!rig.shown().contains("hid‹"), "one step up from the end moves at once");
}

#[test]
fn every_page_fits_any_screen() {
    let long = SkillItem { description: "word ".repeat(200), body: "word ".repeat(400), ..item("a-very-long-name-for-a-skill-of-forty-ch", "") };
    let host = || Fake { shelf: Mutex::new(vec![long.clone(), SkillItem { broken: Some("p".repeat(300)), ..item("broken", "") }]), skill_md: format!("---\ndescription: {}\n---\nbody", "word ".repeat(200)), ..fake() };
    let mut pages: Vec<Rig> = vec![open(host(), home()), open(host(), Door::Skill(long.name.clone())), open(host(), Door::Find(String::new())), open(host(), Door::Write { name: "x".repeat(200), text: "é y\n".repeat(20_000) })];
    pages[2].poll();
    let mut offer = open(host(), Door::Find("pdf".into()));
    offer.poll().press(&[Enter]).poll();
    let mut delete = open(host(), Door::Skill(long.name.clone()));
    delete.press(&[Right, Right, Right, Enter]);
    let mut broken = open(host(), Door::Skill("broken".into()));
    broken.press(&[Right]);
    pages.extend([offer, delete, broken]);
    for rig in &pages {
        for (width, height) in (1..=100).step_by(9).flat_map(|w| [1, 3, 8, 14, 24, 60].map(|h| (w, h))) {
            rig.shown_at(width, height);
        }
        assert!(rig.shown_at(60, 14).lines().last().unwrap().contains("[esc]"), "the keys stay: {}", rig.shown_at(60, 14));
    }
}

#[test]
fn what_plugins_bring_stands_under_the_plugins_name() {
    let of = |plugin: &str, name: &str| SkillItem { from_extension: true, plugin: Some(plugin.into()), from: format!("from {plugin}"), ..item(&format!("{plugin}:{name}"), "Look: !`git status`") };
    let rig = open(Fake { shelf: Mutex::new(vec![item("db", "x"), of("kit", "go"), of("kit", "stop"), of("team", "go")]), ..Default::default() }, Door::Home(String::new()));
    let text = rig.shown_at(80, 30);
    let at = |what: &str| text.find(what).unwrap_or_else(|| panic!("no {what:?} in\n{text}"));
    assert!(at("YOURS") < at("db") && at("db") < at("FROM THE PLUGIN KIT") && at("FROM THE PLUGIN KIT") < at("  stop") && at("  stop") < at("FROM THE PLUGIN TEAM"), "{text}");
    assert!(!text.contains("  kit:go"), "{text}");
    for height in 1..30 {
        rig.shown_at(80, height);
    }
    let many: Vec<SkillItem> = (0..20).flat_map(|n| [of(&format!("p{n}"), "a"), of(&format!("p{n}"), "b")]).collect();
    let many = open(Fake { shelf: Mutex::new(many), ..Default::default() }, Door::Home(String::new()));
    let text = many.shown_at(80, 24);
    assert!(text.contains("1–9 OF 40") && text.lines().filter(|row| row.trim().is_empty()).count() < 5, "{text}");
    let page = open(Fake { shelf: Mutex::new(vec![of("kit", "go")]), ..Default::default() }, Door::Skill("kit:go".into()));
    let text = page.shown_at(80, 30);
    assert!(text.contains("you can type /kit:go") && text.contains("(run `git status` first") && !text.contains("Delete") && !text.contains("Edit"), "{text}");
}
