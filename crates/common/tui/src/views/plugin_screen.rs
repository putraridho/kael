//! `/plugins`: every plugin of the four AIs in one list, with a column for each AI. Typing finds
//! one, and Enter opens its page: how it stands with each AI, what an AI leaves out of it, and
//! what it brings.
//!
//! ```text
//! ━━ PLUGINS ─────────────────────────────── 2 plugins · 1 needs you
//! A plugin adds skills, commands, agents, MCP servers and hooks to an AI.
//!
//! › find a plugin
//! ──────────────────────────────────────────────────────────────────
//!            claude  codex  antigravity  grok
//! ALL MY PROJECTS
//! ▸ demo       ●       ◌         –        ●    needs your yes
//!   maps       –       –         ●        –    installed
//! ┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄
//! Greets people
//! on: claude, grok · needs your yes: codex
//!
//! [↑↓] move   [⏎] open   [esc] close
//! ```

use std::cell::{Cell, RefCell};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent};
use kael_backend::infrastructure::mcp_list::{Place, Provider};
use kael_backend::infrastructure::plugin_list::{Listed, State};

use crate::input::editor::Editor;
use crate::render::look::{Look, Role};
use crate::views::interactive::{ctrl, field_key, Drawn, Interactive, ListCursor, Step};

mod draw;
#[cfg(test)]
mod tests;

/// What the screen shows, as it was when it opened.
#[derive(Debug, Clone, Default)]
pub struct Shelf {
    pub plugins: Vec<Listed>,
    /// The AIs that get a column: those installed, and those with a plugin of the person's own, or
    /// with one that waits for a yes in Kael or has it.
    pub providers: Vec<Provider>,
    /// What could not be read, each in a sentence.
    pub notes: Vec<String>,
}

impl Shelf {
    /// What the other AIs would make of a plugin is left out: they aren't there.
    pub fn new(mut plugins: Vec<Listed>, notes: Vec<String>, installed: impl Fn(Provider) -> bool) -> Self {
        let has_own = |provider| plugins.iter().any(|plugin| plugin.by(provider).is_some_and(|held| held.waits.is_some() || held.given.is_some() || plugin.place != Place::Project && !held.through_claude));
        let providers: Vec<Provider> = Provider::ALL.into_iter().filter(|provider| installed(*provider) || has_own(*provider)).collect();
        for plugin in &mut plugins {
            plugin.held.retain(|held| providers.contains(&held.provider));
        }
        plugins.retain(|plugin| !plugin.held.is_empty() || plugin.pack.is_some());
        Self { plugins, providers, notes }
    }

    /// The plugins that have every word of `text` in their name, id, description or marketplace, or
    /// that an AI of that name has.
    fn matching(&self, text: &str) -> Vec<usize> {
        let words: Vec<String> = text.split_whitespace().map(str::to_lowercase).collect();
        let has_all = |plugin: &Listed| {
            let held: Vec<String> = plugin.held.iter().map(|held| format!("{} {} {}", held.id, held.from.as_deref().unwrap_or_default(), held.provider.name())).collect();
            let hay = format!("{} {} {}", plugin.name, plugin.description, held.join(" ")).to_lowercase();
            words.iter().all(|word| hay.contains(word))
        };
        (0..self.plugins.len()).filter(|at| has_all(&self.plugins[*at])).collect()
    }

    /// `/plugins [words]` where there is no full screen: the page of every plugin of that name,
    /// or the list of those that match.
    pub fn text(&self, words: &str, width: usize, lk: &Look) -> String {
        let pages: Vec<String> = self.named(words).map(|at| draw::page(self, &self.plugins[at], width, lk).join("\n")).collect();
        if pages.is_empty() { draw::sheet(self, &self.matching(words), words.trim(), width, lk).join("\n") } else { pages.join("\n\n") }
    }

    /// Those called `name`, or `name@marketplace` as the AIs have it.
    fn named<'a>(&'a self, name: &'a str) -> impl Iterator<Item = usize> + 'a {
        let is_it = |known: &str| known.eq_ignore_ascii_case(name.trim());
        self.plugins.iter().enumerate().filter(move |(_, plugin)| is_it(&plugin.name) || plugin.held.iter().any(|held| is_it(&held.id))).map(|(at, _)| at)
    }
}

