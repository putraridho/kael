//! Deleting a plugin from the AIs that have it.

use kael_backend::infrastructure::mcp_list::Provider;
use kael_backend::infrastructure::plugin_add::keeps;
use kael_backend::infrastructure::plugin_list::Listed;
use kael_approval::domain::visible_text::visible;

use super::ticks::Ticks;
use crate::render::look::{keys, menu_top, section, Look};
use crate::views::page::{wrapped, Parts};

pub(super) struct Deleting {
    pub ticks: Ticks,
    is_kaels: bool,
}

/// Whether Kael can delete any copy of `plugin`.
pub(super) fn can_be_deleted(plugin: &Listed) -> bool {
    plugin.pack.is_some() || plugin.held.iter().any(|held| keeps(plugin, held).is_none())
}

impl Deleting {
    pub fn of(plugin: &Listed) -> Self {
        Self { ticks: Ticks::new(plugin.held.iter().map(|held| (held.provider, keeps(plugin, held)))), is_kaels: plugin.pack.is_some() }
    }

    pub fn can_go(&self) -> bool {
        self.is_kaels || !self.ticks.ticked().is_empty()
    }

    pub fn draw(&self, plugin: &Listed, said: Vec<String>, is_under_way: bool, width: usize, lk: &Look) -> Parts {
        let name = visible(&plugin.name);
        let head = vec![menu_top(&format!("delete {name}"), "", width, lk), String::new()];
        let mut body = Vec::new();
        if !self.is_kaels {
            body.push(section("delete it from", "", width, lk));
            body.extend(self.ticks.rows(width, lk));
            body.push(String::new());
        }
        let mut what = if self.is_kaels { "This deletes its folder from Kael.".to_string() } else { "Its files go, and your yes to what it runs.".to_string() };
        if self.ticks.ticked().contains(&Provider::Claude) {
            what.push_str(" Claude Code also deletes the settings and the data that the plugin saved there.");
        }
        what.push_str(" You can add it again.");
        body.extend(wrapped(&what, width, |l| lk.ink(l)));
        let yes = if self.is_kaels { "delete it".to_string() } else { format!("delete it from {}", self.ticks.names()) };
        let mut hints = vec![("esc", "keep it")];
        hints.extend((self.can_go() && !is_under_way).then_some(("y", yes.as_str())));
        hints.extend((self.ticks.has_a_choice() && !is_under_way).then_some(("←→ space", "choose")));
        Parts { head, body, foot: said, keys: keys(&hints, width, lk), ..Parts::default() }
    }
}
