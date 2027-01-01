//! How the pages of `/plugins` look.

use kael_shared::domain::kbd::cap;
use std::borrow::Cow;

use kael_approval::domain::visible_text::visible;
use kael_backend::infrastructure::mcp_list::{Place, Provider};
use kael_backend::infrastructure::mcp_new_server::{entry_without_keys, text_without_keys, without_keys};
use kael_backend::infrastructure::plugin_add::{ADDS_TO, FROM_MARKETPLACES, KAELS};
use kael_backend::infrastructure::plugin_list::{Files, For, Held, Listed, Parts as Holds, State, Waits, Why};

use serde_json::Value;

use super::adding::in_words;
use super::reader::Reader;
use super::{in_the_shell, stands, Answer, AtWork, Job, PluginScreen, Shelf};
use crate::render::look::{caps, dashed, key_rows, keys, marker, menu_top, section, Look, Role};
use crate::render::text::plural;
use crate::render::width::pad_to_width;
use crate::render::{clean, display_width, truncate_to_width};
use crate::views::interactive::{Drawn, ListCursor};
use crate::views::project_servers::runs;
use crate::views::page::{about, field, room, wrapped, Parts};

/// What a row has besides the name and the AIs: the cursor, the gaps and the widest state.
const BESIDES: usize = 20;
/// The widest a name's column is where the AIs' columns would not fit otherwise.
const NAME: usize = 20;
/// Words that people know from the providers' own plugin commands, for what Kael doesn't do.
const CHANGES: [&str; 2] = ["marketplace", "validate"];
/// The most rows of notes that stay on the screen.
const NOTES: usize = 4;
/// The height from which the list has room for what a plugin is, and for the selected one.
pub(super) const ROOMY: usize = 16;
/// The column of an AI's name, or of a kind of part, on a plugin's page.
const WHO: usize = 13;
/// The width under which nothing stands beside that column.
const NARROW: usize = 50;

pub(super) fn draw(screen: &PluginScreen, width: usize, height: usize, lk: &Look) -> Drawn {
    let (width, height) = room(width, height);
    let said = || said(screen, width, lk);
    let at_work = screen.asked.as_ref().map(Job::at_work);
    if let Some(offering) = &screen.offering {
        return offering.draw(&screen.shelf, said(), at_work, (width, height), lk).drawn(width, height).0;
    }
    if let Some((deleting, plugin)) = screen.deleting.as_ref().zip(screen.opened()) {
        return deleting.draw((&screen.shelf, plugin), said(), at_work, (width, height), lk).drawn(width, height).0;
    }
    if let Some(updating) = &screen.updating {
        return updating.draw(&screen.shelf, said(), at_work, (width, height), lk).drawn(width, height).0;
    }
    if let Some((switching, plugin)) = screen.switching.as_ref().zip(screen.opened()) {
        return switching.draw((&screen.shelf, plugin), said(), at_work, (width, height), lk).drawn(width, height).0;
    }
    if let Some(finding) = &screen.finding {
        return finding.draw(&screen.shelf, screen.host.as_ref().and_then(|host| host.closed()), width, height, lk).drawn(width, height).0;
    }
    let parts = match screen.open.and_then(|at| screen.shelf.plugins.get(at)) {
        Some(plugin) => opened(screen, plugin, width, height, lk),
        None => list(screen, width, height, lk),
    };
    parts.drawn(width, height).0
}

/// The keys of a page that is read, in as many rows as they take when all of them do something, so
/// that the text over them stays where it is.
pub(super) struct Keys<'a> {
    hints: Vec<(&'a str, &'a str)>,
    pub rows: usize,
}

impl<'a> Keys<'a> {
    /// The way out goes last: it always shows.
    pub fn new(hints: impl IntoIterator<Item = Option<(&'a str, &'a str)>>, width: usize, lk: &Look) -> Self {
        let hints: Vec<_> = hints.into_iter().flatten().collect();
        Self { rows: key_rows(&hints, width, lk).len(), hints }
    }

    /// Those that do something now: `y` only once the page is read, and nothing but a stop while
    /// something is `at_work`.
    pub fn shown(self, at_work: Option<AtWork>, is_read: bool, is_cut: bool, width: usize, lk: &Look) -> Vec<String> {
        let does = |key: &str| match key {
            "y" => is_read,
            cap::UP_DOWN => is_cut,
            _ => true,
        };
        let hints: Vec<_> = match at_work {
            Some(AtWork::CanStop) => vec![(cap::CTRL_C, "stop")],
            Some(_) => Vec::new(),
            None => self.hints.into_iter().filter(|(key, _)| does(key)).collect(),
        };
        let mut rows = key_rows(&hints, width, lk);
        rows.resize(self.rows.max(rows.len()), String::new());
        rows
    }
}

