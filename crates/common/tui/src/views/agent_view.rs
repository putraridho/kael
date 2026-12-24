//! Agent View: every conversation's agents on one screen, grouped by what needs the person
//! (Pinned, Needs you, Working, Unread, Recent, Older), a row each with a glyph, a title and
//! an age, and under the list a digest of the selected row. Pure: rows in, rows of text out.
//!
//! The rows come from this process's workers and from saved sessions; the caller builds them
//! ([`Row::from_worker`], [`Row::saved`]) and this module only groups, filters and draws them.

use std::collections::HashSet;

use crate::app::screen_state::WorkerChip;
use crate::render::look::{self, Look};
use crate::render::width::pad_to_width;
use crate::render::{display_width, truncate_to_width};

/// A day, in milliseconds: how long a finished row stays Recent.
const DAY_MS: u64 = 24 * 60 * 60 * 1000;

/// The groups a row can sit in, in the order they are listed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Group {
    Pinned,
    NeedsYou,
    Working,
    Unread,
    Recent,
    Older,
}

impl Group {
    pub const ALL: [Group; 6] = [Group::Pinned, Group::NeedsYou, Group::Working, Group::Unread, Group::Recent, Group::Older];

    pub fn title(self) -> &'static str {
        match self {
            Group::Pinned => "Pinned",
            Group::NeedsYou => "Needs you",
            Group::Working => "Working",
            Group::Unread => "Unread",
            Group::Recent => "Recent",
            Group::Older => "Older",
        }
    }
}

/// What a row stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// A worker of this conversation: Enter opens its view.
    Worker,
    /// A saved session: Enter resumes it.
    Saved,
}

/// One agent or session in the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    /// Stable id: a worker's id or a saved session's path.
    pub key: String,
    pub kind: Kind,
    pub title: String,
    pub group: Group,
    pub age_ms: u64,
    pub workspace: String,
    /// The question or tool call waiting for an answer, when the row needs the person.
    pub approval: Option<String>,
    /// The last thing the person asked this agent.
    pub last_prompt: Option<String>,
    pub steps: usize,
}

impl Row {
    /// A worker's row. `unread` is a finished worker the person has not opened yet; `pinned`
    /// lifts it into the first group.
    pub fn from_worker(w: &WorkerChip, unread: bool, pinned: bool, workspace: &str) -> Row {
        let live = w.status().live();
        let group = if pinned {
            Group::Pinned
        } else if w.asks.is_some() {
            Group::NeedsYou
        } else if live {
            Group::Working
        } else if unread {
            Group::Unread
        } else {
            age_group(w.age_ms)
        };
        let title = format!("{} {}", w.short_id(), w.role());
        Row {
            key: w.id.clone(),
            kind: Kind::Worker,
            title,
            group,
            age_ms: w.age_ms,
            workspace: workspace.to_string(),
            approval: w.asks.as_ref().map(|q| format!("{} {}", q.tool, q.detail).trim().to_string()),
            last_prompt: (!w.part.title.is_empty()).then(|| w.part.title.clone()),
            steps: w.tools,
        }
    }

    /// A saved session's row.
    pub fn saved(path: &str, title: &str, age_ms: u64, pinned: bool, workspace: &str, steps: usize) -> Row {
        Row {
            key: path.to_string(),
            kind: Kind::Saved,
            title: title.to_string(),
            group: if pinned { Group::Pinned } else { age_group(age_ms) },
            age_ms,
            workspace: workspace.to_string(),
            approval: None,
            last_prompt: Some(title.to_string()),
            steps,
        }
    }

    /// Its glyph: `◆` needs the person, `○` working, `●` unread, none otherwise.
    fn glyph(&self, lk: &Look) -> String {
        match self.group {
            Group::NeedsYou => lk.decide("◆"),
            Group::Working => lk.secondary("○"),
            Group::Unread => lk.ink("●"),
            _ => " ".to_string(),
        }
    }
}

fn age_group(age_ms: u64) -> Group {
    if age_ms < DAY_MS {
        Group::Recent
    } else {
        Group::Older
    }
}

/// An age as the list's right edge writes it: `now`, `3m`, `2h`, `4d`.
pub fn short_age(ms: u64) -> String {
    match ms / 60_000 {
        0 => "now".to_string(),
        m @ 1..=59 => format!("{m}m"),
        m if m < 48 * 60 => format!("{}h", m / 60),
        m => format!("{}d", m / (24 * 60)),
    }
}

/// What the search box typed narrows the list to: `s:needs|running|unread|pinned`,
/// `w:<workspace>` and plain words (all must be in the title, workspace or last prompt).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Filter {
    pub state: Option<Group>,
    pub workspace: Option<String>,
    pub words: Vec<String>,
}