/// How a plugin stands on the whole, in a word or two: what needs the person goes first.
fn stands(plugin: &Listed) -> (&'static str, Role) {
    let any = |want: fn(&State) -> bool| plugin.held.iter().any(|held| want(&held.state));
    if any(|state| matches!(state, State::NeedsYes(_))) {
        ("needs your yes", Role::Decide)
    } else if plugin.needs_you() {
        ("take a look", Role::Decide)
    } else if any(|state| matches!(state, State::Broken(_))) {
        ("doesn't work", Role::Alert)
    } else if plugin.pack.as_ref().is_some_and(|pack| !pack.changed.is_empty()) {
        ("changed", Role::Alert)
    } else if plugin.place == Place::Kael || any(|state| *state == State::On) {
        ("on", Role::Ink)
    } else if any(|state| *state == State::Installed) {
        ("installed", Role::Ink)
    } else if any(|state| matches!(state, State::Unused(_))) {
        ("not used", Role::Faint)
    } else {
        ("off", Role::Faint)
    }
}

/// How long after an answer, and the keys that went on after it, the next one counts.
const PAUSE: Duration = Duration::from_secs(1);

/// What the screen asks of the session.
pub trait PluginHost: Send {
    /// Keep the person's yes to `plugin` as it is shown, or take back the ones they gave it.
    fn answer(&self, plugin: &Listed, answer: Answer) -> Receiver<Said>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    Yes,
    TakeBack,
}

/// What came of it: a line for the page, or why it is missing, and the plugins as they are now.
pub struct Said {
    pub shelf: Shelf,
    pub line: Result<String, String>,
}

pub struct PluginScreen {
    shelf: Shelf,
    host: Option<Box<dyn PluginHost>>,
    asked: Option<Receiver<Said>>,
    /// What came of the last answer, and when: a key that is held down is no second one.
    said: Option<(Result<String, String>, Instant)>,
    /// How many of the open page's rows were on the screen, from the first one on. It can have a
    /// yes once all were, since what the plugin runs may stand in any of them.
    read: Cell<usize>,
    filter: Editor,
    cursor: ListCursor,
    /// The plugin whose page is open.
    open: Option<usize>,
    scroll: Cell<usize>,
    /// The rows of that page at this width, so that a long one is wrapped once.
    rows: RefCell<Option<(usize, Vec<String>)>>,
}

impl PluginScreen {
    /// Open the page of the plugin called `words`, or the list with only those that match.
    pub fn open(shelf: Shelf, words: &str) -> Self {
        let words = words.trim();
        let mut named = shelf.named(words);
        let open = named.next().filter(|_| named.next().is_none());
        drop(named);
        let mut filter = Editor::default();
        if open.is_none() {
            filter.set(words);
        }
        Self { shelf, host: None, asked: None, said: None, read: Cell::new(0), filter, cursor: ListCursor::at(open.unwrap_or(0)), open, scroll: Cell::new(0), rows: RefCell::new(None) }
    }

    /// The screen with somebody to say yes to.
    pub fn with(self, host: Box<dyn PluginHost>) -> Self {
        Self { host: Some(host), ..self }
    }

    fn opened(&self) -> Option<&Listed> {
        self.shelf.plugins.get(self.open?)
    }

    /// Whether the open plugin can have `answer`. For a yes its page has to be read first.
    fn takes(&self, answer: Answer) -> bool {
        let can = |plugin: &Listed| match answer {
            Answer::Yes => !plugin.takes_a_yes().is_empty(),
            Answer::TakeBack => !plugin.given().is_empty(),
        };
        self.host.is_some() && self.asked.is_none() && self.opened().is_some_and(can)
    }

    /// Whether every row of the open page was on the screen.
    fn is_read(&self) -> bool {
        self.rows.borrow().as_ref().is_some_and(|(_, rows)| self.read.get() >= rows.len())
    }

    fn answer(&mut self, answer: Answer) {
        let is_too_soon = self.said.as_mut().is_some_and(|(_, at)| std::mem::replace(at, Instant::now()).elapsed() < PAUSE);
        let ready = self.takes(answer) && !is_too_soon && (answer == Answer::TakeBack || self.is_read());
        if let (true, Some(host), Some(plugin)) = (ready, &self.host, self.opened()) {
            self.asked = Some(host.answer(plugin, answer));
            self.said = None;
        }
    }

