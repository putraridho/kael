//! How the pages of `/plugins` look.

use std::borrow::Cow;

use kael_approval::domain::visible_text::visible;
use kael_backend::infrastructure::mcp_list::{Place, Provider};
use kael_backend::infrastructure::plugin_list::{Command, Held, Listed, Parts as Holds, State};

use super::{stands, PluginScreen, Shelf};
use crate::render::look::{caps, keys, marker, menu_top, section, Look, Role};
use crate::render::text::plural;
use crate::render::width::pad_to_width;
use crate::render::{clean, display_width, truncate_to_width};
use crate::views::interactive::{Drawn, ListCursor};
use crate::views::page::{self, about, field, wrapped, Parts};

/// What a row has besides the name and the AIs: the cursor, the gaps and the widest state.
const BESIDES: usize = 20;
/// The widest a name's column is where the AIs' columns would not fit otherwise.
const NAME: usize = 20;
/// The height from which the list has room for what a plugin is.
const ROOMY: usize = 16;
/// The column of an AI's name on a plugin's page.
const WHO: usize = 13;

pub(super) fn draw(screen: &PluginScreen, width: usize, height: usize, lk: &Look) -> Drawn {
    let (width, height) = page::room(width, height);
    let parts = match screen.open.and_then(|at| screen.shelf.plugins.get(at)) {
        Some(plugin) => opened(screen, plugin, width, height, lk),
        None => list(screen, width, height, lk),
    };
    parts.drawn(width, height).0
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
    let needs = shelf.plugins.iter().filter(|plugin| plugin.waiting().is_some()).count();
    let mut parts = vec![plural(shelf.plugins.len(), "plugin", "plugins")];
    if needs > 0 {
        parts.push(format!("{needs} need{} you", if needs == 1 { "s" } else { "" }));
    }
    parts.join(" · ")
}

fn notes(shelf: &Shelf, width: usize, lk: &Look) -> Vec<String> {
    shelf.notes.iter().flat_map(|note| wrapped(note, width, |l| lk.decide(l))).collect()
}

/// What stands where the list would, when it is empty.
fn nothing(shelf: &Shelf, typed: &str, width: usize, lk: &Look) -> Vec<String> {
    let text = if shelf.plugins.is_empty() {
        "You have no plugins yet. One that you install in Claude Code, Codex, Antigravity or Grok shows up here.".to_string()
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
        let widest = shelf.plugins.iter().map(|plugin| display_width(&visible(&plugin.name))).max().unwrap_or(0);
        let heads: usize = shelf.providers.iter().map(|provider| provider.name().len() + 2).sum();
        let columns = !shelf.providers.is_empty() && width >= heads + BESIDES + widest.min(NAME);
        let free = width.saturating_sub(BESIDES + if columns { heads } else { 0 });
        Self { shelf, name: widest.min(free.max(8)), columns }
    }

    /// The names of the AIs over their columns.
    fn heads(&self, lk: &Look) -> Option<String> {
        let names: Vec<&str> = self.shelf.providers.iter().map(|provider| provider.name()).collect();
        self.columns.then(|| lk.faint(&format!("{}{}", " ".repeat(self.name + 4), names.join("  "))))
    }

    /// `▸ demo      ●       ◌         –        ●    needs your yes`
    fn row(&self, plugin: &Listed, selected: bool, lk: &Look) -> String {
        let name = pad_to_width(&truncate_to_width(&visible(&plugin.name), self.name), self.name);
        let (word, role) = stands(plugin);
        let tone = if role == Role::Ink && !selected { Role::Secondary } else { role };
        let head = format!("{}{}", lk.ink(marker(selected)), if selected { lk.strong(&name) } else { lk.secondary(&name) });
        let marks: Vec<String> = self.shelf.providers.iter().filter(|_| self.columns).map(|provider| column(plugin, *provider, selected, lk)).collect();
        [vec![head], marks, vec![format!("  {}", lk.paint(tone, word))]].concat().join("  ")
    }

    fn line(&self, line: &Line, selected: bool, lk: &Look) -> String {
        match line {
            Line::Group(group) => lk.faint(&caps(group)),
            Line::Plugin(at) => self.row(&self.shelf.plugins[*at], selected, lk),
        }
    }
}

