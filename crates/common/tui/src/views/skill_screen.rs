//! `/skill` on the full screen: one place to find, read, add, write, run and remove a skill,
//! worked with the arrows, Enter, Esc and plain typing. It opens on the person's own skills;
//! skills.sh is a page of its own, asked only once that page is open.
//!
//! ```text
//! ━━ SKILLS ─────────────────────────────────────── 2 skills
//! A skill is a saved how-to that the AI follows when you run it.
//!
//! › search your skills
//! ──────────────────────────────────────────────────────────
//!   + Find more on skills.sh
//!   + Write your own
//!
//! YOURS ────────────────────────────────────────────────────
//! ▸ release   Bump, changelog and release       this project
//!   db        Query the database                all projects
//!
//! [↑↓] move   [⏎] open   [esc] close
//! ```
//!
//! The files and the network are behind [`SkillHost`], so the screen is unit-tested like every
//! view. What the network answers is taken in on the front's ticks ([`Interactive::poll`]).

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use kael_approval::application::extension_library::SkillTarget;
use kael_approval::domain::extension_frontmatter::{self as frontmatter, Document};
use kael_backend::infrastructure::skills_registry::{Skill, SkillFile};

use crate::input::editor::Editor;
use crate::render::look::Look;
use crate::views::interactive::{ctrl, field_key, Drawn, Interactive, ListCursor, Step};

mod draw;
#[cfg(test)]
mod tests;

/// One of the person's skills as the screen shows it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SkillItem {
    pub name: String,
    pub description: String,
    /// What it takes after its name (`[version]`); empty when it names nothing.
    pub hint: String,
    /// Whose it is: `this project`, `all projects`, `from <extension>`.
    pub from: String,
    /// The mode it asks for, when it asks for one.
    pub mode: Option<String>,
    /// Its `SKILL.md`, and the same as the person would write it.
    pub file: PathBuf,
    pub shown_file: String,
    pub body: String,
    /// Turned off: found, but nothing can run it.
    pub off: bool,
    /// An extension brought it, so it can only be turned off.
    pub from_extension: bool,
    /// The plugin that brought it, which goes before its name. It too can only be turned off.
    pub plugin: Option<String>,
    /// Why its file cannot be run as it is.
    pub broken: Option<String>,
}

pub type Answer<T> = Receiver<Result<T, String>>;

/// What the screen asks of the session: the skills on disk, skills.sh and GitHub.
pub trait SkillHost: Send {
    fn shelf(&self) -> Vec<SkillItem>;
    /// Why skills.sh is out of reach whatever is typed (local-only privacy).
    fn closed(&self) -> Option<String>;
    /// Search skills.sh; no text asks for the most installed, `None` when those are not to be listed.
    fn search(&self, text: &str) -> Option<Answer<Vec<Skill>>>;
    fn read(&self, skill: &Skill) -> Answer<Vec<SkillFile>>;
    /// Why no new skill can have this name.
    fn taken(&self, name: &str) -> Option<String>;
    /// Whether there is a folder for the skills of all projects.
    fn has_own_folder(&self) -> bool;
    fn add(&self, target: SkillTarget, name: &str, files: &[SkillFile]) -> Result<(), String>;
    fn write(&self, target: SkillTarget, name: &str, text: &str) -> Result<(), String>;
    fn turn(&self, name: &str, on: bool) -> Result<(), String>;
    /// What deleting the skill with this file takes away, in a sentence.
    fn deletes(&self, file: &Path) -> String;
    fn delete(&self, file: &Path) -> Result<(), String>;
    /// The program that Edit opens.
    fn editor(&self) -> String;
    /// The name and text of the skill being written when the screen was last closed.
    fn draft(&self) -> (String, String);
    fn keep_draft(&self, name: &str, text: &str);
}

