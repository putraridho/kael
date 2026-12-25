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
//!   + Add a plugin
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
//!
//! A plugin is added on two pages of their own ([`adding`]) and deleted on another ([`deleting`]).

use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent};
use kael_backend::infrastructure::mcp_list::{Place, Provider};
use kael_backend::infrastructure::plugin_add::{Found, Marketplaces, Offer, Stop, ToAdd, ADDS_TO};
use kael_backend::infrastructure::plugin_list::{Listed, State};

use crate::input::editor::Editor;
use crate::render::look::{menu_top, Look, Role};
use crate::render::truncate_to_width;
use crate::views::page::about;
use kael_approval::domain::visible_text::visible;
use crate::views::interactive::{ctrl, field_key, Drawn, Interactive, ListCursor, Step};

use adding::{Finding, Next, Offering};
use deleting::{can_be_deleted, Deleting};
use reader::Reader;

mod adding;
mod deleting;
mod draw;
mod reader;
#[cfg(test)]
mod tests;
mod ticks;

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

    /// Whether a plugin has this name.
    pub fn has(&self, name: &str) -> bool {
        self.named(name).next().is_some()
    }

    fn named<'a>(&'a self, name: &'a str) -> impl Iterator<Item = usize> + 'a {
        self.plugins.iter().enumerate().filter(|(_, plugin)| plugin.name.eq_ignore_ascii_case(name.trim())).map(|(at, _)| at)
    }
}

/// The page of a plugin that is to be added, as text.
pub fn offer_text(plugin: &ToAdd, width: usize, lk: &Look) -> String {
    let refused = plugin.of.iter().filter_map(|(provider, of)| Some(lk.decide(&truncate_to_width(&visible(&format!("{}: {}", provider.name(), of.as_ref().err()?)), width))));
    let head = [menu_top(&visible(&plugin.offer.name), &format!("from {}", plugin.offer.marketplace), width, lk)];
    let rows = head.into_iter().chain(about(&plugin.offer.description, width, lk)).chain(refused).chain([String::new()]);
    rows.chain(adding::page(plugin, width, lk)).collect::<Vec<_>>().join("\n")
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

/// How long after an answer, and the keys that went on after it, the next one counts.
const PAUSE: Duration = Duration::from_secs(1);

/// Something that is asked and answered later. Whatever still works on it is stopped once nobody
/// waits for it any more, unless it `goes_on`.
pub struct Job<T> {
    answer: Receiver<T>,
    stop: Stop,
    goes_on: bool,
}

impl<T: Send + 'static> Job<T> {
    /// Answer with what `work` comes to, without holding up the screen.
    pub fn new(work: impl FnOnce(&Stop) -> T + Send + 'static) -> Self {
        let (tell, answer) = std::sync::mpsc::channel();
        let stop = Stop::default();
        let stopped = stop.clone();
        std::thread::spawn(move || drop(tell.send(work(&stopped))));
        Self { answer, stop, goes_on: false }
    }

    pub fn that_goes_on(mut self) -> Self {
        self.goes_on = true;
        self
    }

    /// The answer, once it is there; an inner `None` when there will be none.
    fn take(job: &mut Option<Self>) -> Option<Option<T>> {
        let answer = match job.as_ref()?.answer.try_recv() {
            Err(TryRecvError::Empty) => return None,
            Err(TryRecvError::Disconnected) => None,
            Ok(answer) => Some(answer),
        };
        *job = None;
        Some(answer)
    }
}

impl<T> Drop for Job<T> {
    fn drop(&mut self) {
        if !self.goes_on {
            self.stop.store(true, Ordering::Relaxed);
        }
    }
}