/// A line of the list: what a group of plugins has in common, or the plugin at this index.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Line {
    Group(&'static str),
    Plugin(usize),
}

fn group(place: Place) -> &'static str {
    match place {
        Place::Project => "this project",
        Place::Kael => "installed in Kael",
        _ => "all my projects",
    }
}

fn lines(shelf: &Shelf, shown: &[usize]) -> Vec<Line> {
    let mut lines = Vec::new();
    for at in shown {
        let group = Line::Group(group(shelf.plugins[*at].place));
        if !lines.contains(&group) {
            lines.push(group);
        }
        lines.push(Line::Plugin(*at));
    }
    lines
}

/// `3 plugins · 1 needs you`.
fn summary(shelf: &Shelf) -> String {
    let needs = shelf.plugins.iter().filter(|plugin| plugin.needs_you()).count();
    let mut parts = vec![plural(shelf.plugins.len(), "plugin", "plugins")];
    if needs > 0 {
        parts.push(format!("{needs} need{} you", if needs == 1 { "s" } else { "" }));
    }
    parts.join(" · ")
}

/// The notes in full, or what `most` rows hold of them.
fn notes(shelf: &Shelf, most: usize, width: usize, lk: &Look) -> Vec<String> {
    let mut rows: Vec<String> = shelf.notes.iter().flat_map(|note| wrapped(&visible(note), width, |l| lk.decide(l))).collect();
    if rows.len() > most {
        rows.truncate(most.saturating_sub(1));
        rows.push(lk.decide(&format!("… {} in all", plural(shelf.notes.len(), "note", "notes"))));
    }
    rows
}

/// The notes on what the list couldn't read, for a page that names the AIs that have a plugin.
pub(super) fn unread(shelf: &Shelf, width: usize, lk: &Look) -> Vec<String> {
    shelf.unread().flat_map(|note| wrapped(&visible(&format!("{note}.")), width, |l| lk.decide(l))).collect()
}

/// What stands where the list would, when it is empty.
fn nothing(shelf: &Shelf, typed: &str, width: usize, lk: &Look) -> Vec<String> {
    let text = if shelf.plugins.is_empty() {
        "You have no plugins yet. One that you add here, or in Claude Code, Codex, Antigravity or Grok, shows up here.".to_string()
    } else if typed.split(' ').next().is_some_and(|word| CHANGES.contains(&word)) {
        "Kael adds, updates and deletes plugins. For their marketplaces, use the AI's own CLI.".to_string()
    } else {
        format!("No plugin matches “{typed}”.")
    };
    wrapped(&text, width.saturating_sub(2), |l| format!("  {}", lk.faint(l)))
}

/// How the rows are laid out: the width of the names, and whether every AI has a column.
struct Table<'a> {
    shelf: &'a Shelf,
    name: usize,
    columns: bool,
}

impl<'a> Table<'a> {
    fn new(shelf: &'a Shelf, width: usize) -> Self {
        let widest = shelf.plugins.iter().map(|plugin| display_width(&title(shelf, plugin))).max().unwrap_or(0);
        let heads: usize = shelf.providers.iter().map(|provider| provider.name().len() + 2).sum();
        let columns = !shelf.providers.is_empty() && width >= heads + BESIDES + widest.min(NAME);
        let free = width.saturating_sub(BESIDES + if columns { heads } else { 5 });
        Self { shelf, name: widest.min(free.max(8)), columns }
    }

    /// The names of the AIs over their columns.
    fn heads(&self, lk: &Look) -> Option<String> {
        let names: Vec<&str> = self.shelf.providers.iter().map(|provider| provider.name()).collect();
        self.columns.then(|| lk.faint(&format!("{}{}", " ".repeat(self.name + 4), names.join("  "))))
    }

    /// `▸ demo      ●       ◌         –        ●    needs your yes`
    fn row(&self, plugin: &Listed, selected: bool, lk: &Look) -> String {
        let name = pad_to_width(&truncate_to_width(&title(self.shelf, plugin), self.name), self.name);
        let (word, role) = stands(plugin);
        let tone = if role == Role::Ink && !selected { Role::Secondary } else { role };
        let head = format!("{}{}", lk.ink(marker(selected)), if selected { lk.strong(&name) } else { lk.secondary(&name) });
        let marks: Vec<String> = if self.columns { self.shelf.providers.iter().map(|provider| column(plugin, *provider, selected, lk)).collect() } else { vec![most(plugin, tone, lk)] };
        [vec![head], marks, vec![format!("  {}", lk.paint(tone, word))]].concat().join("  ")
    }

    fn line(&self, line: &Line, selected: bool, lk: &Look) -> String {
        match line {
            Line::Group(group) => lk.faint(&caps(group)),
            Line::Plugin(at) => self.row(&self.shelf.plugins[*at], selected, lk),
        }
    }
}

