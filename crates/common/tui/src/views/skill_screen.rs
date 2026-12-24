//! `/skill` on the full screen: one place to find, read, add, write, run and remove a skill,
//! worked with the arrows, Enter, Esc and plain typing. It opens on the person's own skills;
//! skills.sh is a page of its own, asked only once that page is open.
//!
//! ```text
//! ━━ SKILLS ─────────────────────────────────────── 2 skills
//! A skill is a saved how-to that the AI follows when you run it.
//!
//! › type to find one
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

use std::cell::Cell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent};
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
}

/// The skills there are, and why some files are not among them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Shelf {
    pub skills: Vec<SkillItem>,
    pub problems: Vec<String>,
}

pub type Answer<T> = Receiver<Result<T, String>>;

/// What the screen asks of the session: the skills on disk, skills.sh and GitHub.
pub trait SkillHost: Send {
    fn shelf(&self) -> Shelf;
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
    fn delete(&self, name: &str) -> Result<(), String>;
}

/// Where the screen opens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Door {
    /// The person's skills, narrowed by this text.
    Home(String),
    /// skills.sh, searched for this text.
    Find(String),
    /// A new skill, with what was already said of it.
    Write { name: String, text: String },
    /// One skill's page; the person's skills when there is none of this name.
    Skill(String),
}