impl Filter {
    pub fn parse(text: &str) -> Filter {
        let mut f = Filter::default();
        for token in text.split_whitespace() {
            match token.split_once(':') {
                Some(("s", v)) => match v.to_ascii_lowercase().as_str() {
                    "needs" | "need" => f.state = Some(Group::NeedsYou),
                    "running" | "working" => f.state = Some(Group::Working),
                    "unread" => f.state = Some(Group::Unread),
                    "pinned" => f.state = Some(Group::Pinned),
                    _ => f.words.push(token.to_lowercase()),
                },
                Some(("w", v)) if !v.is_empty() => f.workspace = Some(v.to_lowercase()),
                _ => f.words.push(token.to_lowercase()),
            }
        }
        f
    }

    pub fn is_empty(&self) -> bool {
        *self == Filter::default()
    }

    pub fn keeps(&self, row: &Row) -> bool {
        if self.state.is_some_and(|g| g != row.group) {
            return false;
        }
        if self.workspace.as_ref().is_some_and(|w| !row.workspace.to_lowercase().contains(w)) {
            return false;
        }
        let hay = format!("{} {} {}", row.title, row.workspace, row.last_prompt.as_deref().unwrap_or_default()).to_lowercase();
        self.words.iter().all(|w| hay.contains(w))
    }
}

/// How the screen divides between the list and the conversation. Alt+[ and Alt+] step through.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Layout {
    /// The list fills the screen.
    #[default]
    List,
    /// List and chat side by side, the list has the keys.
    SplitList,
    /// List and chat side by side, the chat has the keys.
    SplitChat,
    /// The chat alone.
    Chat,
}

impl Layout {
    pub fn next(self) -> Layout {
        match self {
            Layout::List => Layout::SplitList,
            Layout::SplitList => Layout::SplitChat,
            Layout::SplitChat => Layout::Chat,
            Layout::Chat => Layout::Chat,
        }
    }

    pub fn prev(self) -> Layout {
        match self {
            Layout::List => Layout::List,
            Layout::SplitList => Layout::List,
            Layout::SplitChat => Layout::SplitList,
            Layout::Chat => Layout::SplitChat,
        }
    }

    /// The list is on screen.
    pub fn shows_list(self) -> bool {
        self != Layout::Chat
    }

    /// The chat is on screen.
    pub fn shows_chat(self) -> bool {
        self != Layout::List
    }
}

/// Where the person is in the list.
#[derive(Debug, Clone, Default)]
pub struct State {
    pub layout: Layout,
    /// The selected row's key.
    pub selected: Option<String>,
    pub collapsed: HashSet<Group>,
    /// What is typed after `/`, while the search box is open.
    pub search: Option<String>,
    /// The filter the last search left.
    pub filter: Filter,
    /// `Space` previews the selected row's latest step without a model call.
    pub preview: bool,
}

/// One line of the list: a group's header or a row of it (an index into the rows).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Line {
    Header { group: Group, count: usize, collapsed: bool },
    Item(usize),
}

impl State {
    /// The filter in force: what is being typed, else what the last search left.
    fn active(&self) -> Filter {
        self.search.as_deref().map_or_else(|| self.filter.clone(), Filter::parse)
    }

    /// The list's lines for `rows`: each non-empty group under a header, newest first, a
    /// collapsed group as its header alone.
    pub fn lines(&self, rows: &[Row]) -> Vec<Line> {
        let filter = self.active();
        let mut out = Vec::new();
        for group in Group::ALL {
            let mut members: Vec<usize> = (0..rows.len()).filter(|&i| rows[i].group == group && filter.keeps(&rows[i])).collect();
            if members.is_empty() {
                continue;
            }
            members.sort_by_key(|&i| rows[i].age_ms);
            let collapsed = self.collapsed.contains(&group);
            out.push(Line::Header { group, count: members.len(), collapsed });
            if !collapsed {
                out.extend(members.into_iter().map(Line::Item));
            }
        }
        out
    }

    /// The row selected, when it is still on the list.
    pub fn current<'a>(&self, rows: &'a [Row]) -> Option<&'a Row> {
        let key = self.selected.as_ref()?;
        let visible = self.lines(rows);
        visible.iter().find_map(|l| match l {
            Line::Item(i) if rows[*i].key == *key => Some(&rows[*i]),
            _ => None,
        })
    }

    /// Select the row `by` places down (negative is up), staying inside the list. With no
    /// selection (or one that left the list) the first row is taken.
    pub fn step(&mut self, rows: &[Row], by: isize) {
        let items: Vec<&Row> = self.lines(rows).iter().filter_map(|l| if let Line::Item(i) = l { Some(&rows[*i]) } else { None }).collect();
        if items.is_empty() {
            self.selected = None;
            return;
        }
        let at = self.selected.as_ref().and_then(|k| items.iter().position(|r| r.key == *k));
        let next = match at {
            Some(i) => (i as isize + by).clamp(0, items.len() as isize - 1) as usize,
            None => 0,
        };
        self.selected = Some(items[next].key.clone());
    }

    /// Fold or unfold the group the selected row is in.
    pub fn toggle_selected_group(&mut self, rows: &[Row]) {
        let Some(group) = self.current(rows).map(|r| r.group) else { return };
        if !self.collapsed.remove(&group) {
            self.collapsed.insert(group);
            self.selected = None;
        }
    }
}