/// The name of a plugin, with its marketplace where another one has the same name.
pub(super) fn title(shelf: &Shelf, plugin: &Listed) -> String {
    let is_one_of_two = shelf.plugins.iter().filter(|other| other.name == plugin.name && other.place == plugin.place).nth(1).is_some();
    let from = plugin.held.iter().find_map(|held| held.from.as_deref()).filter(|_| is_one_of_two);
    visible(&from.map_or_else(|| plugin.name.clone(), |market| format!("{}@{market}", plugin.name)))
}

/// The mark of a copy, and its tone.
fn mark(held: &Held) -> (&'static str, Role) {
    match &held.state {
        State::On | State::Installed if held.without.is_empty() => ("●", Role::Ink),
        State::On | State::Installed => ("◐", Role::Ink),
        State::NeedsYes(_) => ("◌", Role::Decide),
        State::Off | State::Unused(_) => ("○", Role::Faint),
        State::Broken(_) => ("✗", Role::Alert),
    }
}

/// The one mark of a plugin where the AIs have no column: that of the copy that its word is for.
fn most(plugin: &Listed, tone: Role, lk: &Look) -> String {
    let its = plugin.held.iter().find(|held| word(&held.state) == stands(plugin).0);
    lk.paint(tone, its.map_or("●", |held| mark(held).0))
}

fn word(state: &State) -> &'static str {
    match state {
        State::On => "on",
        State::Installed => "installed",
        State::Off => "off",
        State::Unused(_) => "not used",
        State::NeedsYes(_) => "needs your yes",
        State::Broken(_) => "doesn't work",
    }
}

/// The selected plugin at a glance: what it is for, and how each AI has it.
fn glance(plugin: &Listed, width: usize, lk: &Look) -> Vec<String> {
    let mut seen: Vec<(String, Vec<&str>)> = Vec::new();
    for held in &plugin.held {
        let half = if mark(held).0 == "◐" { " without a part of it" } else { "" };
        let how = format!("{}{half}", word(&held.state));
        match seen.iter_mut().find(|(known, _)| *known == how) {
            Some((_, names)) => names.push(held.provider.name()),
            None => seen.push((how, vec![held.provider.name()])),
        }
    }
    let how = if plugin.place == Place::Kael { "works with every AI".into() } else { seen.iter().map(|(word, names)| format!("{word}: {}", names.join(", "))).collect::<Vec<_>>().join(" · ") };
    let about = visible(&plugin.description);
    vec![dashed(width, lk), lk.ink(&truncate_to_width(if about.is_empty() { "It has no description." } else { &about }, width)), lk.secondary(&truncate_to_width(&how, width))]
}

/// An AI's mark in the middle of its column. A pack of Kael's own works with every AI.
fn column(plugin: &Listed, provider: Provider, selected: bool, lk: &Look) -> String {
    let width = provider.name().len();
    let before = width.saturating_sub(1) / 2;
    let (mark, role) = match plugin.by(provider) {
        Some(held) => mark(held),
        None if plugin.place == Place::Kael => ("●", Role::Ink),
        None => ("–", Role::Faint),
    };
    let role = if role == Role::Ink && !selected { Role::Secondary } else { role };
    format!("{}{}{}", " ".repeat(before), lk.paint(role, mark), " ".repeat(width - before - 1))
}

