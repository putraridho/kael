//! The `/mcp` list: every configured MCP server once, with a status mark that fills in as
//! the providers answer. It opens under `━━ MCP SERVERS ─── 2 connected`, with a `›` filter
//! on an underline, `▸`-marked rows and the selected server's detail under a dashed rule. Arrow keys move, typing narrows the list, Enter or → opens a
//! server's card (where it points, how each provider sees it, and how to log in), and
//! ← or Esc goes back.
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

use kael_backend::infrastructure::mcp_discovery::McpScope;
use kael_backend::infrastructure::mcp_server::{McpHealth, McpServer};
use crate::input::list_cursor::FilteredCursor;
use crate::render::look::Role;
use crate::render::{display_width, truncate_to_width, Style};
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
    /// Log in to this server with this provider's CLI.
    Login {
        server: String,
        scope: McpScope,
    },
    Cancelled,
}

/// What a server's card offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Action {
    Login(McpScope),
    Back,
}

/// Which screen is up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Screen {
    List,
    /// The card of the server at this index of the servers, with the action under the cursor.
    Detail {
        server: usize,
        action: usize,
    },
}

/// The servers, the search, the cursor and the screen.
pub struct McpPicker {
    servers: Vec<McpServer>,
    /// The search and the cursor, as a position among the servers the filter lets through.
    list: FilteredCursor,
    page: usize,
    screen: Screen,
    /// The line about the project's servers that wait for a yes.
    waiting: Option<String>,
}

impl McpPicker {
    /// `page`: how many servers are shown at once.
    pub fn new(servers: Vec<McpServer>, page: usize) -> Self {
        Self {
            servers,
            list: FilteredCursor::default(),
            page: page.max(1),
            screen: Screen::List,
            waiting: None,
        }
    }

    pub fn with_waiting(self, waiting: Option<String>) -> Self {
        Self { waiting, ..self }
    }

    /// Indexes into the servers of those that match what was typed, in list order.
    fn visible(&self) -> Vec<usize> {
        (0..self.servers.len())
            .filter(|&i| matches(&self.servers[i], &self.list.filter))
            .collect()
    }

    fn actions(server: &McpServer) -> Vec<Action> {
        server
            .login_scopes()
            .into_iter()
            .map(Action::Login)
            .chain([Action::Back])
            .collect()
    }

    /// A health check answered: update that provider's view of the server.
    pub fn set_health(&mut self, server: &str, scope: McpScope, health: McpHealth) {
        if let Some(s) = self.servers.iter_mut().find(|s| s.name == server) {
            s.set_health(scope, health);
        }
    }

    /// Whether any answer is still awaited.
    fn checking(&self) -> bool {
        self.servers
            .iter()
            .any(|s| s.presences.iter().any(|p| p.health == McpHealth::Checking))
    }

    pub fn press(&mut self, key: Key) -> Outcome {
        match self.screen {
            Screen::List => self.press_list(key),
            Screen::Detail { server, action } => self.press_detail(key, server, action),
        }
    }
    /// The lines to draw for the screen that is up, laid out for at least 24 columns and
    /// each cut to `width`.
    pub fn render(&self, width: usize, style: Style) -> Vec<String> {
        let room = width.max(24);
        let lines = match self.screen {
            Screen::List => self.render_list(room, style),
            Screen::Detail { server, action } => self.render_detail(server, action, room, style),
        };
        lines.into_iter().map(|l| crate::render::truncate_to_width(&l, width.max(1))).collect()
    }
}

/// A state's mark: `●` connected, `◌` needs login or approval, `✗` failed, `○` off or not checked,
/// `·` checking. Never colour alone: the state word sits beside it in lists and cards.
fn mark(health: &McpHealth) -> &'static str {
    match health {
        McpHealth::Connected => "●",
        McpHealth::NeedsLogin | McpHealth::NeedsApproval => "◌",
        McpHealth::Failed(_) => "✗",
        McpHealth::Checking => "·",
        McpHealth::Disabled => "○",
        McpHealth::Unknown => "○",
    }
}

/// A state's word as the list and card show it.
fn word(health: &McpHealth) -> &'static str {
    match health {
        McpHealth::Disabled => "off",
        h => h.label(),
    }
}

/// The colour a state paints its row in: amber when the person must log in, rust when it
/// failed, faint while off or unknown, and ink (selected) or secondary for the rest.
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

/// A line of text with nothing in it that could move the cursor.
fn clean(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).collect()
}

/// Does the server match what was typed: every word, in any case, is in its name, target,
/// transport or providers.
fn matches(s: &McpServer, filter: &str) -> bool {
    let mut hay = format!("{} {} {}", s.name, s.target, s.transport).to_lowercase();
    for p in &s.presences {
        hay.push(' ');
        hay.push_str(&p.scope.to_string());
    }
    filter
        .split_whitespace()
        .all(|w| hay.contains(&w.to_lowercase()))
}

/// How many servers fit on a screen of `rows` rows (ten for the chrome: the menu rule, the
/// filter and its underline, the dashed rule and the selected server, the keycaps), at most 15.
pub fn page_for(rows: Option<usize>) -> usize {
    rows.map_or(10, |r| r.saturating_sub(10).clamp(1, 15))
}