/// What the screen asks of the session.
pub trait PluginHost: Send {
    /// Keep the person's yes to `plugin` as it is shown, or take back the ones they gave it.
    fn answer(&self, plugin: &Listed, answer: Answer) -> Job<Said>;
    /// Why no plugin can be looked for (local-only privacy).
    fn closed(&self) -> Option<String>;
    fn marketplaces(&self) -> Job<Marketplaces>;
    /// What is in the place that the person typed. `have`: the plugins there are.
    fn look_in(&self, place: &str, have: &[Listed]) -> Job<Result<Found, String>>;
    fn read(&self, offer: &Offer, have: &[Listed]) -> Job<Result<ToAdd, String>>;
    /// The plugin that an AI calls `id`, from its marketplace.
    fn read_again(&self, id: &str, have: &[Listed]) -> Job<Result<ToAdd, String>>;
    fn add(&self, plugin: &ToAdd, to: &[Provider]) -> Job<Said>;
    fn delete(&self, plugin: &Listed, from: &[Provider]) -> Job<Said>;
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
    asked: Option<Job<Said>>,
    /// What came of the last answer, and when: a key that is held down is no second one.
    said: Option<(Result<String, String>, Instant)>,
    filter: Editor,
    cursor: ListCursor,
    /// The plugin whose page is open.
    open: Option<usize>,
    reader: Reader,
    /// The pages over that one, or over the list.
    finding: Option<Finding>,
    offering: Option<Offering>,
    deleting: Option<Deleting>,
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
        Self { shelf, host: None, asked: None, said: None, filter, cursor: ListCursor::default(), open, reader: Reader::default(), finding: None, offering: None, deleting: None }
    }

    /// The screen with somebody to say yes to, and to add and delete a plugin.
    pub fn with(self, host: Box<dyn PluginHost>) -> Self {
        let mut screen = Self { host: Some(host), ..self };
        screen.home();
        screen
    }

    /// Open the page that adds a plugin: the one called `words`, or what is in that place.
    pub fn adding(mut self, words: &str) -> Self {
        if let Some(host) = &self.host {
            let mut finding = Finding::new(host.as_ref(), words.trim());
            if finding.is_a_place() && host.closed().is_none() {
                finding.look(host.as_ref(), &self.shelf);
            }
            self.open = None;
            self.finding = Some(finding);
        }
        self
    }

    /// Open the page that deletes the open plugin, if there is one that can be.
    pub fn deleting(mut self) -> Self {
        self.delete_page();
        self
    }

    /// Whether the list starts with the way to add one.
    fn doors(&self) -> usize {
        usize::from(self.host.is_some())
    }

    /// The first plugin that matches, or the way to add one when none does.
    fn home(&mut self) {
        self.cursor = ListCursor::at(if self.visible().is_empty() { 0 } else { self.doors() });
    }

    fn opened(&self) -> Option<&Listed> {
        self.shelf.plugins.get(self.open?)
    }

    /// Whether the open plugin can have `answer`. For a yes its page has to be read first.
    fn takes(&self, answer: Answer) -> bool {
        let can = |plugin: &Listed| match answer {
            Answer::Yes => !plugin.takes_a_yes().is_empty(),
            Answer::TakeBack => !plugin.given_here().is_empty(),
        };
        self.host.is_some() && self.asked.is_none() && self.opened().is_some_and(can)
    }

    fn can_delete(&self) -> bool {
        self.host.is_some() && self.asked.is_none() && self.opened().is_some_and(can_be_deleted)
    }

    /// The id by which the open plugin can go to another AI, and to which.
    fn can_go_to(&self) -> Option<(String, Vec<Provider>)> {
        let plugin = self.opened().filter(|plugin| self.host.is_some() && self.asked.is_none() && plugin.place == Place::Everywhere)?;
        let has = |provider: Provider| plugin.by(provider).filter(|held| !held.through_claude);
        let id = ADDS_TO.into_iter().find_map(|provider| has(provider).filter(|held| held.from.as_deref().is_some_and(|from| from != "skills-dir" && from != "synced")))?.id.clone();
        let to: Vec<Provider> = ADDS_TO.into_iter().filter(|provider| has(*provider).is_none() && self.shelf.providers.contains(provider)).collect();
        (!to.is_empty()).then_some((id, to))
    }

    /// Whether this press comes right after an answer: a key that is held down.
    fn is_too_soon(&mut self) -> bool {
        self.said.as_mut().is_some_and(|(_, at)| std::mem::replace(at, Instant::now()).elapsed() < PAUSE)
    }

    fn answer(&mut self, answer: Answer) {
        let is_too_soon = self.is_too_soon();
        let ready = self.takes(answer) && !is_too_soon && (answer == Answer::TakeBack || self.reader.is_read());
        if let (true, Some(host), Some(plugin)) = (ready, &self.host, self.opened()) {
            self.asked = Some(host.answer(plugin, answer));
            self.said = None;
        }
    }

    /// Show `shelf`, with the same plugin's page open.
    fn show(&mut self, shelf: Shelf) {
        let open = self.opened().map(|plugin| (plugin.name.clone(), plugin.place, plugin.held.first().map(|held| held.id.clone())));
        self.shelf = shelf;
        self.open = open.and_then(|(name, place, id)| self.at(&name, place, id.as_deref()));
        self.reader.turned();
    }

    /// The plugin of this name there, best the one that an AI calls `id`.
    fn at(&self, name: &str, place: Place, id: Option<&str>) -> Option<usize> {
        let same_id = |plugin: &Listed| plugin.held.iter().any(|held| Some(held.id.as_str()) == id);
        let all = || self.shelf.plugins.iter().enumerate().filter(|(_, plugin)| plugin.name == name && plugin.place == place);
        all().find(|(_, plugin)| same_id(plugin)).or_else(|| all().next()).map(|(at, _)| at)
    }

    fn visible(&self) -> Vec<usize> {
        self.shelf.matching(self.filter.text())
    }

    /// Nothing is left while an answer is on its way, so that nobody misses what came of it.
    fn back(&mut self) -> Step<()> {
        if self.asked.is_some() {
            return Step::Stay;
        }
        self.said = None;
        if self.offering.take().is_some() || self.deleting.take().is_some() {
        } else if let Some(finding) = &mut self.finding {
            if !finding.back() {
                self.finding = None;
                self.home();
            }
        } else if self.open.take().is_some() {
            self.reader.turned();
        } else if self.filter.is_empty() {
            return Step::Done(());
        } else {
            self.filter.take();
            self.home();
        }
        Step::Stay
    }

    fn list_key(&mut self, k: &KeyEvent) {
        let (visible, doors) = (self.visible(), self.doors());
        if self.cursor.key(k, doors + visible.len(), 10) {
            return;
        }
        if k.code == KeyCode::Enter {
            self.said = None;
            match self.cursor.selected.checked_sub(doors) {
                None => self.finding = self.host.as_ref().map(|host| Finding::new(host.as_ref(), self.filter.text().trim())),
                Some(at) => {
                    self.open = visible.get(at).copied();
                    self.reader.turned();
                }
            }
        } else if field_key(&mut self.filter, k) {
            self.said = None;
            self.home();
        }
    }

    fn delete_page(&mut self) {
        if self.can_delete() {
            self.deleting = self.opened().map(Deleting::of);
            self.said = None;
        }
    }

    /// The page to add the open plugin to the AIs that don't have it.
    fn add_page(&mut self) {
        if let (Some((id, _)), Some(host), Some(plugin)) = (self.can_go_to(), &self.host, self.opened()) {
            self.offering = Some(Offering::asked(&plugin.name, host.read_again(&id, &self.shelf.plugins)));
            self.said = None;
        }
    }

    fn card_key(&mut self, k: &KeyEvent) {
        match k.code {
            KeyCode::Char('y') if !ctrl(k) => self.answer(Answer::Yes),
            KeyCode::Char('n') if !ctrl(k) => self.answer(Answer::TakeBack),
            KeyCode::Char('d') if !ctrl(k) => self.delete_page(),
            KeyCode::Char('a') if !ctrl(k) => self.add_page(),
            _ => self.reader.key(k),
        }
    }

    fn offering_key(&mut self, k: &KeyEvent) {
        let is_too_soon = k.code == KeyCode::Char('y') && self.is_too_soon();
        let (Some(offering), Some(host), None) = (&mut self.offering, &self.host, &self.asked) else { return };
        match k.code {
            KeyCode::Char('y') if !ctrl(k) => {
                if let Some(plugin) = offering.plugin.as_ref().filter(|_| !is_too_soon && offering.can_be_added() && offering.reader.is_read()) {
                    self.asked = Some(host.add(plugin, &offering.ticks.ticked()));
                    self.said = None;
                }
            }
            _ if offering.ticks.key(k) => {}
            _ => offering.reader.key(k),
        }
    }

    fn deleting_key(&mut self, k: &KeyEvent) {
        let is_too_soon = k.code == KeyCode::Char('y') && self.is_too_soon();
        let (Some(deleting), Some(host), None) = (&mut self.deleting, &self.host, &self.asked) else { return };
        if k.code != KeyCode::Char('y') || ctrl(k) {
            deleting.ticks.key(k);
        } else if let Some(plugin) = self.open.and_then(|at| self.shelf.plugins.get(at)).filter(|_| !is_too_soon && deleting.can_go()) {
            self.asked = Some(host.delete(plugin, &deleting.ticks.ticked()));
            self.said = None;
        }
    }

    fn next(&mut self, next: Next) {
        let Some(host) = &self.host else { return };
        self.said = None;
        self.offering = Some(match next {
            Next::Offer(offer) => Offering::asked(&offer.name, host.read(&offer, &self.shelf.plugins)),
            Next::Plugin(plugin) => Offering::of(plugin, &self.shelf.providers),
        });
    }

    /// Take in what came of an answer: the plugin's own page shows it, once it has one.
    fn settle(&mut self, answer: Option<Said>) {
        let Some(Said { shelf, line }) = answer else {
            self.said = Some((Err("Something went wrong. Try again.".into()), Instant::now()));
            return;
        };
        let added = self.offering.as_ref().and_then(|offering| offering.plugin.as_ref()).map(|plugin| (plugin.offer.name.clone(), plugin.offer.id()));
        self.show(shelf);
        if let Some((name, id)) = added {
            let is_there = self.shelf.plugins.iter().any(|plugin| plugin.held.iter().any(|held| held.id == id));
            if let Some(at) = self.at(&name, Place::Everywhere, Some(&id)).filter(|_| is_there) {
                (self.open, self.offering, self.finding) = (Some(at), None, None);
                self.filter.take();
            }
        }
        if self.deleting.is_some() {
            self.deleting = None;
        }
        self.said = Some((line, Instant::now()));
        if self.open.is_none() && self.finding.is_none() {
            self.home();
        }
    }
}