fn list(screen: &PluginScreen, width: usize, height: usize, lk: &Look) -> Parts {
    let shelf = &screen.shelf;
    let shown = screen.visible();
    let mut head = vec![menu_top("plugins", &summary(shelf), width, lk)];
    if height >= ROOMY {
        head.extend(wrapped("A plugin adds skills, commands, agents, MCP servers and hooks to an AI.", width, |l| lk.secondary(l)));
        head.push(String::new());
    }
    let (line, col) = field(&screen.filter, "find a plugin", false, width, lk);
    let in_head = Some((head.len(), col));
    head.extend(line);
    let doors = screen.doors();
    let on_a_door = screen.cursor.selected < doors;
    if doors > 0 {
        let typed = clean(screen.filter.text().trim());
        let what = if typed.is_empty() { "+ Add a plugin".to_string() } else { format!("+ Look for “{typed}” to add") };
        let what = format!("{}{}", marker(on_a_door), truncate_to_width(&what, width.saturating_sub(2)));
        head.push(if on_a_door { lk.strong(&what) } else { lk.ink(&what) });
    }
    let mut foot: Vec<String> = if shelf.notes.is_empty() { Vec::new() } else { std::iter::once(String::new()).chain(notes(shelf, if height < ROOMY { 1 } else { NOTES }, width, lk)).collect() };
    foot.extend(said(screen, width, lk).all());
    let typed = clean(screen.filter.text().trim());
    let esc = if typed.is_empty() { "close" } else { "clear" };
    if shown.is_empty() {
        let hints = [on_a_door.then_some((cap::ENTER, "add")), Some((cap::ESC, esc))];
        return Parts { head, body: nothing(shelf, &typed, width, lk), foot, keys: vec![keys(&hints.into_iter().flatten().collect::<Vec<_>>(), width, lk)], in_head, ..Parts::default() };
    }
    let table = Table::new(shelf, width);
    head.extend(table.heads(lk));
    let lines = lines(shelf, &shown);
    let row = screen.cursor.selected.saturating_sub(doors).min(shown.len() - 1);
    let at = shown[row];
    if height >= ROOMY && !on_a_door {
        foot.splice(0..0, glance(&shelf.plugins[at], width, lk));
    }
    let selected = lines.iter().position(|line| *line == Line::Plugin(at)).unwrap_or(0);
    let room = height.saturating_sub(head.len() + foot.len() + 2).max(1);
    let cut = lines.len() > room;
    let mut body: Vec<String> = ListCursor::at(selected).window(lines.len(), if cut { (room - 1).max(1) } else { room }).map(|at| table.line(&lines[at], at == selected && !on_a_door, lk)).collect();
    if cut {
        body.push(lk.faint(&format!("  {} of {}", row + 1, shown.len())));
    }
    Parts { head, body, foot, keys: vec![keys(&[(cap::UP_DOWN, "move"), (cap::ENTER, if on_a_door { "add" } else { "open" }), (cap::ESC, esc)], width, lk)], in_head, ..Parts::default() }
}

pub(super) fn typed_there(shelf: &Shelf, text: &str) -> String {
    if shelf.is_in_shell { in_the_shell(text) } else { text.into() }
}

/// The list as text.
pub(super) fn sheet(shelf: &Shelf, shown: &[usize], typed: &str, width: usize, lk: &Look) -> Vec<String> {
    let hint = |text: &str| wrapped(&typed_there(shelf, text), width, |l| lk.faint(l));
    let mut rows = vec![menu_top("plugins", &summary(shelf), width, lk)];
    if shown.is_empty() {
        rows.extend(nothing(shelf, &clean(typed), width, lk));
        rows.extend(hint("/plugins add <words> finds one"));
    } else {
        let table = Table::new(shelf, width);
        rows.extend(table.heads(lk));
        rows.extend(lines(shelf, shown).iter().map(|line| table.line(line, false, lk)));
        rows.extend(hint("/plugins <name> says more of one · /plugins add <words> finds more"));
        if shown.iter().map(|at| &shelf.plugins[*at]).any(|plugin| plugin.needs_you() && !plugin.takes_a_yes().is_empty()) {
            rows.extend(hint("To say yes to one that waits: /plugins approve <name>"));
        }
    }
    rows.extend(notes(shelf, usize::MAX, width, lk));
    rows.iter().map(|row| truncate_to_width(row, width)).collect()
}

fn opened(screen: &PluginScreen, plugin: &Listed, width: usize, height: usize, lk: &Look) -> Parts {
    let (head, what) = card_head(plugin, width, lk);
    let mut head = vec![head];
    if height >= ROOMY {
        head.extend(what);
    }
    let said = said(screen, width, lk);
    let names: Vec<&str> = plugin.takes_a_yes().iter().map(|held| held.provider.name()).collect();
    let is_narrow = width < NARROW;
    let yes = if is_narrow { "say yes".to_string() } else { format!("say yes: {}", names.join(", ")) };
    let others = screen.can_go_to().map(|(_, to)| if is_narrow { "add".to_string() } else { format!("add to {}", to.into_iter().map(Provider::name).collect::<Vec<_>>().join(", ")) });
    let hints = [
        screen.takes(Answer::Yes).then_some(("y", yes.as_str())),
        screen.takes(Answer::TakeBack).then_some(("n", if is_narrow { "take it back" } else { "take back your yes" })),
        others.as_ref().map(|others| ("a", others.as_str())),
        screen.can_update().then_some(("u", "update")),
        screen.can_switch().then_some(("o", "on or off")),
        screen.can_delete().then_some(("d", "delete")),
        Some((cap::UP_DOWN, "scroll")),
        Some((cap::ESC, "back")),
    ];
    let keys = Keys::new(hints, width, lk);
    let (room, said) = said.beside(height.saturating_sub(head.len() + 2 + keys.rows), &screen.reader);
    let shown = screen.reader.shown(|| card(&screen.shelf, plugin, true, width, lk), width, room, screen.takes(Answer::Yes).then_some("say yes"), lk);
    let keys = keys.shown(screen.asked.as_ref().map(Job::at_work), screen.reader.is_read(), shown.is_cut, width, lk);
    Parts { head, body: shown.body, foot: std::iter::once(shown.under).chain(said).collect(), keys, ..Parts::default() }
}

