//! Deleting a plugin from the AIs that have it.

use kael_backend::infrastructure::mcp_list::Provider;
use kael_backend::infrastructure::plugin_add::{is_the_same, keeps};
use kael_backend::infrastructure::plugin_list::{Held, Listed};

use super::draw::{title, Keys};
use super::reader::Reader;
use super::ticks::{Tick, Ticks};
use super::{AtWork, Shelf};
use crate::render::look::{menu_top, section, Look};
use crate::views::page::{wrapped, Parts};

pub(super) struct Deleting {
    pub ticks: Ticks,
    pub reader: Reader,
    is_kaels: bool,
    /// Kael can delete a copy of it.
    can_be: bool,
}

/// What goes with a plugin.
pub(super) fn what_goes(is_kaels: bool, from: &[Provider]) -> String {
    let what = if is_kaels { "This deletes its folder from Kael." } else { "Its files go, and your yes to what it runs." };
    let claudes = if from.contains(&Provider::Claude) { " Claude Code also deletes the settings and the data that the plugin saved there." } else { "" };
    let again = if from.contains(&Provider::Antigravity) { "You can add it again, unless you made it yourself in Antigravity: then no copy is left." } else { "You can add it again." };
    format!("{what}{claudes} {again}")
}

impl Deleting {
    /// `only`: the AIs that are ticked at first, where there are any, and `id`: what the person
    /// called it. Two AIs can have another plugin each under one name.
    pub fn of(plugin: &Listed, only: &[Provider], id: Option<&str>) -> Self {
        let id = id.filter(|id| plugin.held.iter().any(|held| held.id.eq_ignore_ascii_case(id)));
        let is_one = plugin.held.iter().all(|held| held.id == plugin.held[0].id);
        let is_another = |held: &Held| !held.id.contains('@') && !plugin.held.iter().all(|other| other.provider == held.provider || other.through_claude || is_the_same(held, other));
        let all: Vec<Tick> = plugin.held.iter().map(|held| Tick {
            provider: held.provider,
            from: held.from.clone().filter(|_| !is_one),
            is_on: (only.is_empty() && !is_another(held) || only.contains(&held.provider)) && id.is_none_or(|id| held.id.eq_ignore_ascii_case(id)),
            why_not: keeps(plugin, held),
        }).collect();
        let is_kaels = plugin.pack.is_some();
        let can_be = is_kaels || all.iter().any(|one| one.why_not.is_none());
        Self { ticks: Ticks::new(all), reader: Reader::default(), is_kaels, can_be }
    }

    pub fn can_go(&self) -> bool {
        self.is_kaels || !self.ticks.ticked().is_empty()
    }

    pub fn draw(&self, (shelf, plugin): (&Shelf, &Listed), said: Vec<String>, at_work: Option<AtWork>, (width, height): (usize, usize), lk: &Look) -> Parts {
        let head = vec![menu_top(&format!("delete {}", title(shelf, plugin)), "", width, lk)];
        let yes = self.ticks.yes("delete it", "from", width);
        let hints = [self.can_go().then_some(("y", yes.as_str())), self.ticks.has_a_choice().then_some(("←→ space", "choose")), Some(("↑↓", "scroll")), Some(("esc", if self.can_be { "keep it" } else { "back" }))];
        let keys = Keys::new(hints, width, lk);
        let room = height.saturating_sub(head.len() + 2 + keys.rows + said.len());
        let shown = self.reader.shown(|| self.page(width, lk), width, room, self.can_go().then_some("delete it"), lk);
        let keys = keys.shown(at_work, self.reader.is_read(), shown.is_cut, width, lk);
        Parts { head, body: shown.body, foot: std::iter::once(shown.under).chain(said).collect(), keys, ..Parts::default() }
    }

    fn page(&self, width: usize, lk: &Look) -> Vec<String> {
        let mut rows = vec![String::new()];
        if !self.is_kaels {
            rows.push(section("delete it from", "", width, lk));
            rows.extend(self.ticks.rows(width, lk));
            rows.push(String::new());
        }
        if self.can_be {
            rows.extend(wrapped(&what_goes(self.is_kaels, &self.ticks.ticked()), width, |l| lk.ink(l)));
        }
        rows
    }
}
