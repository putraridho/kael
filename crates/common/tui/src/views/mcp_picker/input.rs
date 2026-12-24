use super::{Action, Key, McpPicker, Outcome, Screen};

impl McpPicker {
    pub(super) fn press_list(&mut self, key: Key) -> Outcome {
        let shown = self.visible();
        let (len, page) = (shown.len(), self.page as isize);
        match key {
            Key::Up => self.list.cursor.step(-1, len),
            Key::Down => self.list.cursor.step(1, len),
            Key::PageUp => self.list.cursor.step(-page, len),
            Key::PageDown => self.list.cursor.step(page, len),
            Key::Enter | Key::Right => {
                if let Some(&server) = shown.get(self.list.selected()) {
                    self.screen = Screen::Detail { server, action: 0 };
                }
            }
            Key::Cancel if self.list.clear() => {}
            Key::Cancel | Key::Interrupt => return Outcome::Cancelled,
            Key::Left => {}
            Key::Backspace => {
                self.list.pop();
            }
            Key::Char(c) => self.list.push(c),
        }
        let len = self.visible().len();
        self.list.cursor.keep(len, self.page);
        Outcome::Continue
    }

    pub(super) fn press_detail(&mut self, key: Key, server: usize, action: usize) -> Outcome {
        let actions = Self::actions(&self.servers[server]);
        let last = actions.len().saturating_sub(1);
        match key {
            Key::Up => {
                self.screen = Screen::Detail {
                    server,
                    action: action.saturating_sub(1),
                }
            }
            Key::Down => {
                self.screen = Screen::Detail {
                    server,
                    action: (action + 1).min(last),
                }
            }
            Key::Enter => match actions.get(action) {
                Some(Action::Login(scope)) => {
                    return Outcome::Login {
                        server: self.servers[server].name.clone(),
                        scope: *scope,
                    }
                }
                Some(Action::Back) | None => self.screen = Screen::List,
            },
            Key::Left | Key::Cancel | Key::Backspace => self.screen = Screen::List,
            Key::Interrupt => return Outcome::Cancelled,
            Key::Right | Key::PageUp | Key::PageDown | Key::Char(_) => {}
        }
        Outcome::Continue
    }
}