/// What stands under the text of a page.
#[derive(Default)]
pub(super) struct Told {
    /// What came of the person's answer.
    came: Vec<String>,
    /// What there is to know of the last key.
    now: Vec<String>,
}

impl Told {
    fn all(self) -> Vec<String> {
        [self.came, self.now].concat()
    }

    /// The rows for the text and the ones under it, of those that are `free`. Where what came leaves the text
    /// too few, it goes once the person scrolls.
    pub fn beside(self, free: usize, reader: &Reader) -> (usize, Vec<String>) {
        const LEAST: usize = 3;
        let has_room = free >= self.came.len() + self.now.len() + LEAST;
        let rows = if has_room || !reader.has_moved.get() { self.all() } else { self.now };
        (free.saturating_sub(rows.len()), rows)
    }
}

/// What came of the person's answer, and what goes on now.
fn said(screen: &PluginScreen, width: usize, lk: &Look) -> Told {
    let what = match screen.asked.as_ref().map(Job::at_work) {
        None => "",
        Some(AtWork::GoesOn) => "One moment…",
        Some(AtWork::CanStop) => "One moment, the AI's own command is at work…",
        Some(AtWork::Stopping) => "Stopping…",
    };
    if !what.is_empty() {
        return Told { now: wrapped(what, width, |l| lk.faint(l)), ..Told::default() };
    }
    let came = match &screen.said {
        Some((Ok(line), _)) => wrapped(&visible(&format!("✓ {line}")), width, |l| lk.ink(l)),
        Some((Err(why), _)) => wrapped(&visible(&format!("✗ {why}")), width, |l| lk.alert(l)),
        None => Vec::new(),
    };
    let now = if screen.was_too_soon { wrapped("That y came too soon after the page to count. Press it again.", width, |l| lk.decide(l)) } else { Vec::new() };
    Told { came, now }
}

/// The page of a plugin as text.
pub(super) fn page(shelf: &Shelf, plugin: &Listed, width: usize, lk: &Look) -> Vec<String> {
    let (head, what) = card_head(plugin, width, lk);
    let mut rows = [vec![head], what, card(shelf, plugin, false, width, lk)].concat();
    let commands = [(!plugin.takes_a_yes().is_empty(), "To say yes", "approve"), (!plugin.given().is_empty(), "To take back your yes", "forget")];
    let commands = commands.into_iter().filter(|(can, ..)| *can).map(|(_, what, word)| typed_there(shelf, &format!("{what}: /plugins {word} {}", visible(&plugin.name))));
    rows.extend(commands.flat_map(|line| wrapped(&line, width, |l| lk.decide(l))));
    rows
}

/// The title of a plugin's page, and what the plugin is for.
fn card_head(plugin: &Listed, width: usize, lk: &Look) -> (String, Vec<String>) {
    let mut what = if plugin.description.trim().is_empty() { Vec::new() } else { about(&plugin.description, width, lk) };
    what.push(String::new());
    (menu_top(&visible(&plugin.name), group(plugin.place), width, lk), what)
}

/// The page of a plugin under its name: each AI, then what the plugin brings. `on_screen`: not as text, where
/// there is only what can be typed.
fn card(shelf: &Shelf, plugin: &Listed, on_screen: bool, width: usize, lk: &Look) -> Vec<String> {
    let mut rows = Vec::new();
    if let Some(pack) = &plugin.pack {
        rows.extend(wrapped(&format!("{} · works with every AI, because Kael reads it itself", version(&pack.version)), width, |l| lk.ink(l)));
        if !pack.changed.is_empty() {
            rows.extend(wrapped(&format!("✗ changed since you installed it: {}", visible(&pack.changed.join(", "))), width, |l| lk.alert(l)));
            rows.extend(wrapped(&format!("If that wasn't you, take it out: kael ext remove {}", visible(&plugin.name)), width, |l| lk.secondary(l)));
        }
    } else {
        let elsewhere = shelf.called_otherwise(plugin);
        for provider in Provider::ALL.into_iter().filter(|provider| shelf.providers.contains(provider) || plugin.by(*provider).is_some()) {
            let name = elsewhere.iter().find(|(there, _)| *there == provider).map(|(_, name)| *name);
            rows.extend(stand(provider, plugin.by(provider).ok_or(name), shelf.places.get(&plugin.name), width, lk));
        }
        rows.extend(notes(shelf, NOTES, width, lk));
        let is_own = |provider: &Provider| plugin.by(*provider).is_some_and(|held| !held.through_claude);
        let missing: Vec<&str> = ADDS_TO.iter().filter(|provider| shelf.providers.contains(provider) && plugin.by(**provider).is_none() && !elsewhere.iter().any(|(there, _)| there == *provider)).map(|provider| provider.name()).collect();
        if plugin.place == Place::Everywhere && !missing.is_empty() && !FROM_MARKETPLACES.iter().any(is_own) && Provider::ALL.iter().any(is_own) {
            let how = if on_screen { ", look for it under + Add a plugin".to_string() } else { typed_there(shelf, &format!(": /plugins add {}", visible(&plugin.name))) };
            rows.extend(wrapped(&format!("To add it to {} too{how}", in_words(&missing)), width, |l| lk.faint(l)));
        }
    }
    let copies = copies(plugin);
    for (names, holds, in_full) in &copies {
        rows.push(String::new());
        rows.push(section("what it brings", &if copies.len() > 1 { names.join(", ") } else { String::new() }, width, lk));
        rows.extend(brings(holds, *in_full, width, lk));
    }
    if !plugin.takes_a_yes().is_empty() {
        rows.push(String::new());
        rows.extend(wrapped("A yes is for all that is in the plugin's folder now, also the files that you don't see here. When one of them changes, the plugin is off again until your next yes. What it fetches or starts from elsewhere, Kael can't tell.", width, |l| lk.secondary(l)));
    }
    let mut folders: Vec<String> = files(plugin).map(|(_, files)| files.folder.display().to_string()).collect();
    folders.sort();
    folders.dedup();
    if !folders.is_empty() {
        rows.push(String::new());
        rows.push(section(if folders.len() == 1 { "folder" } else { "folders" }, "", width, lk));
        rows.extend(folders.iter().flat_map(|folder| wrapped(&visible(folder), width, |l| lk.faint(l))));
    }
    rows
}

