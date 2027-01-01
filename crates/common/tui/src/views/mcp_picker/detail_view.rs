use kael_shared::domain::kbd::cap;
use super::{in_a_row, cell, clean, fit, mark, tone, word, Action, McpPicker, Part};
use crate::render::look::{dashed, key_rows, list_row, menu_top, section, Look, Role};
use crate::render::{display_width, wrap_to_width, Style};
use kael_backend::infrastructure::mcp_list::{Held, Listed, Place, Provider};
use kael_backend::infrastructure::mcp_server::McpHealth;

/// How wide the state's column of a card is: its longest word.
const STATE: usize = 14;

pub fn title(place: Place) -> &'static str {
    match place {
        Place::Everywhere => "all my projects",
        Place::Project => "this project",
        Place::Plugin => "from a plugin",
        Place::ClaudeAi => "from claude.ai",
        Place::Kael => "built in",
    }
}

impl McpPicker {
    /// A server's card: `━━ LUNA ─── all my projects`, where it points, how each provider has
    /// it, and what can be done, the sign-ins as `▸` rows.
    pub(super) fn render_detail(&self, server: usize, action: usize, width: usize, most: usize, style: Style) -> Vec<String> {
        let lk = Look::new(style);
        let s = &self.list[server];
        let top = vec![menu_top(&clean(&s.name), title(s.place), width, &lk)];
        let target = if s.held.is_empty() { Vec::new() } else { wrap_to_width(&clean(s.target()), width) };
        let target = std::iter::once(String::new()).chain(target.iter().map(|line| lk.secondary(line))).collect();
        let mut providers = Vec::new();
        if !s.held.is_empty() {
            providers.extend([String::new(), section("providers", "", width, &lk)]);
            for provider in &self.around.providers {
                match s.by(*provider) {
                    Some(held) => providers.extend(self.provider_rows(s, held, width, &lk)),
                    None if s.place.is_a_file() || s.place == Place::Plugin => providers.extend(self.without_it(s, *provider, width, &lk)),
                    None => {}
                }
            }
        }
        let mut actions = vec![section("actions", "", width, &lk)];
        for (i, a) in self.actions(s).iter().enumerate() {
            let text = match a {
                Action::Login(provider) => format!("Log in with {}", provider.name()),
                Action::Edit => "Edit, or add it to more providers".to_string(),
                Action::Delete => "Delete".to_string(),
                Action::Plugin => "Open its plugin, to turn it off, update it or delete it".to_string(),
                Action::Back => "Back".to_string(),
            };
            actions.push(list_row(i == action, &text, width, &lk));
        }
        let mut help: Vec<String> = self.what_to_do(s).iter().flat_map(|line| wrap_to_width(line, width)).map(|line| lk.faint(&line)).collect();
        if !help.is_empty() {
            help.insert(0, dashed(width, &lk));
        }
        let gap = || vec![String::new()];
        let end = key_rows(&[(cap::UP_DOWN, "choose"), (cap::ENTER, "run"), (cap::ESC, "back")], width, &lk);
        fit(vec![Part(0, top), Part(1, target), Part(2, providers), Part(4, gap()), Part(0, actions), Part(3, help), Part(4, gap()), Part(0, end)], most)
    }

    pub(super) fn provider_width(&self) -> usize {
        self.around.providers.iter().map(|p| p.name().len()).max().unwrap_or(0)
    }

    /// `  ✗ claude   failed   ~/.claude.json`, and under it what else there is to say of it.
    fn provider_rows(&self, s: &Listed, held: &Held, width: usize, lk: &Look) -> Vec<String> {
        let (role, state) = if held.hidden.is_some() { (Role::Faint, "not used") } else { (tone(&held.health, true), word(&held.health)) };
        let row = format!("  {} {}  {}", lk.paint(role, mark(held)), lk.secondary(&cell(held.provider.name(), self.provider_width())), lk.paint(role, &cell(state, STATE)));
        let file = held.file.as_ref().map(|_| self.file(held)).unwrap_or_default();
        let mut rows = self.beside(row, &file, width, lk);
        if held.target != s.target() {
            rows.extend(self.under(&held.target, Role::Secondary, width, lk));
        }
        if let McpHealth::Failed(why) = &held.health {
            rows.extend(self.under(why, Role::Faint, width, lk));
        }
        if let Some(why) = held.hidden {
            rows.extend(self.under(why, Role::Faint, width, lk));
        }
        rows
    }

    /// `  – grok   not added`. Grok reads Claude's settings as well as its own.
    fn without_it(&self, s: &Listed, provider: Provider, width: usize, lk: &Look) -> Vec<String> {
        let row = format!("  {} {}", lk.faint("–"), lk.faint(&format!("{}  {}", cell(provider.name(), self.provider_width()), cell("not added", STATE))));
        let too = s.place.is_a_file() && provider == Provider::Grok && s.by(Provider::Claude).is_some();
        self.beside(row, if too { "but it also reads Claude's" } else { "" }, width, lk)
    }

    /// `more` after a provider's row, or under it where it does not fit.
    fn beside(&self, row: String, more: &str, width: usize, lk: &Look) -> Vec<String> {
        let used = self.provider_width() + STATE + 8;
        if more.is_empty() || used + display_width(more) <= width {
            return vec![format!("{row}  {}", lk.faint(more))];
        }
        std::iter::once(row).chain(self.under(more, Role::Faint, width, lk)).collect()
    }

    pub(super) fn under(&self, text: &str, role: Role, width: usize, lk: &Look) -> Vec<String> {
        let indent = self.provider_width() + 6;
        wrap_to_width(&clean(text), width.saturating_sub(indent).max(12)).iter().map(|line| format!("{}{}", " ".repeat(indent), lk.paint(role, line))).collect()
    }

    /// What the person can do about the server that the card has no row for.
    fn what_to_do(&self, s: &Listed) -> Vec<String> {
        let name = clean(&crate::command::as_typed(&s.name));
        match s.place {
            Place::ClaudeAi => return vec!["Change it in your connector settings on claude.ai".into()],
            Place::Kael => return vec!["It lets the lead model hand work to other providers. /agents off turns it off".into()],
            Place::Everywhere | Place::Project | Place::Plugin => {}
        }
        let mut lines = Vec::new();
        if s.held.iter().any(|held| held.health == McpHealth::NeedsApproval && held.hidden.is_none()) {
            lines.push(format!("It came with this project and runs on your computer. See what it runs, and say yes: /mcp approve {name}"));
        }
        let files: Vec<String> = self.stays(s).map(|held| self.file(held)).collect();
        if self.removable(s).next().is_none() && s.held.iter().any(|held| held.file.is_some()) {
            lines.push("To change it or take it out, edit the file above".into());
        } else if !files.is_empty() {
            lines.push(format!("Kael can't change {}: take it out there by hand", in_a_row(&files)));
        }
        let silent: Vec<&str> = [(Provider::Antigravity, "Antigravity"), (Provider::Grok, "Grok")].into_iter().filter(|(provider, _)| s.by(*provider).is_some()).map(|(_, name)| name).collect();
        if !silent.is_empty() {
            lines.push(format!("{} {} tell Kael how a server is doing", silent.join(" and "), if silent.len() > 1 { "don't" } else { "doesn't" }));
        }
        if s.place == Place::Project && s.by(Provider::Grok).is_some() {
            lines.push("Grok starts it only in a folder that you trust in Grok".into());
        }
        lines
    }
}