/// The mark of a copy, and its tone.
fn mark(held: &Held) -> (&'static str, Role) {
    match &held.state {
        State::On if held.without.is_empty() => ("●", Role::Ink),
        State::On => ("◐", Role::Ink),
        State::Installed => ("●", Role::Ink),
        State::NeedsYes(_) => ("◌", Role::Decide),
        State::Off => ("○", Role::Faint),
        State::Broken(_) => ("✗", Role::Alert),
    }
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
    let foot: Vec<String> = if shelf.notes.is_empty() { Vec::new() } else { std::iter::once(String::new()).chain(notes(shelf, width, lk)).collect() };
    let typed = clean(screen.filter.text().trim());
    let esc = if typed.is_empty() { "close" } else { "clear" };
    if shown.is_empty() {
        return Parts { head, body: nothing(shelf, &typed, width, lk), foot, keys: keys(&[("esc", esc)], width, lk), in_head, ..Parts::default() };
    }
    let table = Table::new(shelf, width);
    head.extend(table.heads(lk));
    let lines = lines(shelf, &shown);
    let selected = lines.iter().position(|line| *line == Line::Plugin(shown[screen.cursor.selected.min(shown.len() - 1)])).unwrap_or(0);
    let room = height.saturating_sub(head.len() + foot.len() + 2).max(1);
    let cut = lines.len() > room;
    let mut body: Vec<String> = ListCursor::at(selected).window(lines.len(), if cut { (room - 1).max(1) } else { room }).map(|at| table.line(&lines[at], at == selected, lk)).collect();
    if cut {
        body.push(lk.faint(&format!("  {} of {}", screen.cursor.selected + 1, shown.len())));
    }
    Parts { head, body, foot, keys: keys(&[("↑↓", "move"), ("⏎", "open"), ("esc", esc)], width, lk), in_head, ..Parts::default() }
}

/// The list as text.
pub(super) fn sheet(shelf: &Shelf, shown: &[usize], typed: &str, width: usize, lk: &Look) -> Vec<String> {
    let mut rows = vec![menu_top("plugins", &summary(shelf), width, lk)];
    if shown.is_empty() {
        rows.extend(nothing(shelf, &clean(typed), width, lk));
    } else {
        let table = Table::new(shelf, width);
        rows.extend(table.heads(lk));
        rows.extend(lines(shelf, shown).iter().map(|line| table.line(line, false, lk)));
        rows.push(lk.faint("/plugins <name> says more of one"));
    }
    rows.extend(notes(shelf, width, lk));
    rows.iter().map(|row| truncate_to_width(row, width)).collect()
}

fn opened(screen: &PluginScreen, plugin: &Listed, width: usize, height: usize, lk: &Look) -> Parts {
    let head = card_head(plugin, width, lk);
    let rows = card(&screen.shelf, plugin, width, lk);
    let room = height.saturating_sub(head.len() + 3).max(1);
    let from = screen.scroll.get().min(rows.len().saturating_sub(room));
    screen.scroll.set(from);
    let to = (from + room).min(rows.len());
    let cut = rows.len() > room;
    let foot = vec![if cut { lk.faint(&format!("{}–{to} of {}", from + 1, rows.len())) } else { String::new() }];
    let hints: &[(&str, &str)] = if cut { &[("esc", "back"), ("↑↓", "scroll")] } else { &[("esc", "back")] };
    Parts { head, body: rows[from..to].to_vec(), foot, keys: keys(hints, width, lk), ..Parts::default() }
}

pub(super) fn card_head(plugin: &Listed, width: usize, lk: &Look) -> Vec<String> {
    let mut head = vec![menu_top(&visible(&plugin.name), group(plugin.place), width, lk)];
    head.extend(about(&plugin.description, width, lk));
    head.push(String::new());
    head
}

