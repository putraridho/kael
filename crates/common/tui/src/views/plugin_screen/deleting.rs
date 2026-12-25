//! Deleting a plugin from the AIs that have it.

use kael_approval::domain::visible_text::visible;
use kael_backend::infrastructure::mcp_list::Provider;
use kael_backend::infrastructure::plugin_add::keeps;
use kael_backend::infrastructure::plugin_list::Listed;

use super::reader::Reader;
use super::ticks::Ticks;
use crate::render::look::{keys, menu_top, section, Look};
use crate::views::page::{wrapped, Parts};

pub(super) struct Deleting {
    pub ticks: Ticks,
    pub reader: Reader,
    is_kaels: bool,
    /// Kael can delete a copy of it.
    can_be: bool,
}

impl Deleting {
    pub fn of(plugin: &Listed, only: &[Provider]) -> Self {
        let all: Vec<_> = plugin.held.iter().map(|held| (held.provider, keeps(plugin, held))).collect();
        let is_kaels = plugin.pack.is_some();
        let can_be = is_kaels || all.iter().any(|(_, why_not)| why_not.is_none());
        Self { ticks: Ticks::new(all, only), reader: Reader::default(), is_kaels, can_be }
    }

    pub fn can_go(&self) -> bool {
        self.is_kaels || !self.ticks.ticked().is_empty()
    }

    pub fn draw(&self, plugin: &Listed, said: Vec<String>, is_under_way: bool, (width, height): (usize, usize), lk: &Look) -> Parts {
        let head = vec![menu_top(&format!("delete {}", visible(&plugin.name)), "", width, lk)];
        let room = height.saturating_sub(head.len() + 3 + said.len());
        let shown = self.reader.shown(|| self.page(width, lk), width, room, self.can_go().then_some("delete it"), lk);
        let yes = self.ticks.yes("delete it", "from", width);
        let mut hints = vec![("esc", if self.can_be { "keep it" } else { "back" })];
        hints.extend((self.can_go() && !is_under_way && self.reader.is_read()).then_some(("y", yes.as_str())));
        hints.extend((self.ticks.has_a_choice() && !is_under_way).then_some(("←→ space", "choose")));
        hints.extend(shown.is_cut.then_some(("↑↓", "scroll")));
        Parts { head, body: shown.body, foot: std::iter::once(shown.under).chain(said).collect(), keys: keys(&hints, width, lk), ..Parts::default() }
    }

    fn page(&self, width: usize, lk: &Look) -> Vec<String> {
        let mut rows = vec![String::new()];
        if !self.is_kaels {
            rows.push(section("delete it from", "", width, lk));
            rows.extend(self.ticks.rows(width, lk));
            rows.push(String::new());
        }
        if self.can_be {
            let mut what = if self.is_kaels { "This deletes its folder from Kael.".to_string() } else { "Its files go, and your yes to what it runs.".to_string() };
            if self.ticks.ticked().contains(&Provider::Claude) {
                what.push_str(" Claude Code also deletes the settings and the data that the plugin saved there.");
            }
            what.push_str(" You can add it again.");
            rows.extend(wrapped(&what, width, |l| lk.ink(l)));
        }
        rows
    }
}