/// Where the screen opens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Door {
    /// The person's skills, narrowed by this text.
    Home(String),
    /// skills.sh, searched for this text.
    Find(String),
    /// A new skill, with what was already said of it. One half-written is shown in its place, as
    /// it is on nobody's disk yet.
    Write { name: String, text: String },
    /// One skill's page; the person's skills when there is none of this name.
    Skill(String),
    /// The page of the skill with this file, also when it cannot be run, with what was added.
    File { file: PathBuf, more: String },
}

/// What the session does once the screen has closed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Leave {
    /// Run the skill as it was shown, with what the person added.
    Run { skill: Box<SkillItem>, more: String },
    /// Open this file in the editor, then come back to its page.
    Edit { file: PathBuf, more: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Page {
    Home,
    Find,
    /// A skill of skills.sh, to read before it is added.
    Offer(Skill),
    /// One of the person's skills, by its file: a name can be in more than one folder.
    Skill(PathBuf),
    Delete(PathBuf),
    Write,
}

/// What a button does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Act {
    Run,
    Edit,
    Turn(bool),
    AskDelete,
    Keep,
    Delete,
    Add(SkillTarget),
    Save(SkillTarget),
}

/// The rows of the first page that come before the skills: find, write.
const DOORS: usize = 2;
/// How long typing rests before skills.sh is asked.
const REST: Duration = Duration::from_millis(250);
/// How long a page with buttons stands before Enter presses one: longer than a key held down
/// takes to repeat the first time. After an early Enter it takes a pause of [`PAUSE`], longer
/// than between later repeats and shorter than between two presses. A held Enter then never
/// adds or runs what nobody has read, and pressing it again does.
const LET_GO: Duration = Duration::from_millis(800);
const PAUSE: Duration = Duration::from_millis(200);
/// The fewest letters skills.sh searches for.
const FEWEST: usize = 2;

/// The skills.sh page: what was typed, and what came back.
#[derive(Default)]
struct Find {
    text: Editor,
    found: Vec<Skill>,
    cursor: ListCursor,
    /// Typed since the last question, at this moment.
    typed: Option<Instant>,
    /// The text skills.sh was asked for, until it answers.
    asked: Option<(String, Answer<Vec<Skill>>)>,
    /// The text `found` answers.
    answered: Option<String>,
    error: Option<String>,
}

/// A skill of skills.sh as it was read, or why Kael cannot use it.
struct Offered {
    files: Vec<SkillFile>,
    says: Result<Document, String>,
}

impl Offered {
    fn new(files: Vec<SkillFile>) -> Self {
        let text = files.iter().find(|f| f.path == "SKILL.md").map_or("", |f| f.contents.as_str());
        let says = frontmatter::parse(text).and_then(|doc| if doc.body.is_empty() { Err("it has no text".to_string()) } else { Ok(doc) });
        Self { files, says }
    }
}

pub struct SkillScreen {
    host: Box<dyn SkillHost>,
    shelf: Vec<SkillItem>,
    /// The page shown last, and the ones Esc goes back to.
    pages: Vec<Page>,
    filter: Editor,
    cursor: ListCursor,
    find: Find,
    /// What was read of the skills of skills.sh, by source and name.
    read: HashMap<(String, String), Offered>,
    /// Why the one shown cannot be added.
    refused: Option<String>,
    reading: Option<Answer<Vec<SkillFile>>>,
    read_error: Option<String>,
    /// What the person adds when they run a skill.
    more: Editor,
    name: Editor,
    text: Editor,
    /// What is wrong with the name.
    name_wrong: Option<String>,
    /// Which part of the new skill is being filled in: its name, its text, the buttons.
    field: usize,
    button: usize,
    scroll: Cell<usize>,
    /// The text of the page in rows of this width, so a long one is wrapped once.
    rows: RefCell<Option<(usize, Vec<String>)>>,
    /// Whether some of that text is on the screen.
    legible: Cell<bool>,
    /// When the page last changed; for [`LET_GO`] after it, Enter presses no button.
    changed: Option<Instant>,
    /// An Enter came too soon: the keys say to press it again.
    again: bool,
    /// The outcome of the last button.
    said: Option<Result<String, String>>,
}