/// The latest step of a worker as one line, for the digest's preview: no model is asked.
pub fn latest_step(steps: &[kael_orchestration::domain::worker_step::WorkerStep]) -> Option<String> {
    use kael_orchestration::domain::worker_step::WorkerStep as S;
    let text = match steps.last()? {
        S::Tool(t) => format!("→ {t}"),
        S::Result { ok, text } => format!("{} {text}", if *ok { "✓" } else { "✗" }),
        S::Said(t) | S::Thought(t) | S::You(t) | S::Note(t) => t.clone(),
    };
    Some(text.lines().next().unwrap_or_default().trim().to_string())
}

/// How many rows need the person: the footer's `⚑ N need you`.
pub fn needing(rows: &[Row]) -> usize {
    rows.iter().filter(|r| r.group == Group::NeedsYou).count()
}

/// The footer's count, empty when nothing waits.
pub fn need_note(rows: &[Row], lk: &Look) -> Option<String> {
    let n = needing(rows);
    (n > 0).then(|| lk.decide(&format!("⚑ {n} need you")))
}

/// The list: a title row, then the groups, `height` rows in all, `width` columns each.
/// The selected line stays on screen: the window starts so that it is the last line shown
/// when it would fall below the room.
pub fn list_rows(rows: &[Row], state: &State, width: usize, height: usize, lk: &Look) -> Vec<String> {
    let mut out = vec![look::section("Agents", &need_label(rows), width, lk)];
    let lines = state.lines(rows);
    let selected_at = lines.iter().position(|l| matches!(l, Line::Item(i) if state.selected.as_deref() == Some(rows[*i].key.as_str())));
    let room = height.saturating_sub(out.len() + usize::from(state.search.is_some() || !state.filter.is_empty()));
    let start = selected_at.map_or(0, |at| (at + 1).saturating_sub(room));
    for line in lines.iter().skip(start).take(room) {
        out.push(match line {
            Line::Header { group, count, collapsed } => {
                let mark = if *collapsed { "▸" } else { "▾" };
                truncate_to_width(&lk.strong(&format!("{mark} {}  {count}", group.title())), width)
            }
            Line::Item(i) => item_row(&rows[*i], state.selected.as_deref() == Some(rows[*i].key.as_str()), width, lk),
        });
    }
    if lines.is_empty() {
        out.push(lk.faint(if rows.is_empty() { "  no agents yet" } else { "  nothing matches" }));
    }
    if let Some(text) = &state.search {
        out.push(format!("{} {text}", lk.decide("/")));
    } else if !state.filter.is_empty() {
        out.push(lk.faint("  filtered: / to change, esc clears"));
    }
    out.truncate(height);
    out
}

fn need_label(rows: &[Row]) -> String {
    match needing(rows) {
        0 => String::new(),
        n => format!("{n} need you"),
    }
}

/// One row: marker, glyph, title, and the age at the right edge.
fn item_row(row: &Row, selected: bool, width: usize, lk: &Look) -> String {
    let age = short_age(row.age_ms);
    let left = format!("{}{} ", look::marker(selected), row.glyph(lk));
    let room = width.saturating_sub(display_width(&left) + age.len() + 2);
    let title = pad_to_width(&truncate_to_width(&row.title, room), room);
    let title = if selected { lk.strong(&title) } else { lk.secondary(&title) };
    format!("{left}{title}  {}", lk.faint(&age))
}

/// The digest under the list for the selected row: what it waits on, what it was asked, where.
pub fn digest_rows(row: &Row, width: usize, preview: Option<&str>, lk: &Look) -> Vec<String> {
    let label = |name: &str, text: &str| truncate_to_width(&format!("{} {text}", lk.faint(&format!("{name:<8}"))), width);
    let mut out = Vec::new();
    if let Some(what) = &row.approval {
        out.push(label("Approval", what));
        out.push(truncate_to_width(&format!("{} {} {}", lk.keycap("1"), lk.secondary("allow once"), format_args!("{} {}  {} {}", lk.keycap("2"), lk.secondary("deny"), lk.keycap("enter"), lk.secondary("open"))), width));
    }
    if let Some(prompt) = &row.last_prompt {
        out.push(label("You", prompt));
    }
    let place = if row.workspace.is_empty() { String::new() } else { format!("{} · ", row.workspace) };
    out.push(label("Context", &format!("{place}{} steps", row.steps)));
    if let Some(step) = preview {
        out.push(label("Latest", step));
    }
    out
}

#[cfg(test)]
mod tests;
