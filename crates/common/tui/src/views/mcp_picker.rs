//! The `/mcp` list: every MCP server once for each place it is set up in, with a column for each
//! provider that fills in as the providers answer. Arrow keys move, Enter or → opens a server's
//! card (where it points, the file each provider has it in, how it stands there and how to sign
//! in), `/` finds one by name, and ← or Esc goes back.
//!
//! ```text
//! ━━ MCP SERVERS ─────────────────────── 1 connected · 1 needs you
//!
//!               claude  codex  antigravity  grok
//! ALL MY PROJECTS
//! ▸ files        ●       ○         –        ○    connected
//!   tracker       ◌       ◌         –        –    needs login
//! ┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄
//! npx files-mcp
//! claude connected · codex, grok set up
//!
//! [↑↓] move   [⏎] open   [/] find   [esc] close
//! ```
//!
//! The state, the key decoding and the drawing are plain functions of their input so they
//! are tested; only [`session::run`] touches the terminal.

mod detail_view;
mod input;
mod keys;
mod list_view;
pub mod session;
#[cfg(test)]
mod tests;

use std::path::PathBuf;

use crate::input::list_cursor::FilteredCursor;
use crate::render::look::Role;
use crate::render::{display_width, truncate_to_width, Style};
use kael_approval::domain::visible_text::visible;
use kael_backend::infrastructure::mcp_list::{shown_file, take_in, Answer, Held, Listed, Place, Provider};
use kael_backend::infrastructure::mcp_server::McpHealth;
use keys::decode;

/// A key the picker understands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Up,
    Down,
    Left,
    Right,
    PageUp,
    PageDown,
    Enter,
    /// Esc alone, or Ctrl-D.
    Cancel,
    /// Ctrl-C.
    Interrupt,
    Backspace,
    Char(char),
}

/// What a key did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Continue,
    /// Sign in to this server with this provider's CLI.
    Login { server: String, place: Place, provider: Provider },
    Cancelled,
}

/// What a server's card offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Action {
    Login(Provider),
    Back,
}

/// Which screen is up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Screen {
    List,
    /// The card of the server at this index of the list, with the action under the cursor.
    Detail { server: usize, action: usize },
}

/// What the list is about, besides the servers.
#[derive(Debug, Clone, Default)]
pub struct Around {
    /// The providers with a column: those installed, and those that have a server.
    pub providers: Vec<Provider>,
    /// What there is to say of the whole list: servers that wait for a yes, a file that cannot
    /// be read.
    pub notes: Vec<String>,
    pub dir: PathBuf,
    pub home: Option<PathBuf>,
    /// The rows of the screen, where they are known.
    pub rows: Option<usize>,
}

/// The servers, the search, the cursor and the screen.
pub struct McpPicker {
    list: Vec<Listed>,
    around: Around,
    /// The search and the cursor, as a position among the servers the search lets through.
    cursor: FilteredCursor,
    /// Letters go to the search.
    finding: bool,
    screen: Screen,
}

impl McpPicker {
    pub fn new(list: Vec<Listed>, around: Around) -> Self {
        Self { list, around, cursor: FilteredCursor::default(), finding: false, screen: Screen::List }
    }

    /// Indexes into the list of those that match the search, in its order.
    fn visible(&self) -> Vec<usize> {
        (0..self.list.len()).filter(|&i| matches(&self.list[i], &self.cursor.filter)).collect()
    }

    fn selected(&self) -> Option<&Listed> {
        self.visible().get(self.cursor.selected()).map(|&i| &self.list[i])
    }

    fn actions(server: &Listed) -> Vec<Action> {
        server.logins().into_iter().map(Action::Login).chain([Action::Back]).collect()
    }

    /// A provider answered.
    pub fn take_in(&mut self, answer: &Answer) {
        if let Answer::None { provider, why } = answer {
            let some = self.list.iter().filter_map(|s| s.by(*provider)).any(|held| matches!(held.health, McpHealth::Connected | McpHealth::NeedsLogin | McpHealth::Failed(_)));
            self.around.notes.insert(0, format!("{} couldn't check {}its servers: {why}", provider.name(), if some { "all " } else { "" }));
        }
        take_in(&mut self.list, answer);
    }

    fn checking(&self) -> bool {
        self.list.iter().any(|s| s.held.iter().any(|held| held.health == McpHealth::Checking && held.hidden.is_none()))
    }