impl Interactive for PluginScreen {
    type Out = ();

    fn key(&mut self, k: &KeyEvent) -> Step<()> {
        if k.code == KeyCode::Char('c') && ctrl(k) {
            return match &self.asked {
                Some(job) if !job.goes_on => {
                    job.stop.store(true, Ordering::Relaxed);
                    Step::Stay
                }
                _ => Step::Done(()),
            };
        }
        if k.code == KeyCode::Esc {
            return self.back();
        }
        if self.offering.is_some() {
            self.offering_key(k);
        } else if self.deleting.is_some() {
            self.deleting_key(k);
        } else if let (Some(finding), Some(host)) = (&mut self.finding, &self.host) {
            if let Some(next) = finding.key(k, host.as_ref(), &self.shelf) {
                self.next(next);
            }
        } else if self.open.is_some() {
            self.card_key(k);
        } else {
            self.list_key(k);
        }
        Step::Stay
    }

    fn paste(&mut self, text: &str) {
        let text = crate::render::clean(text).split_whitespace().collect::<Vec<_>>().join(" ");
        if self.offering.is_some() || self.deleting.is_some() {
        } else if let Some(finding) = &mut self.finding {
            finding.typed(&text);
        } else if self.open.is_none() {
            self.filter.insert_str(&text);
            self.home();
        }
    }

    fn waiting(&self) -> bool {
        self.asked.is_some() || self.offering.as_ref().is_some_and(Offering::waiting) || self.finding.as_ref().is_some_and(Finding::waiting)
    }

    fn poll(&mut self) {
        if let Some(answer) = Job::take(&mut self.asked) {
            self.settle(answer);
        }
        if let Some(offering) = &mut self.offering {
            offering.poll(&self.shelf.providers);
        }
        if let Some(next) = self.finding.as_mut().and_then(Finding::poll) {
            self.next(next);
        }
    }

    fn draw(&self, width: usize, height: usize, lk: &Look) -> Drawn {
        draw::draw(self, width, height, lk)
    }
}
