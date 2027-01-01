use kael_shared::domain::kbd::cap;
use super::{cell, clean, fit, mark, state, tone, word, McpPicker, Part};
use crate::render::look::{dashed, in_view, input_line, key_rows, marker, menu_top, Look, Role};
use crate::render::{display_width, truncate_to_width, wrap_to_width, Style};
use kael_backend::infrastructure::mcp_list::{Listed, Place, Provider};
use kael_backend::infrastructure::mcp_server::McpHealth;

/// A line of the list: what a group of servers has in common, or the server at this index.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Line {
    Group(&'static str),
    Server(usize),
}

/// The most lines of the list shown at once, and the fewest while anything else can give way.
const PAGE: usize = 18;
const SHORT_PAGE: usize = 5;

/// What a row has besides the name and the providers: the cursor, the gaps and the widest state.
const BESIDES: usize = 20;

/// The name's column is this wide at most where a column for each provider would not fit
/// otherwise.
const NAME: usize = 20;

fn group(place: Place) -> &'static str {
    match place {
        Place::Everywhere => "all my projects",
        Place::Project => "this project",
        Place::Plugin | Place::ClaudeAi | Place::Kael => "managed elsewhere",
    }
}

impl McpPicker {
    /// The lines of the list, and which of them is the selected server's.
    pub(super) fn lines(&self) -> (Vec<Line>, usize) {
        let mut lines: Vec<Line> = Vec::new();
        let mut selected = 0;
        for (at, server) in self.visible().into_iter().enumerate() {
            let group = group(self.list[server].place);
            if !lines.contains(&Line::Group(group)) {
                lines.push(Line::Group(group));
            }
            if at == self.cursor.selected() {
                selected = lines.len();
            }
            lines.push(Line::Server(server));
        }
        (lines, selected)
    }

    pub(super) fn render_list(&self, width: usize, most: usize, style: Style) -> Vec<String> {
        let lk = Look::new(style);
        let (lines, selected) = self.lines();
        let mut top = vec![menu_top("mcp servers", &self.summary(), width, &lk)];
        for said in &self.said[self.earlier..] {
            top.extend(wrap_to_width(&format!("{} {}", if said.done { "✓" } else { "✗" }, clean(&said.text)), width).iter().map(|line| if said.done { lk.added(line) } else { lk.alert(line) }));
        }
        if self.finding || !self.cursor.filter.is_empty() {
            let typed = if self.cursor.filter.is_empty() { String::new() } else { clean(&self.cursor.filter) };
            top.extend(input_line("/", &in_view(&typed, &typed, width).0, "find a server", width, self.finding, &lk));
        } else {
            top.push(String::new());
        }
        let (columns, name) = self.columns(width);
        let mut heads = Vec::new();
        if self.has_none() {
            let words = "You have no servers yet. A server gives your agents more tools, like a database or an issue tracker. Press a, then paste a URL, a command, or the JSON from a server's README.";
            top.extend(wrap_to_width(words, width.min(72)).iter().map(|line| lk.secondary(line)));
        } else if lines.is_empty() {
            top.push(lk.faint("  No server matches."));
        } else if columns {
            let names: Vec<&str> = self.around.providers.iter().map(|p| p.name()).collect();
            heads.push(lk.faint(&format!("{}{}", " ".repeat(name + 4), names.join("  "))));
        }
        let glance = self.selected().map(|server| [vec![dashed(width, &lk)], Self::glance(server, width, &lk)].concat()).unwrap_or_default();
        let mut notes: Vec<String> = self.around.notes.iter().flat_map(|note| wrap_to_width(&clean(note), width)).map(|line| lk.paint(Role::Decide, &line)).collect();
        if !notes.is_empty() {
            notes.insert(0, String::new());
        }
        let pairs: Vec<(&str, &str)> = if self.finding {
            vec![(cap::UP_DOWN, "move"), (cap::ENTER, "open"), (cap::ESC, "stop finding")]
        } else if self.has_none() {
            vec![("a", "add a server"), (cap::ESC, "close")]
        } else {
            vec![(cap::ENTER, "open"), ("a", "add"), ("e", "edit"), ("d", "delete"), ("/", "find"), (cap::ESC, "close")]
        };
        let end = [vec![String::new()], key_rows(&pairs, width, &lk)].concat();
        let around = top.len() + heads.len() + glance.len() + notes.len() + end.len() + 1;
        let page = lines.len().min(PAGE).min(most.saturating_sub(around).max(SHORT_PAGE)).min(most.saturating_sub(top.len() + end.len() + 1));
        let first = selected.saturating_sub(page / 2).min(lines.len() - page);
        let mut rows: Vec<String> = Vec::new();
        for (at, line) in lines.iter().enumerate().skip(first).take(page) {
            rows.push(match line {
                Line::Group(_) if at + 1 == first + page => String::new(),
                Line::Group(group) => lk.faint(&crate::render::look::caps(group)),
                Line::Server(server) => self.server_row(&self.list[*server], at == selected, columns, name, width, &lk),
            });
        }
        if lines.len() > page {
            rows.push(lk.faint(&format!("  {} of {}", self.cursor.selected() + 1, self.visible().len())));
        }
        fit(vec![Part(0, top), Part(1, heads), Part(0, rows), Part(3, glance), Part(2, notes), Part(0, end)], most)
    }