    /// Show `shelf`, with the same plugin's page open.
    fn show(&mut self, shelf: Shelf) {
        let open = self.opened().map(|plugin| (plugin.name.clone(), plugin.place, plugin.held.first().map(|held| held.id.clone())));
        self.shelf = shelf;
        self.open = open.and_then(|(name, place, id)| {
            let is_it = |plugin: &&Listed| plugin.name == name && plugin.place == place;
            let same_id = |plugin: &Listed| plugin.held.iter().any(|held| Some(&held.id) == id.as_ref());
            let all = || self.shelf.plugins.iter().enumerate().filter(|(_, plugin)| is_it(plugin));
            all().find(|(_, plugin)| same_id(plugin)).or_else(|| all().next()).map(|(at, _)| at)
        });
        self.turned();
    }

    /// Another page is on the screen, or the same one with other rows.
    fn turned(&self) {
        self.scroll.set(0);
        self.rows.replace(None);
        self.read.set(0);
    }

    fn visible(&self) -> Vec<usize> {
        self.shelf.matching(self.filter.text())
    }

    /// Nothing is left while an answer is on its way, so that nobody misses what came of it.
    fn back(&mut self) -> Step<()> {
        if self.asked.is_some() {
            return Step::Stay;
        }
        if self.open.take().is_some() {
            self.said = None;
            self.turned();
        } else if self.filter.is_empty() {
            return Step::Done(());
        } else {
            self.filter.take();
            self.cursor.reset();
        }
        Step::Stay
    }

    fn list_key(&mut self, k: &KeyEvent) {
        let visible = self.visible();
        if self.cursor.key(k, visible.len(), 10) {
            return;
        }
        if k.code == KeyCode::Enter {
            self.open = visible.get(self.cursor.selected).copied();
            self.turned();
        } else if field_key(&mut self.filter, k) {
            self.cursor.reset();
        }
    }

    fn page_key(&self, k: &KeyEvent) {
        let at = self.scroll.get();
        self.scroll.set(match k.code {
            KeyCode::Up => at.saturating_sub(1),
            KeyCode::Down => at.saturating_add(1),
            KeyCode::PageUp => at.saturating_sub(10),
            KeyCode::PageDown => at.saturating_add(10),
            KeyCode::Home => 0,
            KeyCode::End => usize::MAX,
            _ => at,
        });
    }
}

impl Interactive for PluginScreen {
    type Out = ();

    fn key(&mut self, k: &KeyEvent) -> Step<()> {
        if k.code == KeyCode::Char('c') && ctrl(k) {
            return Step::Done(());
        }
        match k.code {
            KeyCode::Esc => return self.back(),
            KeyCode::Char('y') if self.open.is_some() && !ctrl(k) => self.answer(Answer::Yes),
            KeyCode::Char('n') if self.open.is_some() && !ctrl(k) => self.answer(Answer::TakeBack),
            _ if self.open.is_some() => self.page_key(k),
            _ => self.list_key(k),
        }
        Step::Stay
    }

    fn paste(&mut self, text: &str) {
        if self.open.is_none() {
            self.filter.insert_str(&crate::render::clean(text).split_whitespace().collect::<Vec<_>>().join(" "));
            self.cursor.reset();
        }
    }

    fn waiting(&self) -> bool {
        self.asked.is_some()
    }

    fn poll(&mut self) {
        let answer = match self.asked.as_ref().map(Receiver::try_recv) {
            None | Some(Err(TryRecvError::Empty)) => return,
            Some(Ok(answer)) => Some(answer),
            Some(Err(TryRecvError::Disconnected)) => None,
        };
        self.asked = None;
        match answer {
            Some(Said { shelf, line }) => {
                self.show(shelf);
                self.said = Some((line, Instant::now()));
            }
            None => self.said = Some((Err("Something went wrong. Try again.".into()), Instant::now())),
        }
    }

    fn draw(&self, width: usize, height: usize, lk: &Look) -> Drawn {
        draw::draw(self, width, height, lk)
    }
}