/// The page of a plugin under its name: each AI, then what the plugin brings.
pub(super) fn card(shelf: &Shelf, plugin: &Listed, width: usize, lk: &Look) -> Vec<String> {
    let mut rows = Vec::new();
    if let Some(pack) = &plugin.pack {
        rows.extend(wrapped(&format!("{} · works with every AI, because Kael reads it itself", version(&pack.version)), width, |l| lk.ink(l)));
        if !pack.changed.is_empty() {
            rows.extend(wrapped(&format!("✗ changed since you installed it: {}", visible(&pack.changed.join(", "))), width, |l| lk.alert(l)));
        }
    } else {
        for provider in Provider::ALL.into_iter().filter(|provider| shelf.providers.contains(provider) || plugin.by(*provider).is_some()) {
            rows.extend(stand(provider, plugin.by(provider), width, lk));
        }
    }
    rows.push(String::new());
    rows.push(section("what it brings", "", width, lk));
    rows.extend(brings(&plugin.parts, width, lk));
    let mut folders: Vec<String> = plugin.held.iter().filter(|held| !held.through_claude).filter_map(|held| held.folder.as_ref()).chain(plugin.pack.as_ref().map(|pack| &pack.folder)).map(|folder| folder.display().to_string()).collect();
    folders.dedup();
    if !folders.is_empty() {
        rows.push(String::new());
        rows.push(section(if folders.len() == 1 { "folder" } else { "folders" }, "", width, lk));
        rows.extend(folders.iter().flat_map(|folder| wrapped(&visible(folder), width, |l| lk.faint(l))));
    }
    rows
}

fn version(version: &str) -> Cow<'_, str> {
    if version.is_empty() { "no version".into() } else { visible(version).into() }
}

/// `● claude       on · 1.2.0 from official`, and under it why it waits and what is left out.
fn stand(provider: Provider, held: Option<&Held>, width: usize, lk: &Look) -> Vec<String> {
    let who = pad_to_width(provider.name(), WHO);
    let Some(held) = held else { return vec![lk.faint(&format!("– {who}doesn't have it"))] };
    let (mark, role) = mark(held);
    let (word, why) = match &held.state {
        State::On => ("on", None),
        State::Installed => ("installed", None),
        State::Off => ("off", None),
        State::NeedsYes(why) => ("needs your yes", Some(why)),
        State::Broken(why) => ("doesn't work", Some(why)),
    };
    let from = match &held.from {
        _ if held.through_claude => " · uses Claude's".to_string(),
        Some(market) => format!(" · from {}", visible(market)),
        None => String::new(),
    };
    let version = if held.version.is_empty() { String::new() } else { format!(" · {}", visible(&held.version)) };
    let mut rows = vec![format!("{} {}{}{}", lk.paint(role, mark), lk.ink(&who), lk.paint(role, word), lk.secondary(&format!("{version}{from}")))];
    let left = format!("{} leaves out: {}", caps_first(provider.name()), held.without.join(", "));
    let under = why.map(|why| caps_first(why)).into_iter().chain((!held.without.is_empty()).then_some(left));
    let indent = " ".repeat(WHO + 2);
    rows.extend(under.flat_map(|text| wrapped(&text, width.saturating_sub(WHO + 2), |l| format!("{indent}{}", lk.secondary(l)))));
    rows
}

fn caps_first(text: &str) -> String {
    let mut letters = text.chars();
    letters.next().map(|first| first.to_uppercase().chain(letters).collect()).unwrap_or_default()
}

/// What a plugin holds, a kind to a row, with every command that it runs on the computer.
fn brings(holds: &Holds, width: usize, lk: &Look) -> Vec<String> {
    let mut rows = Vec::new();
    let mut put = |kind: &str, text: &str| {
        let texts = wrapped(&visible(text), width.saturating_sub(WHO), |l| lk.ink(l));
        rows.extend(texts.iter().enumerate().map(|(i, text)| format!("{}{text}", if i == 0 { lk.faint(&pad_to_width(kind, WHO)) } else { " ".repeat(WHO) })));
    };
    for (kind, names) in [("skills", &holds.skills), ("commands", &holds.commands), ("agents", &holds.agents)] {
        if !names.is_empty() {
            put(kind, &names.join(", "));
        }
    }
    let runs = |commands: &[Command]| commands.iter().map(|command| format!("{}: {}", command.name, command.runs)).collect::<Vec<_>>();
    for (kind, commands) in [("MCP servers", &holds.servers), ("hooks", &holds.hooks)] {
        for (i, command) in runs(commands).iter().enumerate() {
            put(if i == 0 { kind } else { "" }, command);
        }
    }
    if !holds.others.is_empty() {
        put("also", &holds.others.iter().map(|other| other.kind).collect::<Vec<_>>().join(", "));
    }
    if rows.is_empty() {
        rows.push(lk.faint("Nothing that Kael can read."));
    }
    rows
}