/// What the session does once the screen has closed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Leave {
    Run { name: String, more: String },
    /// Open its file in the editor, then come back to its page.
    Edit { name: String, file: PathBuf },
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Page {
    Home,
    Find,
    /// A skill of skills.sh, to read before it is added.
    Offer(Skill),
    Skill(String),
    Delete(String),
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
/// How long a page with buttons stands before Enter presses one: an Enter meant for the page
/// before it, or held down, must not add or run what nobody has seen.
const SEEN: Duration = Duration::from_millis(250);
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

pub struct SkillScreen {
    host: Box<dyn SkillHost>,
    shelf: Shelf,
    /// The page shown last, and the ones Esc goes back to.
    pages: Vec<Page>,
    filter: Editor,
    cursor: ListCursor,
    find: Find,
    /// What was read of the skills of skills.sh, by source and name.
    read: HashMap<(String, String), Vec<SkillFile>>,
    reading: Option<Answer<Vec<SkillFile>>>,
    read_error: Option<String>,
    /// What the person adds when they run a skill.
    more: Editor,
    name: Editor,
    text: Editor,
    /// Which part of the new skill is being filled in: its name, its text, the buttons.
    field: usize,
    button: usize,
    scroll: Cell<usize>,
    /// When what the buttons are about last changed.
    changed: Option<Instant>,
    /// The outcome of the last button.
    said: Option<Result<String, String>>,
}

/// A name as it can be typed after a slash, from what the person wrote.
fn as_name(typed: &str) -> String {
    let dashed: String = typed.trim().to_lowercase().chars().map(|c| if c.is_whitespace() { '-' } else { c }).collect();
    dashed.chars().filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '_')).collect()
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
        let mut screen = Self {
            host,
            shelf,
            pages: vec![Page::Home],
            filter: Editor::default(),
            cursor: ListCursor::default(),
            find: Find::default(),
            read: HashMap::new(),
            reading: None,
            read_error: None,
            more: Editor::default(),
            name: Editor::default(),
            text: Editor::default(),
            field: 0,
            button: 0,
            scroll: Cell::new(0),
            changed: None,
            said: None,
        };
        match door {
            Door::Home(text) => screen.filter.set(&text),
            Door::Find(text) => screen.go_find(&text),
            Door::Write { name, text } => {
                screen.go(Page::Write);
                screen.name.set(&name);
                screen.text.set(&text);
            }
            Door::Skill(name) if screen.skill(&name).is_some() => screen.go(Page::Skill(name)),
            Door::Skill(name) => screen.filter.set(&name),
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

    fn skill(&self, name: &str) -> Option<&SkillItem> {
        self.shelf.skills.iter().find(|s| s.name == name)
    }

    /// The person's skills that match the filter: every word is in the name, the description or
    /// where it is from.
    fn visible(&self) -> Vec<&SkillItem> {
        let words: Vec<String> = self.filter.text().split_whitespace().map(str::to_lowercase).collect();
        let matches = |s: &&SkillItem| {
            let hay = format!("{} {} {}", s.name, s.description, s.from).to_lowercase();
            words.iter().all(|w| hay.contains(w))
        };
        self.shelf.skills.iter().filter(matches).collect()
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
        self.changed = Some(Instant::now());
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
        if self.find.answered.is_none() || !text.is_empty() {
            self.find.text.set(text);
            self.ask();
        }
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

    fn go_offer(&mut self, skill: Skill) {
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

    /// What a skill of skills.sh says, once it is read; the error is why Kael cannot use it.
    fn offered(&self, skill: &Skill) -> Option<Result<Document, String>> {
        let files = self.read.get(&key_of(skill))?;
        let text = files.iter().find(|f| f.path == "SKILL.md").map_or("", |f| f.contents.as_str());
        Some(frontmatter::parse(text).and_then(|doc| if doc.body.is_empty() { Err("it has no text".to_string()) } else { Ok(doc) }))
    }

    /// Why a skill that was read cannot be added.
    fn refused(&self, skill: &Skill) -> Option<String> {
        self.host.taken(&skill.skill_id).or_else(|| self.offered(skill)?.err().map(|e| format!("Kael can't use this skill: {e}")))
    }

    /// The buttons of the page, the first one chosen when it opens.
    fn buttons(&self) -> Vec<Act> {
        let both = |act: fn(SkillTarget) -> Act| {
            let own = self.host.has_own_folder().then_some(act(SkillTarget::User));
            own.into_iter().chain([act(SkillTarget::Project)]).collect()
        };
        match self.page() {
            Page::Skill(name) => match self.skill(name) {
                Some(s) => {
                    let first = if s.off { vec![Act::Turn(true)] } else { vec![Act::Run] };
                    let own = if s.from_extension { vec![] } else { vec![Act::Edit] };
                    let off = if s.off { vec![] } else { vec![Act::Turn(false)] };
                    let delete = if s.from_extension { vec![] } else { vec![Act::AskDelete] };
                    [first, own, off, delete].concat()
                }
                None => Vec::new(),
            },
            Page::Offer(skill) if self.offered(skill).is_some() && self.refused(skill).is_none() => both(Act::Add),
            Page::Delete(_) => vec![Act::Keep, Act::Delete],
            Page::Write => both(Act::Save),
            _ => Vec::new(),
        }
    }

    fn press(&mut self) -> Step<Option<Leave>> {
        let Some(act) = self.buttons().get(self.button).copied() else { return Step::Stay };
        match (act, self.page().clone()) {
            (Act::Run, Page::Skill(name)) => return Step::Done(Some(Leave::Run { name, more: self.more.text().trim().to_string() })),
            (Act::Edit, Page::Skill(name)) => {
                if let Some(s) = self.skill(&name) {
                    return Step::Done(Some(Leave::Edit { file: s.file.clone(), name }));
                }
            }
            (Act::Turn(on), Page::Skill(name)) => {
                let done = self.host.turn(&name, on);
                self.shelf = self.host.shelf();
                self.button = 0;
                self.changed = Some(Instant::now());
                self.said = Some(done.map(|()| format!("turned {} in all your projects", if on { "on" } else { "off" })));
            }
            (Act::AskDelete, Page::Skill(name)) => self.go(Page::Delete(name)),
            (Act::Keep, _) => return self.back(),
            (Act::Delete, Page::Delete(name)) => match self.host.delete(&name) {
                Ok(()) => {
                    self.pages.truncate(self.pages.len() - 2);
                    self.settled(format!("deleted {name}"));
                }
                Err(e) => self.said = Some(Err(e)),
            },
            (Act::Add(target), Page::Offer(skill)) => {
                let files = self.read.get(&key_of(&skill)).cloned().unwrap_or_default();
                self.kept(self.host.add(target, &skill.skill_id, &files), &skill.skill_id, format!("added {}", place(target)));
            }
            (Act::Save(target), Page::Write) => {
                let name = as_name(self.name.text());
                let saved = self.new_name(&name).and_then(|()| match self.text.text().trim() {
                    "" => Err("say what the AI should do first".to_string()),
                    text => self.host.write(target, &name, text),
                });
                self.kept(saved, &name, format!("saved {}", place(target)));
            }
            _ => {}
        }
        Step::Stay
    }

    fn new_name(&self, name: &str) -> Result<(), String> {
        match name {
            "" => Err("give it a name first".into()),
            _ => self.host.taken(name).map_or(Ok(()), Err),
        }
    }

    /// A new skill is on disk (or not): its own page takes the place of the one it came from.
    fn kept(&mut self, result: Result<(), String>, name: &str, said: String) {
        if let Err(e) = result {
            self.said = Some(Err(e));
            return;
        }
        self.pages.pop();
        self.settled(said);
        if self.skill(name).is_some() {
            self.pages.push(Page::Skill(name.to_string()));
        }
        self.name.take();
        self.text.take();
        self.field = 0;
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
                0 => self.go_find(&self.filter.text().trim().to_string()),
                1 => {
                    self.go(Page::Write);
                    self.field = 0;
                }
                n => {
                    if let Some(name) = self.visible().get(n - DOORS).map(|s| s.name.clone()) {
                        self.go(Page::Skill(name));
                    }
                }
            }
        } else if field_key(&mut self.filter, k) {
            self.said = None;
            self.home_cursor();
        }
    }

    fn find_key(&mut self, k: &KeyEvent) {
        if self.find.cursor.key(k, self.find.found.len(), 10) {
            return;
        }
        if k.code == KeyCode::Enter {
            if self.find.error.is_some() {
                self.ask();
            } else if let Some(skill) = self.find.found.get(self.find.cursor.selected).cloned() {
                self.go_offer(skill);
            }
        } else if field_key(&mut self.find.text, k) {
            self.find.typed = Some(Instant::now());
        }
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
            KeyCode::Enter if self.changed.is_some_and(|at| at.elapsed() < SEEN) => {}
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
        matches!(self.page(), Page::Skill(name) if self.skill(name).is_some_and(|s| !s.off))
    }

    fn write_key(&mut self, k: &KeyEvent) -> Step<Option<Leave>> {
        const BUTTONS: usize = 2;
        match k.code {
            KeyCode::Enter if self.field == BUTTONS => return self.press(),
            KeyCode::Enter | KeyCode::Down | KeyCode::Tab => self.field = (self.field + 1).min(BUTTONS),
            KeyCode::Up | KeyCode::BackTab => self.field = self.field.saturating_sub(1),
            KeyCode::Left if self.field == BUTTONS => self.button = self.button.saturating_sub(1),
            KeyCode::Right if self.field == BUTTONS => self.button = (self.button + 1).min(self.buttons().len() - 1),
            _ => {
                let field = if self.field == 0 { &mut self.name } else { &mut self.text };
                if self.field < BUTTONS && field_key(field, k) {
                    self.said = None;
                }
            }
        }
        Step::Stay
    }
}

impl Interactive for SkillScreen {
    type Out = Option<Leave>;

    fn key(&mut self, k: &KeyEvent) -> Step<Self::Out> {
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

    fn paste(&mut self, text: &str) {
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
            Page::Write if self.field == 0 => self.name.insert_str(&line),
            Page::Write if self.field == 1 => self.text.insert_str(text),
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
            self.changed = Some(Instant::now());
            if let Page::Offer(skill) = self.page() {
                let key = key_of(skill);
                match answer {
                    Ok(files) => {
                        self.read.insert(key, files);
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