fn files(plugin: &Listed) -> impl Iterator<Item = (&'static str, &Files)> {
    let held = plugin.held.iter().filter_map(|held| Some((held.provider.name(), held.files.as_ref()?)));
    held.chain(plugin.pack.iter().map(|pack| ("every AI", &pack.files)))
}

/// Whether nothing of a copy may be hidden, also what looks like a key: somebody else wrote it,
/// and it waits for a yes or can have one. What comes from a folder of this computer can be the person's own.
fn is_in_full(held: &Held, place: Place) -> bool {
    (place == Place::Project || held.from.is_some()) && !held.is_from_here && (matches!(held.state, State::NeedsYes(_)) || held.can_have_a_yes())
}

/// What the copies of a plugin hold, once for all that hold the same, whose they are, and whether
/// they are shown in full: a yes for one of them is for all of it. What Claude Code never runs isn't told
/// there, so it makes no other copy.
fn copies(plugin: &Listed) -> Vec<(Vec<&'static str>, &Holds, bool)> {
    let is_full = |name: &str| plugin.held.iter().any(|held| held.provider.name() == name && is_in_full(held, plugin.place));
    let in_full: Vec<&Holds> = files(plugin).filter(|(name, _)| is_full(name)).map(|(_, files)| &files.parts).collect();
    let mut copies: Vec<(Vec<&'static str>, &Holds, bool)> = Vec::new();
    for (name, Files { parts, .. }) in files(plugin) {
        let full = in_full.iter().any(|holds| holds.is_but_for_marks(parts));
        match copies.iter_mut().find(|(_, holds, _)| *holds == parts || full && holds.is_but_for_marks(parts)) {
            Some((names, ..)) => names.push(name),
            None => copies.push((vec![name], parts, full)),
        }
    }
    copies
}

fn version(version: &str) -> Cow<'_, str> {
    if version.is_empty() { "no version".into() } else { visible(version).into() }
}