/// A name as it can be typed after a slash, from what the person wrote: spaces become dashes
/// and marks go. A letter that a name cannot have is not dropped in silence.
fn as_name(typed: &str) -> Result<String, String> {
    if typed.chars().any(|c| c.is_alphanumeric() && !c.is_ascii()) {
        return Err("use a to z, digits, - and _ in the name".into());
    }
    let words = typed.split_whitespace().collect::<Vec<_>>().join("-").to_ascii_lowercase();
    let name: String = words.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_')).collect();
    if name.is_empty() { Err("give it a name first".into()) } else { Ok(name) }
}

/// How a place is called in `added …`, `saved …`.
fn place(target: SkillTarget) -> &'static str {
    match target {
        SkillTarget::User => "for all your projects",
        SkillTarget::Project => "to this project",
    }
}

fn key_of(skill: &Skill) -> (String, String) {
    (skill.source.clone(), skill.skill_id.clone())
}

impl SkillScreen {
    pub fn open(host: Box<dyn SkillHost>, door: Door) -> Self {
        let shelf = host.shelf();
        let (name, text) = host.draft();
        let mut screen = Self {
            host,
            shelf,
            pages: vec![Page::Home],
            filter: Editor::default(),
            cursor: ListCursor::default(),
            find: Find::default(),
            read: HashMap::new(),
            refused: None,
            reading: None,
            read_error: None,
            more: Editor::default(),
            name: Editor::default(),
            text: Editor::default(),
            name_wrong: None,
            field: 0,
            button: 0,
            scroll: Cell::new(0),
            rows: RefCell::new(None),
            legible: Cell::new(false),
            changed: None,
            again: false,
            said: None,
        };
        screen.name.set(&name);
        screen.text.set(&text);
        match door {
            Door::Home(text) => screen.filter.set(&text),
            Door::Find(text) => screen.go_find(&text),
            Door::Write { name, text } => {
                let half_written = !screen.text.text().trim().is_empty();
                if !name.is_empty() && !half_written {
                    screen.name.set(&name);
                    screen.text.set(&text);
                }
                screen.go_write();
                if !name.is_empty() && half_written {
                    screen.said = Some(Err("finish this one first, or clear it to start another".into()));
                }
            }
            Door::Skill(name) => match screen.shelf.iter().find(|s| s.name == name) {
                Some(s) => screen.go(Page::Skill(s.file.clone())),
                None => screen.filter.set(&name),
            },
            Door::File { file, more } if screen.skill(&file).is_some() => {
                screen.go(Page::Skill(file));
                screen.more.set(&more);
            }
            Door::File { .. } => {}
        }
        screen.home_cursor();
        screen
    }

    /// Open with the outcome of what was done outside the screen.
    pub fn saying(mut self, said: Option<Result<String, String>>) -> Self {
        self.said = said;
        self
    }

    fn page(&self) -> &Page {
        self.pages.last().unwrap_or(&Page::Home)
    }

    fn skill(&self, file: &Path) -> Option<&SkillItem> {
        self.shelf.iter().find(|s| s.file == file)
    }

    fn has(&self, name: &str) -> bool {
        self.shelf.iter().any(|s| s.name == name)
    }

    /// The name of the skill being written, when some of it is there.
    fn draft(&self) -> Option<&str> {
        let name = self.name.text().trim();
        (!name.is_empty() || !self.text.text().trim().is_empty()).then_some(if name.is_empty() { "no name yet" } else { name })
    }

