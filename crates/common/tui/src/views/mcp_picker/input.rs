use super::{Action, Key, McpPicker, Outcome, Screen};
use kael_backend::infrastructure::mcp_server::McpHealth;

/// The most servers one page key passes.
const PAGE: usize = 18;

/// More than anyone looks for; a pasted page would be searched for letter by letter.
const LONGEST_SEARCH: usize = 100;

impl McpPicker {
    pub(super) fn press_list(&mut self, key: Key) -> Outcome {
        let shown = self.visible();
        let (len, page) = (shown.len(), self.around.rows.map_or(PAGE, |rows| rows.saturating_sub(12).clamp(3, PAGE)) as isize);
        match key {
            Key::Up => self.cursor.cursor.step(-1, len),
            Key::Down => self.cursor.cursor.step(1, len),
            Key::PageUp => self.cursor.cursor.step(-page, len),
            Key::PageDown => self.cursor.cursor.step(page, len),
            Key::Enter | Key::Right => {
                if let Some(&server) = shown.get(self.cursor.selected()) {
                    let logins = self.list[server].logins();
                    let asks = logins.iter().position(|p| self.list[server].by(*p).is_some_and(|held| held.health == McpHealth::NeedsLogin));
                    self.screen = Screen::Detail { server, action: asks.unwrap_or(0) };
                }
            }
            Key::Cancel if self.cursor.clear() || self.finding => self.finding = false,
            Key::Cancel | Key::Interrupt => return Outcome::Cancelled,
            Key::Left => {}
            Key::Backspace => {
                if !self.cursor.pop() {
                    self.finding = false;
                }
            }
            Key::Char('/') if !self.finding => self.finding = true,
            Key::Char(c) if self.finding && self.cursor.filter.len() < LONGEST_SEARCH => self.cursor.push(c),
            Key::Char(_) => {}
        }
        Outcome::Continue
    }

    pub(super) fn press_detail(&mut self, key: Key, server: usize, action: usize) -> Outcome {
        let actions = Self::actions(&self.list[server]);
        let last = actions.len().saturating_sub(1);
        match key {
            Key::Up => self.screen = Screen::Detail { server, action: action.saturating_sub(1) },
            Key::Down => self.screen = Screen::Detail { server, action: (action + 1).min(last) },
            Key::Enter => match actions.get(action) {
                Some(Action::Login(provider)) => return Outcome::Login { server: self.list[server].name.clone(), place: self.list[server].place, provider: *provider },
                Some(Action::Back) | None => self.screen = Screen::List,
            },
            Key::Left | Key::Cancel | Key::Backspace => self.screen = Screen::List,
            Key::Interrupt => return Outcome::Cancelled,
            Key::Right | Key::PageUp | Key::PageDown | Key::Char(_) => {}
        }
        Outcome::Continue
    }
}