/// `● claude       on · 1.2.0 from official`, and under it why it waits and what is left out.
/// Where the AI doesn't have it under this name, `held` is the one that it has it under. `place`: where one
/// that the person added in Kael came from.
fn stand(provider: Provider, held: Result<&Held, Option<&str>>, place: Option<&String>, width: usize, lk: &Look) -> Vec<String> {
    let who = pad_to_width(provider.name(), WHO);
    let held = match held {
        Ok(held) => held,
        Err(None) => return vec![lk.faint(&format!("– {who}doesn't have it"))],
        Err(Some(name)) => return wrapped(&format!("– {who}has it under the name {}", visible(name)), width, |l| lk.faint(l)),
    };
    let (mark, role) = mark(held);
    let why = match (&held.state, held.waits.as_ref()) {
        (State::NeedsYes(why) | State::Broken(why) | State::Unused(why), _) => Some(why.as_str()),
        (State::Off, Some(Waits { why: Why::Changed | Why::Python, .. })) => Some("something in it changed since your yes, so it is off again"),
        (State::Off, Some(Waits { why: Why::Unasked, .. })) => Some("it came or changed without your yes, so it stays off"),
        (State::Off, Some(Waits { why: Why::Unclear, .. })) => Some("Kael can't read all of it, so it stays off"),
        (State::Off, Some(Waits { why: Why::Away, .. })) => Some("its files aren't here, so it stays off"),
        (State::Off, Some(_)) => Some("this project turns it on, but it is off for you. It stays off unless you say yes"),
        (_, Some(Waits { why: Why::Unheld, yes: Some(_), .. })) => Some("Antigravity runs it in this project without asking, and Kael can't hold it back. Your yes only stops Kael from telling you"),
        (_, Some(Waits { why: Why::Unheld, .. })) => Some("Antigravity runs it in this project without asking. Kael can't hold it back, and can't read all of it"),
        _ if held.given.as_ref().is_some_and(|yes| yes.given_for == For::ThisProject) => Some("you said yes to it for this project"),
        (State::Installed, _) => Some("Kael can't see whether it is on"),
        _ => None,
    };
    let from = match &held.from {
        _ if held.through_claude => " · uses Claude Code's".to_string(),
        Some(market) => format!(" · from {}", visible(place.filter(|_| market == KAELS).unwrap_or(market))),
        None => String::new(),
    };
    let version = if held.version.is_empty() { String::new() } else { format!(" · {}", visible(&held.version)) };
    let is_narrow = width < NARROW;
    let indent = " ".repeat(if is_narrow { 2 } else { WHO + 2 });
    let room = width.saturating_sub(indent.len());
    let word = word(&held.state);
    let details = wrapped(&format!("{word}{version}{from}"), room, str::to_string);
    let first = details.first().and_then(|row| row.strip_prefix(word)).unwrap_or_default();
    let (name, stands) = (format!("{} {}", lk.paint(role, mark), lk.ink(if is_narrow { who.trim_end() } else { &who })), format!("{}{}", lk.paint(role, word), lk.secondary(first)));
    let mut rows = if is_narrow { vec![name, format!("{indent}{stands}")] } else { vec![format!("{name}{stands}")] };
    rows.extend(details.iter().skip(1).map(|row| format!("{indent}{}", lk.secondary(row))));
    let left = format!("{} leaves out: {}", caps_first(provider.name()), held.without.join(", "));
    let under = why.map(caps_first).into_iter().chain((!held.without.is_empty()).then_some(left));
    rows.extend(under.flat_map(|text| wrapped(&text, room, |l| format!("{indent}{}", lk.secondary(l)))));
    rows
}

pub(super) fn caps_first(text: &str) -> String {
    let mut letters = text.chars();
    letters.next().map(|first| first.to_uppercase().chain(letters).collect()).unwrap_or_default()
}

/// What an entry says of itself that changes nothing of what it runs.
const UNSAID: [&str; 6] = ["type = \"command\"", "type = \"stdio\"", "type = \"http\"", "type = \"sse\"", "timeout = ", "statusMessage = "];

/// [`runs`] of a hook, whose command is a line for a shell.
fn hook_runs(entry: &Value) -> Vec<(&'static str, String)> {
    let mut lines = runs(entry);
    if let (Some(command), None, Some(first)) = (entry["command"].as_str(), entry.get("args"), lines.first_mut()) {
        first.1 = command.into();
    }
    lines
}

/// A kind of program in the width of a page's first column.
fn short(kind: &str) -> &str {
    match kind {
        "language servers" => "languages",
        "programs for the shell" => "programs",
        "code in Claude" => "code",
        "also says" => "also",
        "tools allowed without asking" => "allows",
        _ => kind,
    }
}