    /// The person's skills that match the filter: every word is in the name, the description or
    /// where it is from.
    fn visible(&self) -> Vec<&SkillItem> {
        let words: Vec<String> = self.filter.text().split_whitespace().map(str::to_lowercase).collect();
        let matches = |s: &&SkillItem| {
            let hay = format!("{} {} {}", s.name, s.description, s.from).to_lowercase();
            words.iter().all(|w| hay.contains(w))
        };
        self.shelf.iter().filter(matches).collect()
    }

    /// The first skill that matches, or the way to skills.sh when none does.
    fn home_cursor(&mut self) {
        self.cursor = ListCursor::at(if self.visible().is_empty() { 0 } else { DOORS });
    }

    fn go(&mut self, page: Page) {
        self.fresh_page();
        self.pages.push(page);
    }

    fn fresh_page(&mut self) {
        self.button = 0;
        self.scroll.set(0);
        self.stands_from_now();
        self.rows.replace(None);
        self.said = None;
        self.more.take();
    }

    fn back(&mut self) -> Step<Option<Leave>> {
        if *self.page() == Page::Home {
            if self.filter.is_empty() {
                return Step::Done(None);
            }
            self.filter.take();
            self.home_cursor();
            return Step::Stay;
        }
        self.pages.pop();
        self.fresh_page();
        self.reading = None;
        Step::Stay
    }

    fn go_find(&mut self, text: &str) {
        self.go(Page::Find);
        if !text.is_empty() {
            self.find.text.set(text);
        }
        self.ask();
    }

    /// Ask skills.sh for what is typed now.
    fn ask(&mut self) {
        let text = self.find.text.text().trim().to_string();
        self.find.typed = None;
        self.find.error = None;
        self.find.asked = None;
        if self.find.answered.as_deref() == Some(text.as_str()) {
            return;
        }
        let too_short = (1..FEWEST).contains(&text.chars().count());
        let answer = if too_short || self.host.closed().is_some() { None } else { self.host.search(&text) };
        if answer.is_none() {
            self.find.found.clear();
            self.find.answered = None;
        }
        self.find.asked = answer.map(|a| (text, a));
    }

    fn go_write(&mut self) {
        self.go(Page::Write);
        self.field = 0;
        self.check_name();
    }

    fn check_name(&mut self) {
        self.name_wrong = match as_name(self.name.text()) {
            _ if self.name.text().trim().is_empty() => None,
            Ok(name) => self.host.taken(&name),
            Err(why) => Some(why),
        };
    }

    fn go_offer(&mut self, skill: Skill) {
        self.refused = self.host.taken(&skill.skill_id);
        self.go(Page::Offer(skill));
        self.read_offer();
    }

    fn read_offer(&mut self) {
        self.read_error = None;
        self.reading = match self.page() {
            Page::Offer(skill) if !self.read.contains_key(&key_of(skill)) => Some(self.host.read(skill)),
            _ => None,
        };
    }

    /// Why a skill that was read cannot be added.
    fn refused(&self, offered: &Offered) -> Option<String> {
        self.refused.clone().or_else(|| offered.says.as_ref().err().map(|e| format!("Kael can't use this skill: {e}")))
    }

    /// The buttons of the page, the first one chosen when it opens.
    fn buttons(&self) -> Vec<Act> {
        let both = |act: fn(SkillTarget) -> Act| {
            let own = self.host.has_own_folder().then_some(act(SkillTarget::User));
            own.into_iter().chain([act(SkillTarget::Project)]).collect()
        };
        match self.page() {
            Page::Skill(file) => match self.skill(file) {
                Some(s) => {
                    let runs = !s.off && s.broken.is_none();
                    let first = if s.off { vec![Act::Turn(true)] } else if runs { vec![Act::Run] } else { vec![] };
                    let own = if s.from_extension { vec![] } else { vec![Act::Edit] };
                    let off = if runs { vec![Act::Turn(false)] } else { vec![] };
                    let delete = if s.from_extension { vec![] } else { vec![Act::AskDelete] };
                    [first, own, off, delete].concat()
                }
                None => Vec::new(),
            },
            Page::Offer(skill) if self.read.get(&key_of(skill)).is_some_and(|o| self.refused(o).is_none()) => both(Act::Add),
            Page::Delete(_) => vec![Act::Keep, Act::Delete],
            Page::Write => both(Act::Save),
            _ => Vec::new(),
        }
    }

