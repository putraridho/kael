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
    /// The AIs that get a column: those installed, and those with a plugin of their own.
    pub providers: Vec<Provider>,
    /// What could not be read, each in a sentence.
    pub notes: Vec<String>,
}

impl Shelf {
    pub fn new(plugins: Vec<Listed>, notes: Vec<String>, installed: impl Fn(Provider) -> bool) -> Self {
        let has_own = |provider| plugins.iter().any(|plugin| plugin.by(provider).is_some_and(|held| !held.through_claude));
        let providers = Provider::ALL.into_iter().filter(|provider| installed(*provider) || has_own(*provider)).collect();
        Self { plugins, providers, notes }
    }

    /// The plugins that have every word of `text` in their name, description or marketplace.
    fn matching(&self, text: &str) -> Vec<usize> {
        let words: Vec<String> = text.split_whitespace().map(str::to_lowercase).collect();
        let has_all = |plugin: &Listed| {
            let markets: Vec<&str> = plugin.held.iter().filter_map(|held| held.from.as_deref()).collect();
            let hay = format!("{} {} {}", plugin.name, plugin.description, markets.join(" ")).to_lowercase();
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

    fn named<'a>(&'a self, name: &'a str) -> impl Iterator<Item = usize> + 'a {
        self.plugins.iter().enumerate().filter(|(_, plugin)| plugin.name.eq_ignore_ascii_case(name.trim())).map(|(at, _)| at)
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
    } else {
        ("off", Role::Faint)
    }
}

/// What the screen asks of the session.
pub trait PluginHost: Send {
    /// Keep the person's yes to `plugin` as it is shown, for every AI in which it waits.
    fn say_yes(&self, plugin: &Listed) -> Receiver<Said>;
}

/// What came of a yes: a line for the page, or why it is missing, and the plugins as they are now.
pub struct Said {
    pub shelf: Shelf,
    pub line: Result<String, String>,
}

pub struct PluginScreen {
    shelf: Shelf,
    host: Option<Box<dyn PluginHost>>,
    asked: Option<Receiver<Said>>,
    said: Option<Result<String, String>>,
    /// Whether the end of the open page was on the screen: only then can it have a yes, since
    /// what the plugin runs may stand there.
    read: Cell<bool>,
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
        Self { shelf, host: None, asked: None, said: None, read: Cell::new(false), filter, cursor: ListCursor::default(), open, scroll: Cell::new(0), rows: RefCell::new(None) }
    }

    /// The screen with somebody to say yes to.
    pub fn with(self, host: Box<dyn PluginHost>) -> Self {
        Self { host: Some(host), ..self }
    }

    fn opened(&self) -> Option<&Listed> {
        self.shelf.plugins.get(self.open?)
    }

    /// Whether `y` says yes to the open plugin now, once its page was read to the end.
    fn takes_a_yes(&self) -> bool {
        self.host.is_some() && self.asked.is_none() && self.opened().is_some_and(Listed::can_have_a_yes)
    }

    fn say_yes(&mut self) {
        if let (true, Some(host), Some(plugin)) = (self.takes_a_yes() && self.read.get(), &self.host, self.opened()) {
            self.asked = Some(host.say_yes(plugin));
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
        self.read.set(false);
    }

    fn visible(&self) -> Vec<usize> {
        self.shelf.matching(self.filter.text())
    }

    fn back(&mut self) -> Step<()> {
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
            KeyCode::Char('y') if self.open.is_some() && !ctrl(k) => self.say_yes(),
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
                self.said = Some(line);
            }
            None => self.said = Some(Err("your yes was not kept: try again".into())),
        }
    }

    fn draw(&self, width: usize, height: usize, lk: &Look) -> Drawn {
        draw::draw(self, width, height, lk)
    }
}