    fn file(&self, held: &Held) -> String {
        held.file.as_deref().map(|file| clean(&shown_file(file, &self.around.dir, self.around.home.as_deref()))).unwrap_or_default()
    }

    pub fn press(&mut self, key: Key) -> Outcome {
        match self.screen {
            Screen::List => self.press_list(key),
            Screen::Detail { server, action } => self.press_detail(key, server, action),
        }
    }

    /// The lines to draw for the screen that is up, laid out for at least 24 columns, each cut
    /// to `width`, and no more of them than the screen has. Its first row stays free too: where
    /// a screen is erased from there, tmux keeps a copy of it.
    pub fn render(&self, width: usize, style: Style) -> Vec<String> {
        let (room, most) = (width.max(24), self.around.rows.map_or(usize::MAX, |rows| rows.saturating_sub(2)));
        let lines = match self.screen {
            Screen::List => self.render_list(room, most, style),
            Screen::Detail { server, action } => self.render_detail(server, action, room, most, style),
        };
        lines.into_iter().map(|l| truncate_to_width(&l, width.max(1))).collect()
    }
}

/// Part of a screen, and how soon it gives way on a short one: 0 never, the highest first.
struct Part(u8, Vec<String>);

/// The parts under each other in `most` lines.
fn fit(mut parts: Vec<Part>, most: usize) -> Vec<String> {
    loop {
        let over = parts.iter().map(|part| part.1.len()).sum::<usize>().saturating_sub(most);
        let last = parts.iter_mut().filter(|part| part.0 > 0 && !part.1.is_empty()).max_by_key(|part| part.0);
        let Some(Part(_, lines)) = last.filter(|_| over > 0) else { break };
        let left = lines.len().saturating_sub(over + 1);
        lines.truncate(if left > 1 { left } else { 0 });
        if left > 1 {
            lines.push("…".into());
        }
    }
    parts.into_iter().flat_map(|part| part.1).collect()
}

/// A state's mark: `●` connected, `◌` needs a login or a yes, `✗` failed, `○` set up, off or not
/// used, `·` checking. Never colour alone: the state word sits beside it in lists and cards.
fn mark(held: &Held) -> &'static str {
    match &held.health {
        _ if held.hidden.is_some() => "○",
        McpHealth::Connected => "●",
        McpHealth::NeedsLogin | McpHealth::NeedsApproval => "◌",
        McpHealth::Failed(_) => "✗",
        McpHealth::Checking => "·",
        McpHealth::Disabled | McpHealth::Unknown => "○",
    }
}

/// A state's word as the list and card show it.
fn word(health: &McpHealth) -> &'static str {
    match health {
        McpHealth::Disabled => "off",
        McpHealth::NeedsApproval => "needs your yes",
        McpHealth::Unknown => "set up",
        h => h.label(),
    }
}

/// The word for a server as a whole.
fn state(server: &Listed) -> &'static str {
    match server.place {
        Place::Kael => "built in",
        _ if server.held.iter().all(|held| held.hidden.is_some()) => "not used",
        _ => word(server.health()),
    }
}

/// The colour a state is painted in: amber when the person must act, rust when it failed, faint
/// while off or unknown, and ink (selected) or secondary for the rest.
fn tone(health: &McpHealth, selected: bool) -> Role {
    match health {
        McpHealth::NeedsLogin | McpHealth::NeedsApproval => Role::Decide,
        McpHealth::Failed(_) => Role::Alert,
        McpHealth::Checking | McpHealth::Disabled | McpHealth::Unknown => Role::Faint,
        McpHealth::Connected if selected => Role::Ink,
        McpHealth::Connected => Role::Secondary,
    }
}

/// `text` cut to `width` columns and padded out to it.
fn cell(text: &str, width: usize) -> String {
    let t = truncate_to_width(text, width);
    let pad = width.saturating_sub(display_width(&t));
    format!("{t}{}", " ".repeat(pad))
}

/// `text` with nothing in it that could move the cursor or read as something else.
fn clean(text: &str) -> String {
    if text.is_empty() { "(no name)".into() } else { visible(text) }
}

/// Whether every word of the search, in any case, is in the server's name, address or providers.
fn matches(s: &Listed, search: &str) -> bool {
    let providers: Vec<&str> = s.held.iter().map(|held| held.provider.name()).collect();
    let hay = format!("{} {} {}", s.name, s.target(), providers.join(" ")).to_lowercase();
    search.split_whitespace().all(|w| hay.contains(&w.to_lowercase()))
}
