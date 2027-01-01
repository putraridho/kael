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
//! [↑↓] move   [enter] open   [esc] close
//! ```
//!
//! A plugin is added on two pages of their own ([`adding`]), and there is one each to delete it
//! ([`deleting`]), to update it ([`updating`]) and to turn it on or off ([`switching`]).

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use crossterm::event::{KeyCode, KeyEvent};
use kael_backend::infrastructure::mcp_list::{Place, Provider};
use kael_backend::infrastructure::plugin_add::{is_the_same, needed_by, stays_as_it_is, ToAdd, ToUpdate, ADDS_TO, CHANGED_SINCE, FROM_MARKETPLACES};
use kael_backend::infrastructure::plugin_list::{Held, Listed, State};

use crate::input::editor::Editor;
use crate::render::look::{menu_top, Look, Role};
use kael_approval::domain::visible_text::visible;
use crate::views::page::wrapped;
use crate::views::interactive::{ctrl, field_key, Drawn, Interactive, ListCursor, Step};

pub use adding::{cannot_add_to, matching, not_installed, NO_AI};
use adding::{Finding, Next, Offering};
use deleting::Deleting;
use host::AtWork;
pub use host::{Answer, Job, PluginHost, Said};
use reader::Reader;
pub use switching::GROKS_COMMENTS;
use switching::Switching;
use updating::Updating;

mod adding;
mod deleting;
mod draw;
mod host;
mod reader;
mod switching;
#[cfg(test)]
mod tests;
mod ticks;
mod updating;

/// What the screen shows, as it was when it opened.
#[derive(Debug, Clone, Default)]
pub struct Shelf {
    pub plugins: Vec<Listed>,
    /// The AIs that get a column: those installed, and those with a plugin of the person's own, or
    /// with one that waits for a yes in Kael or has it.
    pub providers: Vec<Provider>,
    /// What could not be read, each in a sentence.
    pub notes: Vec<String>,
    /// The AIs whose settings can't be read, so that nothing can be added there.
    pub unreadable: Vec<Provider>,
    /// Where those that the person added in Kael came from, by their names.
    pub places: BTreeMap<String, String>,
    /// Grok's settings have comments, which its own commands take out.
    pub grok_has_comments: bool,
    /// It is shown by `kael plugins`, where a command is typed otherwise.
    pub is_in_shell: bool,
}

/// The end of a note on what the list couldn't read.
pub const UNTOLD: &str = ", so Kael can't tell all of what is installed and on";

/// `text`, which can have colors, with the commands of `/plugins` as they are typed in a shell. What only the
/// screen can do is done in Kael.
pub fn in_the_shell(text: &str) -> String {
    const HERE: &str = "/plugins";
    const THERE: &str = "run kael here, then /plugins";
    const IN_BOTH: [&str; 7] = ["<name>", "add", "delete", "update", "on", "off", "list"];
    let text = &text.replace("turn it off with /privacy", "turn it off: run kael here, then /privacy");
    let mut said = String::new();
    let mut left = text.as_str();
    while let Some(at) = left.find(HERE) {
        let (before, rest) = (&left[..at], &left[at + HERE.len()..]);
        let text_before = before.rsplit_once('\x1b').filter(|(_, paint)| paint.strip_suffix('m').is_some_and(|codes| !codes.contains('m'))).map_or(before, |(text, _)| text);
        let is_a_command = text_before.chars().last().is_none_or(|c| c.is_whitespace()) && !rest.starts_with(|c: char| c.is_alphanumeric() || c == '/');
        let is_in_both = rest.strip_prefix(' ').and_then(|rest| rest.split_whitespace().next()).is_some_and(|word| IN_BOTH.contains(&word));
        said += before;
        said += if !is_a_command { HERE } else if is_in_both { "kael plugins" } else { THERE };
        left = rest;
    }
    said += left;
    const PAGE: &str = "say yes to it on its page";
    if text.contains(HERE) { said } else { said.replacen(PAGE, &format!("{PAGE}: {THERE}"), 1) }
}