    fn press(&mut self) -> Step<Option<Leave>> {
        let step = self.act();
        self.stands_from_now();
        step
    }

    fn act(&mut self) -> Step<Option<Leave>> {
        let Some(act) = self.buttons().get(self.button).copied() else { return Step::Stay };
        match (act, self.page().clone()) {
            (Act::Run, Page::Skill(file)) => {
                let run = |s: &SkillItem| Leave::Run { skill: Box::new(s.clone()), more: self.more.text().trim().to_string() };
                return self.skill(&file).map(run).map_or(Step::Stay, |leave| Step::Done(Some(leave)));
            }
            (Act::Edit, Page::Skill(file)) => return Step::Done(Some(Leave::Edit { file, more: self.more.text().to_string() })),
            (Act::Turn(on), Page::Skill(file)) => {
                let name = self.skill(&file).map(|s| s.name.clone()).unwrap_or_default();
                let done = self.host.turn(&name, on);
                self.shelf = self.host.shelf();
                self.rows.replace(None);
                self.button = 0;
                self.said = Some(done.map(|()| format!("turned {}", if on { "on" } else { "off" })));
                if self.skill(&file).is_none() {
                    self.pages.pop();
                    self.home_cursor();
                    self.said = Some(Err(format!("{name} is not there any more")));
                }
            }
            (Act::AskDelete, Page::Skill(file)) => self.go(Page::Delete(file)),
            (Act::Keep, _) => return self.back(),
            (Act::Delete, Page::Delete(file)) => match self.host.delete(&file) {
                Ok(()) => {
                    let name = self.skill(&file).map(|s| s.name.clone()).unwrap_or_default();
                    self.pages.truncate(self.pages.len() - 2);
                    self.settled(format!("deleted {name}"));
                }
                Err(e) => self.said = Some(Err(e)),
            },
            (Act::Add(_), Page::Offer(_)) if !self.legible.get() => self.said = Some(Err("make the window bigger first, so you can read it".into())),
            (Act::Add(target), Page::Offer(skill)) => {
                let files = self.read.get(&key_of(&skill)).map(|o| o.files.as_slice()).unwrap_or_default();
                let added = self.host.add(target, &skill.skill_id, files);
                self.kept(added, &skill.skill_id, format!("added {}", place(target)));
            }
            (Act::Save(target), Page::Write) => {
                let named = as_name(self.name.text()).and_then(|name| self.host.taken(&name).map_or(Ok(name), Err));
                match named {
                    Err(why) => {
                        self.field = 0;
                        self.said = Some(Err(why));
                    }
                    Ok(_) if self.text.text().trim().is_empty() => {
                        self.field = 1;
                        self.said = Some(Err("say what the AI should do first".into()));
                    }
                    Ok(name) => {
                        let saved = self.host.write(target, &name, self.text.text().trim());
                        if saved.is_ok() {
                            self.name.take();
                            self.text.take();
                        }
                        self.kept(saved, &name, format!("saved {}", place(target)));
                    }
                }
            }
            _ => {}
        }
        Step::Stay
    }

    /// A new skill is on disk (or not): its own page takes the place of the one it came from.
    fn kept(&mut self, result: Result<(), String>, name: &str, said: String) {
        if let Err(e) = result {
            self.said = Some(Err(e));
            return;
        }
        self.pages.pop();
        self.settled(said);
        if let Some(file) = self.shelf.iter().find(|s| s.name == name).map(|s| s.file.clone()) {
            self.pages.push(Page::Skill(file));
        }
    }