/// The lines of a server or a hook with every key hidden: a plugin that the person wrote has their
/// own in it, as in `/mcp`.
fn without_its_keys(entry: &Value, lines: fn(&Value) -> Vec<(&'static str, String)>) -> Vec<(&'static str, String)> {
    let args: Option<Vec<&str>> = entry["args"].as_array().and_then(|args| args.iter().map(Value::as_str).collect());
    let words: Option<Vec<&str>> = entry["command"].as_str().zip(args).map(|(command, args)| [vec![command], args].concat());
    let shown = |(what, text): (&'static str, String)| {
        let shown = match &words {
            Some(words) if what == "runs" => Some(without_keys(words)).filter(|shown| *shown != words.join(" ")),
            _ if what == "with" => None,
            _ => Some(text_without_keys(&text)).filter(|shown| !shown.split_whitespace().eq(text.split_whitespace())),
        };
        (what, shown.unwrap_or(text))
    };
    lines(&entry_without_keys(entry)).into_iter().map(shown).collect()
}

/// All that a plugin holds, each skill, command, server and hook as a line of its own. Nothing is hidden.
pub(super) fn facts(holds: &Holds) -> Vec<String> {
    let line = |name: String, lines: Vec<(&'static str, String)>| format!("{name}: {}", lines.into_iter().filter(|(what, text)| *what != "and" || !UNSAID.iter().any(|start| text.starts_with(start))).map(|(what, text)| if matches!(what, "runs" | "and" | "holds") { text } else { format!("{what} {text}") }).collect::<Vec<_>>().join(" · "));
    let mut all: Vec<String> = [("skill", &holds.skills), ("command", &holds.commands), ("agent", &holds.agents)].into_iter().flat_map(|(kind, names)| names.iter().map(move |name| format!("{kind} {name}"))).collect();
    all.extend(holds.servers.iter().map(|server| line(format!("MCP server {}", server.name), runs(&server.entry))));
    all.extend(holds.hooks.iter().map(|hook| line(format!("hook {}{}", hook.event, if hook.matcher.is_empty() { String::new() } else { format!(" ({})", hook.matcher) }), hook_runs(&hook.entry))));
    all.extend(holds.programs.iter().map(|program| line(format!("{} {}", short(program.kind), program.name), hook_runs(&program.entry))));
    all.extend(holds.unread.iter().map(|what| format!("something in {what} that Kael can't read")));
    all
}

/// What a plugin holds, a kind to a row, with all that its servers and hooks run. Keys are hidden,
/// unless it is shown `in_full`. Where the person says yes to it, it doesn't say what never runs: a yes is
/// for that too.
pub(super) fn brings(holds: &Holds, in_full: bool, width: usize, lk: &Look) -> Vec<String> {
    let lines = |entry: &Value, runs: fn(&Value) -> Vec<(&'static str, String)>| if in_full { runs(entry) } else { without_its_keys(entry, runs) };
    let mut rows = Vec::new();
    let mut put = |kind: &str, text: &str| {
        if width < NARROW {
            rows.extend((!kind.is_empty()).then(|| lk.faint(kind)));
            rows.extend(wrapped(&visible(text), width.saturating_sub(2), |l| format!("  {}", lk.ink(l))));
            return;
        }
        let texts = wrapped(&visible(text), width.saturating_sub(WHO), |l| lk.ink(l));
        rows.extend(texts.iter().enumerate().map(|(i, text)| format!("{}{text}", if i == 0 { lk.faint(&pad_to_width(kind, WHO)) } else { " ".repeat(WHO) })));
    };
    for (kind, names) in [("skills", &holds.skills), ("commands", &holds.commands), ("agents", &holds.agents), ("recipes", &holds.recipes)] {
        if !names.is_empty() {
            put(kind, &names.join(", "));
        }
    }
    let noted = |name: String, never_runs: bool| if never_runs && !in_full { format!("{name} (Claude Code doesn't run this)") } else { name };
    let servers = holds.servers.iter().map(|server| (noted(server.name.clone(), server.never_runs), lines(&server.entry, runs)));
    let hooks = holds.hooks.iter().map(|hook| (noted(if hook.matcher.is_empty() { hook.event.clone() } else { format!("{} ({})", hook.event, hook.matcher) }, hook.never_runs), lines(&hook.entry, hook_runs)));
    for (kind, all) in [("MCP servers", servers.collect::<Vec<_>>()), ("hooks", hooks.collect())] {
        for (i, (name, lines)) in all.into_iter().enumerate() {
            let mut lines = lines.into_iter().filter(|(what, text)| *what != "and" || !UNSAID.iter().any(|start| text.starts_with(start))).map(|(what, text)| if matches!(what, "runs" | "and") { text } else { format!("{what} {text}") });
            put(if i == 0 { kind } else { "" }, &format!("{name}: {}", lines.next().unwrap_or_default()));
            lines.for_each(|line| put("", &format!("  {line}")));
        }
    }
    let mut kind = "";
    for program in &holds.programs {
        let lines: Vec<String> = lines(&program.entry, hook_runs).into_iter().filter(|(what, text)| *what != "and" || !text.starts_with("name = ")).map(|(what, text)| if matches!(what, "runs" | "and" | "holds") { text } else { format!("{what} {text}") }).collect();
        put(if kind == program.kind { "" } else { short(program.kind) }, &format!("{}: {}", program.name, lines.first().map_or("", String::as_str)));
        lines.iter().skip(1).for_each(|line| put("", &format!("  {line}")));
        kind = program.kind;
    }
    let others: Vec<&str> = holds.others.iter().map(|other| other.kind).filter(|kind| holds.programs.iter().all(|program| program.kind != *kind)).collect();
    if !others.is_empty() {
        put("also", &others.join(", "));
    }
    if !holds.unread.is_empty() {
        rows.extend(wrapped(&format!("✗ Kael can't read {}, so there may be more.", visible(&holds.unread.join(", "))), width, |l| lk.alert(l)));
    }
    if rows.is_empty() {
        rows.push(lk.faint("Kael found no skills, commands, agents, servers or hooks in it."));
    }
    rows
}