impl Shelf {
    /// What the other AIs would make of a plugin is left out: they aren't there.
    pub fn new(mut plugins: Vec<Listed>, notes: Vec<String>, installed: impl Fn(Provider) -> bool) -> Self {
        let has_own = |provider| plugins.iter().any(|plugin| plugin.by(provider).is_some_and(|held| !held.through_claude && (held.waits.is_some() || held.given.is_some() || plugin.place != Place::Project)));
        let providers: Vec<Provider> = Provider::ALL.into_iter().filter(|provider| installed(*provider) || has_own(*provider)).collect();
        for plugin in &mut plugins {
            plugin.held.retain(|held| providers.contains(&held.provider));
        }
        plugins.retain(|plugin| !plugin.held.is_empty() || plugin.pack.is_some());
        Self { plugins, providers, notes, ..Self::default() }
    }

    /// Whether adding a plugin `to` these AIs takes the comments out of Grok's settings. Beside Claude Code, Grok
    /// gets a copy of its own only where its settings keep it from Claude Code's.
    pub fn loses_groks_comments(&self, to: &[Provider]) -> bool {
        self.grok_has_comments && to.contains(&Provider::Grok) && !to.contains(&Provider::Claude)
    }

    /// The notes on what the list couldn't read: an AI can have a plugin there that doesn't show.
    pub fn unread(&self) -> impl Iterator<Item = &str> {
        self.notes.iter().map(String::as_str).filter(|note| note.ends_with(UNTOLD))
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

    /// Whether `words` name or fit any plugin.
    pub fn has_any(&self, words: &str) -> bool {
        !self.matching(words).is_empty()
    }

    /// The AIs that have `plugin` under another name, which is what its manifest calls it, and that name.
    fn called_otherwise(&self, plugin: &Listed) -> Vec<(Provider, &str)> {
        let is_from_a_market = |held: &&Held| !held.through_claude && held.id.contains('@');
        let has_it = |other: &Listed, its: &Held| other.held.iter().filter(is_from_a_market).any(|held| is_the_same(held, its));
        let of = |provider: Provider| {
            let others = self.plugins.iter().filter(|other| other.place == plugin.place && other.name != plugin.name);
            let named = others.filter_map(|other| Some((other, other.by(provider).filter(|its| !its.through_claude && !its.id.contains('@'))?)));
            named.into_iter().find(|(other, its)| has_it(plugin, its) && !has_it(other, its)).map(|(other, _)| (provider, other.name.as_str()))
        };
        [Provider::Antigravity, Provider::Grok].into_iter().filter(|provider| plugin.by(*provider).is_none()).filter_map(of).collect()
    }

    /// Whether a plugin has this name.
    pub fn has(&self, name: &str) -> bool {
        self.named(name).next().is_some()
    }

    /// Whether one of the person's own has this name: one that a project brings doesn't take the place of a
    /// command that is typed.
    pub fn has_own(&self, name: &str) -> bool {
        self.named(name).any(|at| self.plugins[at].place == Place::Everywhere || self.plugins[at].pack.is_some())
    }

    /// Those called `name`, or `name@marketplace` as the AIs have it.
    fn named<'a>(&'a self, name: &'a str) -> impl Iterator<Item = usize> + 'a {
        self.plugins.iter().enumerate().filter(move |(_, plugin)| is_typed(&plugin.name, name) || plugin.held.iter().any(|held| is_typed(&held.id, name))).map(|(at, _)| at)
    }

    /// Those that [`Shelf::named`] finds, and of `name@marketplace` to the letter only that.
    pub fn called(&self, name: &str) -> Vec<&Listed> {
        let all: Vec<&Listed> = self.named(name).map(|at| &self.plugins[at]).collect();
        let is_it = |plugin: &&&Listed| name.contains('@') && plugin.held.iter().any(|held| held.id == name);
        let same: Vec<&Listed> = all.iter().filter(is_it).copied().collect();
        if same.is_empty() { all } else { same }
    }
}

/// Why nothing is added to an AI in [`Shelf::unreadable`].
const UNREADABLE: &str = "Kael can't read its settings, so it adds nothing there";

/// Whether what was `typed` is `known`, a plugin's name or what an AI calls it.
pub fn is_typed(known: &str, typed: &str) -> bool {
    known.eq_ignore_ascii_case(typed.trim())
}

/// That those of `only` which don't have `plugin` don't.
pub fn missing_in(plugin: &Listed, only: &[Provider]) -> Option<String> {
    let missing: Vec<&str> = only.iter().filter(|provider| plugin.by(**provider).is_none()).map(|provider| provider.name()).collect();
    (!missing.is_empty()).then(|| format!("{} {} have {}", adding::in_words(&missing), if missing.len() == 1 { "doesn't" } else { "don't" }, visible(&plugin.name)))
}

/// The page of a plugin that is to be added to some of `providers`, as text.
pub fn offer_text(shelf: &Shelf, plugin: &ToAdd, providers: &[Provider], width: usize, lk: &Look) -> String {
    let head = [menu_top(&visible(&plugin.offer.name), "", width, lk)];
    let rows = head.into_iter().chain(adding::what(plugin, width, lk)).chain(adding::refused(plugin, providers, |why| draw::typed_there(shelf, why), width, lk));
    let unreadable = plugin.takers().filter(|provider| providers.contains(provider) && shelf.unreadable.contains(provider)).flat_map(|provider| wrapped(&format!("{}: {UNREADABLE}", provider.name()), width, |l| lk.decide(l)));
    let rows = rows.chain(unreadable).chain(draw::unread(shelf, width, lk)).chain([String::new()]);
    rows.chain(adding::page(plugin, providers, "Once added", width, lk)).collect::<Vec<_>>().join("\n")
}

/// What goes when `plugin` is deleted `from` these AIs, as text.
pub fn delete_text(shelf: &Shelf, plugin: &Listed, from: &[Provider], width: usize, lk: &Look) -> String {
    let its = plugin.held.iter().filter(|held| from.contains(&held.provider)).map(|held| held.provider.name()).collect::<Vec<_>>().join(", ");
    let head = [menu_top(&format!("delete {}", draw::title(shelf, plugin)), &its, width, lk)];
    let groks = if from.contains(&Provider::Claude) && plugin.by(Provider::Grok).is_some_and(|held| held.through_claude) { " Grok uses Claude Code's, so it goes there too." } else { "" };
    head.into_iter().chain(wrapped(&(deleting::what_goes(shelf, plugin, from, &needed_by(plugin, &shelf.plugins)) + groks), width, |l| lk.ink(l))).chain(draw::unread(shelf, width, lk)).collect::<Vec<_>>().join("\n")
}

/// The page of the newest version of `plugin`, as text, and the AIs that get it where the person named
/// none, or those of them that can.
pub fn update_text(shelf: &Shelf, newest: &ToUpdate, plugin: &Listed, only: &[Provider], width: usize, lk: &Look) -> (String, Vec<Provider>) {
    let of = updating::first_ticked(newest, only);
    if newest.of.is_empty() {
        return (updating::is_new(&plugin.name, newest), of);
    }
    let head = [menu_top(&format!("update {}", visible(&plugin.name)), &of.iter().map(|provider| provider.name()).collect::<Vec<_>>().join(", "), width, lk)];
    let left = newest.of.iter().filter_map(|one| Some(format!("{}: {}", one.was.provider.name(), one.why_not.as_ref()?))).flat_map(|why| wrapped(&visible(&draw::typed_there(shelf, &why)), width, |l| lk.decide(l)));
    (head.into_iter().chain(left).chain(draw::unread(shelf, width, lk)).chain(updating::text(newest, width, lk)).collect::<Vec<_>>().join("\n"), of)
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
/// A key that is held down comes again sooner than this, and nobody taps as fast.
const REPEAT: Duration = Duration::from_millis(150);

/// The time after something new is on the screen, in which a key is not for it: one that was held down
/// since before, for as long as it is, or one that was pressed for what stood there.
struct Pause {
    since: Instant,
    last: Option<Instant>,
}

impl Default for Pause {
    fn default() -> Self {
        Self { since: Instant::now(), last: None }
    }
}

impl Pause {
    fn is_too_soon(&mut self) -> bool {
        let now = Instant::now();
        if self.last.replace(now).is_some_and(|last| now - last < REPEAT) {
            self.since = now;
        }
        now - self.since < PAUSE
    }
}

pub struct PluginScreen {
    shelf: Shelf,
    host: Option<Box<dyn PluginHost>>,
    asked: Option<Job<Said>>,
    /// What came of the last answer, and when: a key that is held down is no second one.
    said: Option<(Result<String, String>, Pause)>,
    /// The last key was a `y` that only came too soon to count.
    was_too_soon: bool,
    filter: Editor,
    cursor: ListCursor,
    /// The plugin whose page is open.
    open: Option<usize>,
    reader: Reader,
    /// The pages over that one, or over the list.
    finding: Option<Finding>,
    offering: Option<Offering>,
    deleting: Option<Deleting>,
    updating: Option<Updating>,
    switching: Option<Switching>,
    /// The only AIs that a page has ticked at first, when there are any.
    only: Vec<Provider>,
    /// What an AI calls the plugin that the person asked for, when they called it that.
    id: Option<String>,
}

impl PluginScreen {
    /// Open the page of the plugin called `words`, or the list with only those that match.
    pub fn open(shelf: Shelf, words: &str) -> Self {
        let words = words.trim();
        let mut named = shelf.named(words);
        let open = named.next().filter(|_| named.next().is_none());
        drop(named);
        let id = open.filter(|at| !shelf.plugins[*at].name.eq_ignore_ascii_case(words)).map(|_| words.to_string());
        let mut filter = Editor::default();
        if open.is_none() {
            filter.set(words);
        }
        Self { shelf, host: None, asked: None, said: None, was_too_soon: false, filter, cursor: ListCursor::default(), open, reader: Reader::default(), finding: None, offering: None, deleting: None, updating: None, switching: None, only: Vec::new(), id }
    }

    /// The screen with somebody to say yes to, and to add and delete a plugin.
    pub fn with(self, host: Box<dyn PluginHost>) -> Self {
        let mut screen = Self { host: Some(host), ..self };
        screen.home();
        screen
    }

    /// The screen with `why` there is nothing of what was asked for.
    pub fn saying(self, why: String) -> Self {
        Self { said: Some((Err(why), Pause::default())), ..self }
    }

    /// The screen for `only` these AIs, or for all when there are none.
    pub fn only(self, only: Vec<Provider>) -> Self {
        Self { only, ..self }
    }

    /// Open the page that adds a plugin: the one called `words`, best of those in this `place`.
    pub fn adding(mut self, place: Option<&str>, words: &str) -> Self {
        if let Some(host) = &self.host {
            let mut finding = Finding::new(host.as_ref(), place.unwrap_or(words));
            if place.is_some() && host.closed().is_none() {
                finding.look(host.as_ref(), &self.shelf, words);
            }
            self.open = None;
            self.finding = Some(finding);
        }
        self
    }

    /// Open the page that deletes the open plugin, if there is one.
    pub fn deleting(mut self) -> Self {
        if self.can_delete() && self.lacking().is_none() { self.delete_page() } else { self.say_why_not(|_, _| None) }
        self
    }

    /// Open the page that updates the open plugin, if there is one.
    pub fn updating(mut self) -> Self {
        if self.can_update() && self.lacking().is_none() && self.opened().is_some_and(|plugin| self.why_no_update(plugin).is_none()) { self.update_page() } else { self.say_why_not(Self::why_no_update) }
        self
    }

    /// Open the page that turns the open plugin on or off, if there is one.
    pub fn switching(mut self, on: bool) -> Self {
        if self.can_switch() && self.lacking().is_none() { self.switch_page(Some(on)) } else { self.say_why_not(Self::why_no_switch) }
        self
    }

    /// Say what `why` has against the open plugin, or that none is open.
    fn say_why_not(&mut self, why: impl Fn(&Self, &Listed) -> Option<String>) {
        let name = self.filter.text().trim().to_string();
        let why = match self.opened() {
            Some(plugin) => self.lacking().or_else(|| why(self, plugin)),
            None if self.shelf.plugins.is_empty() && name.is_empty() => None,
            None if name.is_empty() => Some("no plugin is named. Open the one that you mean: its page can do that".into()),
            None if self.shelf.has(&name) => Some(format!("you have more than one plugin called {name}. Open the one that you mean")),
            None => Some(format!("there is no plugin called {name}")),
        };
        self.only.clear();
        self.said = why.map(|why| (Err(why), Pause::default()));
    }

    /// That none of the AIs that were named has the open plugin.
    fn lacking(&self) -> Option<String> {
        let plugin = self.opened().filter(|plugin| !self.only.iter().any(|provider| plugin.by(*provider).is_some()))?;
        missing_in(plugin, &self.only)
    }

    fn why_no_update(&self, plugin: &Listed) -> Option<String> {
        let host = self.host.as_ref()?;
        host.why_no_update(plugin, &self.only).or_else(|| host.closed())
    }

    fn why_no_switch(&self, plugin: &Listed) -> Option<String> {
        if plugin.pack.is_some() {
            return Some("it is a pack of Kael's own, which is on as long as it is there".into());
        }
        plugin.held.iter().find_map(|held| Some(format!("{}: {}", held.provider.name(), stays_as_it_is(plugin, held, &[])?)))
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
            Answer::TakeBack => !plugin.given().is_empty(),
        };
        self.host.is_some() && self.asked.is_none() && self.opened().is_some_and(can)
    }

    fn can_delete(&self) -> bool {
        self.host.is_some() && self.asked.is_none() && self.opened().is_some_and(|plugin| plugin.pack.is_some() || !plugin.held.is_empty())
    }

    /// Whether there can be a newer version of the open plugin, and Kael may look for it.
    fn can_update(&self) -> bool {
        self.host.as_ref().is_some_and(|host| host.closed().is_none()) && self.asked.is_none() && self.opened().is_some_and(|plugin| plugin.pack.is_none() && plugin.place == Place::Everywhere && plugin.held.iter().any(|held| !held.through_claude))
    }

    fn can_switch(&self) -> bool {
        self.host.is_some() && self.asked.is_none() && self.opened().is_some_and(|plugin| plugin.pack.is_none() && plugin.held.iter().any(|held| stays_as_it_is(plugin, held, &[]).is_none()))
    }

    /// The id by which the open plugin can go to another AI, and to which.
    fn can_go_to(&self) -> Option<(String, Vec<Provider>)> {
        let plugin = self.opened().filter(|plugin| self.host.as_ref().is_some_and(|host| host.closed().is_none()) && self.asked.is_none() && plugin.place == Place::Everywhere)?;
        let has = |provider: Provider| plugin.by(provider).filter(|held| !held.through_claude);
        let id = FROM_MARKETPLACES.into_iter().find_map(|provider| has(provider).filter(|held| held.from.as_deref().is_some_and(|from| from != "skills-dir" && from != "synced")))?.id.clone();
        let elsewhere = self.shelf.called_otherwise(plugin);
        let to: Vec<Provider> = ADDS_TO.into_iter().filter(|provider| plugin.by(*provider).is_none() && self.shelf.providers.contains(provider) && !elsewhere.iter().any(|(there, _)| there == provider)).collect();
        (!to.is_empty()).then_some((id, to))
    }

    /// Whether this press comes right after an answer: a key that is held down.
    fn is_too_soon(&mut self) -> bool {
        self.said.as_mut().is_some_and(|(_, pause)| pause.is_too_soon())
    }

    fn answer(&mut self, answer: Answer) {
        let is_too_soon = self.is_too_soon();
        let can = self.takes(answer) && (answer == Answer::TakeBack || self.reader.is_read());
        let ready = can && !is_too_soon;
        self.was_too_soon = can && is_too_soon;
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
        if self.offering.take().is_some() || self.deleting.take().is_some() || self.updating.take().is_some() || self.switching.take().is_some() {
        } else if let Some(finding) = &mut self.finding {
            if !finding.back() {
                self.finding = None;
                self.only.clear();
                self.home();
            }
        } else if let Some(open) = self.open.take() {
            let row = self.visible().iter().position(|at| *at == open);
            self.cursor = row.map_or(self.cursor, |row| ListCursor::at(self.doors() + row));
            self.only.clear();
            self.id = None;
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

    /// Whether the page that is open waits for something from elsewhere, which Ctrl+C stops too.
    fn is_looking(&self) -> bool {
        self.updating.as_ref().is_some_and(Updating::waiting) || self.offering.as_ref().map_or_else(|| self.finding.as_ref().is_some_and(Finding::waiting), Offering::waiting)
    }

    fn delete_page(&mut self) {
        if self.can_delete() {
            self.deleting = self.opened().map(|plugin| Deleting::of(plugin, &self.only, self.id.as_deref(), needed_by(plugin, &self.shelf.plugins)));
            self.said = None;
        }
    }

    /// The page to add the open plugin to the AIs that don't have it.
    fn add_page(&mut self) {
        if let (Some((id, _)), Some(host), Some(plugin)) = (self.can_go_to(), &self.host, self.opened()) {
            self.offering = Some(Offering::asked(&plugin.name, host.read_again(&id, &self.shelf.plugins)));
            self.said = None;
            self.only.clear();
        }
    }

    /// The page that updates the open plugin, if it can be.
    fn update_page(&mut self) {
        if let (true, Some(host), Some(plugin)) = (self.can_update(), &self.host, self.opened()) {
            self.updating = Some(Updating::asked(&plugin.name, host.newest(plugin, self.id.as_deref(), &self.shelf.plugins)));
            self.said = None;
        }
    }

    /// `on`: what was typed already, for the AIs in `only`. Where it is so already, the page says it.
    fn switch_page(&mut self, on: Option<bool>) {
        if self.can_switch() {
            let mut said = None;
            self.switching = self.opened().map(|plugin| {
                let its = |id: &String| plugin.held.iter().filter(|held| is_typed(&held.id, id)).map(|held| held.provider).collect();
                let only: Vec<Provider> = self.id.as_ref().filter(|_| self.only.is_empty()).map_or_else(|| self.only.clone(), its);
                let have = &self.shelf.plugins;
                let switching = Switching::of(plugin, have, on.map(|on| (on, only.as_slice())));
                let its: Vec<&str> = plugin.held.iter().filter(|held| (only.is_empty() || only.contains(&held.provider)) && stays_as_it_is(plugin, held, have).is_none()).map(|held| held.provider.name()).collect();
                said = on.filter(|_| !its.is_empty() && switching.wanted(plugin, have).is_empty()).map(|on| format!("{} is {} already in {}.", visible(&plugin.name), if on { "on" } else { "off" }, adding::in_words(&its)));
                switching
            });
            self.said = said.map(|said| (Ok(said), Pause::default()));
        }
    }

    fn updating_key(&mut self, k: &KeyEvent) {
        let is_too_soon = k.code == KeyCode::Char('y') && self.is_too_soon();
        let (Some(updating), Some(host), None) = (&mut self.updating, &self.host, &self.asked) else { return };
        match k.code {
            KeyCode::Char('y') if !ctrl(k) => {
                let is_too_soon = updating.pause.is_too_soon() || is_too_soon;
                let newest = updating.newest.as_ref().filter(|_| updating.can_go() && updating.reader.is_read());
                self.was_too_soon = is_too_soon && newest.is_some();
                if let Some(newest) = newest.filter(|_| !is_too_soon) {
                    self.asked = Some(host.update(newest, &updating.ticks.ticked()));
                    self.said = None;
                }
            }
            _ if updating.ticks.key(k) => {}
            _ => updating.reader.key(k),
        }
    }

    fn switching_key(&mut self, k: &KeyEvent) {
        let is_too_soon = k.code == KeyCode::Char('y') && self.is_too_soon();
        let (Some(switching), Some(host), None) = (&mut self.switching, &self.host, &self.asked) else { return };
        if k.code != KeyCode::Char('y') || ctrl(k) {
            if switching.ticks.key(k) {
                switching.reader.turned();
            } else {
                switching.reader.key(k);
            }
        } else if let Some((plugin, wanted)) = self.open.and_then(|at| self.shelf.plugins.get(at)).map(|plugin| (plugin, switching.wanted(plugin, &self.shelf.plugins))).filter(|(_, wanted)| !wanted.is_empty() && switching.reader.is_read()) {
            self.was_too_soon = is_too_soon;
            if is_too_soon {
                return;
            }
            self.asked = Some(host.turn(plugin, &wanted));
            self.said = None;
        }
    }

    fn card_key(&mut self, k: &KeyEvent) {
        match k.code {
            KeyCode::Char('y') if !ctrl(k) => self.answer(Answer::Yes),
            KeyCode::Char('n') if !ctrl(k) => self.answer(Answer::TakeBack),
            KeyCode::Char('d') if !ctrl(k) => self.delete_page(),
            KeyCode::Char('a') if !ctrl(k) => self.add_page(),
            KeyCode::Char('u') if !ctrl(k) => self.update_page(),
            KeyCode::Char('o') if !ctrl(k) => self.switch_page(None),
            _ => self.reader.key(k),
        }
    }

    fn offering_key(&mut self, k: &KeyEvent) {
        let is_too_soon = k.code == KeyCode::Char('y') && self.is_too_soon();
        let (Some(offering), Some(host), None) = (&mut self.offering, &self.host, &self.asked) else { return };
        match k.code {
            KeyCode::Char('y') if !ctrl(k) => {
                let is_too_soon = offering.pause.is_too_soon() || is_too_soon;
                let plugin = offering.plugin.as_ref().filter(|_| offering.can_be_added() && offering.reader.is_read());
                self.was_too_soon = is_too_soon && plugin.is_some();
                if let Some(plugin) = plugin.filter(|_| !is_too_soon) {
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
            if deleting.ticks.key(k) {
                deleting.reader.turned();
            } else {
                deleting.reader.key(k);
            }
        } else if let Some(plugin) = self.open.and_then(|at| self.shelf.plugins.get(at)).filter(|_| deleting.can_go() && deleting.reader.is_read()) {
            self.was_too_soon = is_too_soon;
            if is_too_soon {
                return;
            }
            self.asked = Some(host.delete(plugin, &deleting.ticks.ticked()));
            self.said = None;
        }
    }

    fn next(&mut self, next: Next) {
        let Some(host) = &self.host else { return };
        self.said = None;
        self.offering = Some(match next {
            Next::Offer(offer) => Offering::asked(&offer.name, host.read(&offer, &self.shelf.plugins)),
            Next::Plugin(plugin) => Offering::of(plugin, &self.shelf, &self.only),
        });
    }

    /// Take in what came of an answer: the plugin's own page shows it, once it has one.
    fn settle(&mut self, answer: Option<Said>) {
        let pages = [self.offering.as_ref().map(|page| &page.reader), self.deleting.as_ref().map(|page| &page.reader), self.updating.as_ref().map(|page| &page.reader), self.switching.as_ref().map(|page| &page.reader)];
        pages.into_iter().flatten().chain([&self.reader]).for_each(|reader| reader.has_moved.set(false));
        let Some(Said { shelf, line }) = answer else {
            self.said = Some((Err("Something went wrong. Try again.".into()), Pause::default()));
            return;
        };
        let added = self.offering.as_ref().and_then(|offering| offering.plugin.as_ref()).cloned();
        let ids: Vec<String> = self.opened().into_iter().flat_map(|plugin| &plugin.held).map(|held| held.id.clone()).collect();
        self.show(shelf);
        let is_another = |plugin: &Listed| !plugin.held.is_empty() && !plugin.held.iter().any(|held| ids.contains(&held.id));
        self.switching = None;
        let now = self.opened().map(|plugin| plugin.held.clone()).unwrap_or_default();
        self.updating = self.updating.take().filter(|_| line.is_err()).and_then(|updating| updating.with_what_is_left(&now));
        if self.deleting.take().is_some() && self.opened().is_some_and(is_another) {
            self.open = None;
        }
        if let Some(plugin) = added {
            let best = self.at(&plugin.offer.name, Place::Everywhere, Some(&plugin.offer.id()));
            let has = |at: &usize| plugin.is_in(&self.shelf.plugins[*at]);
            if let Some(at) = best.filter(has).or_else(|| (0..self.shelf.plugins.len()).find(has)) {
                self.only.clear();
                (self.open, self.offering, self.finding) = (Some(at), None, None);
                self.filter.take();
            }
        }
        if line.as_ref().is_err_and(|why| why.contains(CHANGED_SINCE)) {
            self.offering.iter_mut().for_each(|offering| offering.is_old = true);
            self.updating.iter_mut().for_each(|updating| updating.is_old = true);
        }
        if let (Err(_), Some(finding), Some(host)) = (&line, &mut self.finding, &self.host) {
            finding.again(host.as_ref(), &self.shelf);
        }
        self.said = Some((line, Pause::default()));
        if self.open.is_none() && self.finding.is_none() {
            self.home();
        }
    }
}

impl Interactive for PluginScreen {
    type Out = ();

    fn key(&mut self, k: &KeyEvent) -> Step<()> {
        self.was_too_soon = false;
        if k.code == KeyCode::Char('c') && ctrl(k) {
            return match () {
                () if self.asked.as_ref().is_some_and(Job::stop) => Step::Stay,
                () if self.asked.is_none() && self.is_looking() => self.back(),
                () => Step::Done(()),
            };
        }
        if k.code == KeyCode::Esc {
            return self.back();
        }
        if self.offering.is_some() {
            self.offering_key(k);
        } else if self.deleting.is_some() {
            self.deleting_key(k);
        } else if self.updating.is_some() {
            self.updating_key(k);
        } else if self.switching.is_some() {
            self.switching_key(k);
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
        if self.offering.is_some() || self.deleting.is_some() || self.updating.is_some() || self.switching.is_some() {
        } else if let Some(finding) = &mut self.finding {
            finding.typed(&text);
        } else if self.open.is_none() {
            self.filter.insert_str(&text);
            self.home();
        }
    }

    fn waiting(&self) -> bool {
        self.asked.is_some() || self.updating.as_ref().is_some_and(Updating::waiting) || self.offering.as_ref().is_some_and(Offering::waiting) || self.finding.as_ref().is_some_and(Finding::waiting)
    }

    fn poll(&mut self) {
        if let Some(answer) = Job::take(&mut self.asked) {
            self.settle(answer);
        }
        if let Some(offering) = &mut self.offering {
            offering.poll(&self.shelf, &self.only);
        }
        if let Some(updating) = &mut self.updating {
            updating.poll(&self.only);
        }
        if let Some(next) = self.finding.as_mut().and_then(Finding::poll) {
            self.next(next);
        }
    }

    fn draw(&self, width: usize, height: usize, lk: &Look) -> Drawn {
        draw::draw(self, width, height, lk)
    }
}