    /// The skills changed: read them again and say what happened.
    fn settled(&mut self, said: String) {
        self.fresh_page();
        self.shelf = self.host.shelf();
        self.home_cursor();
        self.said = Some(Ok(said));
    }

    fn home_key(&mut self, k: &KeyEvent) {
        let len = DOORS + self.visible().len();
        if self.cursor.key(k, len, 10) {
            return;
        }
        if k.code == KeyCode::Enter {
            match self.cursor.selected {
                0 => {
                    let typed = self.filter.text().trim().to_string();
                    self.go_find(&typed);
                }
                1 => self.go_write(),
                n => {
                    if let Some(file) = self.visible().get(n - DOORS).map(|s| s.file.clone()) {
                        self.go(Page::Skill(file));
                    }
                }
            }
        } else if field_key(&mut self.filter, k) {
            self.said = None;
            self.home_cursor();
        }
    }

    /// What is listed answers older words until skills.sh has answered the newest: Enter opens
    /// none of it before that.
    fn find_key(&mut self, k: &KeyEvent) {
        if self.find.cursor.key(k, self.find.found.len(), 10) {
            return;
        }
        if k.code == KeyCode::Enter {
            if self.find.error.is_some() || self.find.typed.is_some() {
                self.ask();
            } else if self.find.asked.is_some() {
            } else if let Some(skill) = self.find.found.get(self.find.cursor.selected).cloned() {
                self.go_offer(skill);
            }
        } else if field_key(&mut self.find.text, k) {
            self.find.typed = Some(Instant::now());
        }
    }

    fn stands_from_now(&mut self) {
        self.changed = Some(Instant::now());
        self.again = false;
    }

    /// Whether this Enter came before the page could be read ([`LET_GO`]).
    fn too_soon(&mut self) -> bool {
        let soon = self.changed.is_some_and(|at| at.elapsed() < if self.again { PAUSE } else { LET_GO });
        if soon {
            self.changed = Some(Instant::now());
            self.again = true;
        }
        soon
    }

    /// The keys of a page with a text to read and buttons under it.
    fn page_key(&mut self, k: &KeyEvent) -> Step<Option<Leave>> {
        let buttons = self.buttons().len();
        let scroll = self.scroll.get();
        match k.code {
            KeyCode::Up => self.scroll.set(scroll.saturating_sub(1)),
            KeyCode::Down => self.scroll.set(scroll.saturating_add(1)),
            KeyCode::PageUp => self.scroll.set(scroll.saturating_sub(10)),
            KeyCode::PageDown => self.scroll.set(scroll.saturating_add(10)),
            KeyCode::Home => self.scroll.set(0),
            KeyCode::End => self.scroll.set(usize::MAX),
            KeyCode::Left | KeyCode::BackTab => self.button = self.button.saturating_sub(1),
            KeyCode::Right | KeyCode::Tab => self.button = (self.button + 1).min(buttons.saturating_sub(1)),
            KeyCode::Enter if self.too_soon() => {}
            KeyCode::Enter if self.read_error.is_some() && matches!(self.page(), Page::Offer(_)) => self.read_offer(),
            KeyCode::Enter => return self.press(),
            _ if self.takes_more() => {
                field_key(&mut self.more, k);
            }
            _ => {}
        }
        Step::Stay
    }

    /// Whether the page has a line for what the person adds to the skill.
    fn takes_more(&self) -> bool {
        matches!(self.page(), Page::Skill(file) if self.skill(file).is_some_and(|s| !s.off && s.broken.is_none()))
    }

