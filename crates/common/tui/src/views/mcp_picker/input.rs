use super::{of_a_plugin, Action, AndThen, Change, Key, McpPicker, Outcome, Screen};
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
            Key::Char('a' | 'A') if !self.finding => self.ask_to_add(),
            Key::Char('e' | 'E') if !self.finding => {
                if let Some(&server) = shown.get(self.cursor.selected()) {
                    self.edit(server);
                }
            }
            Key::Char('d' | 'D') if !self.finding => {
                if let Some(&server) = shown.get(self.cursor.selected()) {
                    if let Some(plugin) = of_a_plugin(&self.list[server]) {
                        return Outcome::Plugin(plugin.into());
                    }
                    self.screen = Screen::Detail { server, action: 0 };
                    self.delete(vec![server]);
                }
            }
            Key::Char(c) if self.finding && self.cursor.filter.len() < LONGEST_SEARCH => self.cursor.push(c),
            Key::Char(_) => {}
        }
        Outcome::Continue
    }

    pub(super) fn press_detail(&mut self, key: Key, server: usize, action: usize) -> Outcome {
        let actions = self.actions(&self.list[server]);
        let last = actions.len().saturating_sub(1);
        match key {
            Key::Up => self.screen = Screen::Detail { server, action: action.saturating_sub(1) },
            Key::Down => self.screen = Screen::Detail { server, action: (action + 1).min(last) },
            Key::Enter => match actions.get(action) {
                Some(Action::Login(provider)) => return Outcome::Login { server: self.list[server].name.clone(), place: self.list[server].place, provider: *provider },
                Some(Action::Edit) => self.edit(server),
                Some(Action::Delete) => self.delete(vec![server]),
                Some(Action::Plugin) => return of_a_plugin(&self.list[server]).map_or(Outcome::Continue, |plugin| Outcome::Plugin(plugin.into())),
                Some(Action::Back) | None => self.screen = Screen::List,
            },
            Key::Left | Key::Cancel | Key::Backspace => self.screen = Screen::List,
            Key::Char('e' | 'E') => self.edit(server),
            Key::Char('d' | 'D') => match of_a_plugin(&self.list[server]) {
                Some(plugin) => return Outcome::Plugin(plugin.into()),
                None => self.delete(vec![server]),
            },
            Key::Interrupt => return Outcome::Cancelled,
            Key::Right | Key::PageUp | Key::PageDown | Key::Char(_) => {}
        }
        Outcome::Continue
    }

    /// Only `y` deletes: Enter does nothing.
    pub(super) fn press_delete(&mut self, key: Key, at: usize) -> Outcome {
        match key {
            Key::Up => self.screen = Screen::Delete(at.saturating_sub(1)),
            Key::Down => self.screen = Screen::Delete((at + 1).min(self.doomed.len().saturating_sub(1))),
            Key::Char(' ') => {
                if let Some(doomed) = self.doomed.get_mut(at) {
                    doomed.spared = !doomed.spared;
                }
            }
            Key::Char('y' | 'Y') => {
                let gone = self.doomed.iter().filter(|doomed| !doomed.spared);
                let from: Vec<_> = gone.filter_map(|doomed| self.list[doomed.server].by(doomed.provider).map(|held| (self.list[doomed.server].place, held.clone()))).collect();
                if let Some(first) = self.doomed.first().filter(|_| !from.is_empty()) {
                    return Outcome::Change(Change::Remove { name: self.list[first.server].name.clone(), from, left: self.doomed_servers().flat_map(|server| self.stays(server)).cloned().collect(), and: AndThen::Tell });
                }
            }
            Key::Char('n' | 'N') | Key::Left | Key::Cancel | Key::Backspace => self.screen = Screen::List,
            Key::Interrupt => return Outcome::Cancelled,
            Key::Right | Key::Enter | Key::PageUp | Key::PageDown | Key::Char(_) => {}
        }
        Outcome::Continue
    }
}