    /// Whether there is nothing but Kael's own.
    fn has_none(&self) -> bool {
        self.list.iter().all(|server| server.place == Place::Kael)
    }

    /// The menu's right side: `2 connected · 1 needs you`, and `checking…` while answers are
    /// awaited.
    fn summary(&self) -> String {
        let count = |want: fn(&McpHealth) -> bool| self.list.iter().filter(|s| want(s.health()) && s.held.iter().any(|held| held.hidden.is_none())).count();
        let connected = count(|h| *h == McpHealth::Connected);
        let needs = count(|h| matches!(h, McpHealth::NeedsLogin | McpHealth::NeedsApproval));
        let failed = count(|h| matches!(h, McpHealth::Failed(_)));
        let mut parts = Vec::new();
        if connected > 0 {
            parts.push(format!("{connected} connected"));
        }
        if needs > 0 {
            parts.push(format!("{needs} need{} you", if needs == 1 { "s" } else { "" }));
        }
        if failed > 0 {
            parts.push(format!("{failed} failed"));
        }
        if self.checking() {
            parts.push("checking…".into());
        }
        if self.has_none() {
            parts = vec!["none yet".into()];
        }
        if parts.is_empty() {
            parts.push(crate::render::text::plural(self.list.iter().filter(|server| server.place != Place::Kael).count(), "server", "servers"));
        }
        parts.join(" · ")
    }

    /// Whether each provider has a column, and the width of the name's: as wide as the widest
    /// name, but what the others need stays free.
    fn columns(&self, width: usize) -> (bool, usize) {
        let widest = self.list.iter().map(|s| display_width(&clean(&s.name))).max().unwrap_or(0);
        let heads: usize = self.around.providers.iter().map(|p| p.name().len() + 2).sum();
        let columns = width >= heads + BESIDES + widest.min(NAME);
        let free = width.saturating_sub(BESIDES + if columns { heads } else { 0 });
        (columns, widest.min(free.max(8)))
    }

    /// `▸ luna      ●       ○         –        –    connected`. The selected row is ink, the rest
    /// secondary; the mark and the state have the state's colour.
    fn server_row(&self, s: &Listed, selected: bool, columns: bool, name: usize, width: usize, lk: &Look) -> String {
        let ink = if selected { Role::Ink } else { Role::Secondary };
        let shown = cell(&clean(&s.name), name);
        let head = format!("{}{}", lk.paint(ink, marker(selected)), if selected { lk.strong(&shown) } else { lk.secondary(&shown) });
        let end = lk.paint(tone(s.health(), selected), state(s));
        if !columns {
            let mark = s.held.iter().max_by_key(|held| held.health == *s.health()).map_or(" ", mark);
            return truncate_to_width(&format!("{head}  {} {end}", lk.paint(tone(s.health(), selected), mark)), width);
        }
        let columns: Vec<String> = self.around.providers.iter().map(|p| Self::column(s, *p, selected, lk)).collect();
        truncate_to_width(&format!("{head}  {}  {end}", columns.join("  ")), width)
    }

    /// A provider's mark in the middle of its column.
    fn column(s: &Listed, provider: Provider, selected: bool, lk: &Look) -> String {
        let width = provider.name().len();
        let before = width.saturating_sub(1) / 2;
        let mark = match s.by(provider) {
            Some(held) => lk.paint(if held.hidden.is_some() { Role::Faint } else { tone(&held.health, selected) }, mark(held)),
            None => lk.faint("–"),
        };
        format!("{}{mark}{}", " ".repeat(before), " ".repeat(width - before - 1))
    }

    /// The selected server at a glance: where it points and how each provider sees it.
    fn glance(s: &Listed, width: usize, lk: &Look) -> Vec<String> {
        if s.place == Place::Kael {
            return vec![lk.secondary(&truncate_to_width("lets the lead model hand work to other providers", width)), lk.secondary("/agents off turns it off")];
        }
        let mut seen: Vec<(&str, Vec<&str>)> = Vec::new();
        for held in &s.held {
            let word = if held.hidden.is_some() { "doesn't use it" } else { word(&held.health) };
            match seen.iter_mut().find(|(state, _)| *state == word) {
                Some((_, providers)) => providers.push(held.provider.name()),
                None => seen.push((word, vec![held.provider.name()])),
            }
        }
        let says = |(word, providers): (&str, Vec<&str>)| {
            let word = if providers.len() > 1 { word.replace("needs", "need").replace("doesn't", "don't") } else { word.into() };
            format!("{} {word}", providers.join(", "))
        };
        let seen: Vec<String> = seen.into_iter().map(says).collect();
        vec![truncate_to_width(&lk.ink(&clean(s.target())), width), truncate_to_width(&lk.secondary(&seen.join(" · ")), width)]
    }
}