    fn write_key(&mut self, k: &KeyEvent) -> Step<Option<Leave>> {
        const BUTTONS: usize = 2;
        match k.code {
            KeyCode::Enter if self.field == 1 && k.modifiers.intersects(KeyModifiers::ALT | KeyModifiers::SHIFT) => self.text.insert_char('\n'),
            KeyCode::Enter if self.field == BUTTONS => return self.press(),
            KeyCode::Up if self.field == 1 && self.text.up() => {}
            KeyCode::Down if self.field == 1 && self.text.down() => {}
            KeyCode::Enter | KeyCode::Down | KeyCode::Tab => self.field = (self.field + 1).min(BUTTONS),
            KeyCode::Up | KeyCode::BackTab => self.field = self.field.saturating_sub(1),
            KeyCode::Left if self.field == BUTTONS => self.button = self.button.saturating_sub(1),
            KeyCode::Right if self.field == BUTTONS => self.button = (self.button + 1).min(self.buttons().len() - 1),
            _ => {
                let field = if self.field == 0 { &mut self.name } else { &mut self.text };
                if self.field < BUTTONS && field_key(field, k) {
                    self.said = None;
                    self.check_name();
                }
            }
        }
        Step::Stay
    }
}

impl SkillScreen {
    fn pressed(&mut self, k: &KeyEvent) -> Step<Option<Leave>> {
        if k.code == KeyCode::Esc {
            return self.back();
        }
        if k.code == KeyCode::Char('c') && ctrl(k) {
            return Step::Done(None);
        }
        match self.page() {
            Page::Home => self.home_key(k),
            Page::Find => self.find_key(k),
            Page::Write => return self.write_key(k),
            Page::Offer(_) | Page::Skill(_) | Page::Delete(_) => return self.page_key(k),
        }
        Step::Stay
    }
}

impl Interactive for SkillScreen {
    type Out = Option<Leave>;

    fn key(&mut self, k: &KeyEvent) -> Step<Self::Out> {
        let step = self.pressed(k);
        if matches!(step, Step::Done(_)) {
            self.host.keep_draft(self.name.text(), self.text.text());
        }
        step
    }

    fn paste(&mut self, text: &str) {
        let text = crate::render::clean(text);
        let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
        match self.page() {
            Page::Home => {
                self.filter.insert_str(&line);
                self.home_cursor();
            }
            Page::Find => {
                self.find.text.insert_str(&line);
                self.find.typed = Some(Instant::now());
            }
            Page::Write if self.field == 0 => {
                self.name.insert_str(&line);
                self.check_name();
            }
            Page::Write if self.field == 1 => self.text.insert_str(&text),
            Page::Skill(_) if self.takes_more() => self.more.insert_str(&line),
            _ => {}
        }
    }

    fn waiting(&self) -> bool {
        self.find.typed.is_some() || self.find.asked.is_some() || self.reading.is_some()
    }

    fn poll(&mut self) {
        if self.find.typed.is_some_and(|at| at.elapsed() >= REST) {
            self.ask();
        }
        if let Some((text, answer)) = self.find.asked.as_ref().and_then(|(text, a)| Some((text.clone(), arrived(a)?))) {
            self.find.asked = None;
            match answer {
                Ok(found) => {
                    self.find.found = found;
                    self.find.cursor.reset();
                    self.find.answered = Some(text);
                }
                Err(e) => self.find.error = Some(e),
            }
        }
        if let Some(answer) = self.reading.as_ref().and_then(arrived) {
            self.reading = None;
            self.rows.replace(None);
            self.stands_from_now();
            if let Page::Offer(skill) = self.page() {
                let key = key_of(skill);
                match answer {
                    Ok(files) => {
                        self.read.insert(key, Offered::new(files));
                    }
                    Err(e) => self.read_error = Some(e),
                }
            }
        }
    }

    fn draw(&self, width: usize, height: usize, lk: &Look) -> Drawn {
        draw::draw(self, width, height, lk)
    }
}

/// What came back, when something did; a question nobody answers any more is a failed one.
fn arrived<T>(answer: &Answer<T>) -> Option<Result<T, String>> {
    match answer.try_recv() {
        Ok(result) => Some(result),
        Err(TryRecvError::Empty) => None,
        Err(TryRecvError::Disconnected) => Some(Err("it stopped before it answered".into())),
    }
}
