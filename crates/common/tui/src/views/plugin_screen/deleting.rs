//! Deleting a plugin from the AIs that have it.

use kael_backend::infrastructure::mcp_list::Provider;
use kael_backend::infrastructure::plugin_add::keeps;
use kael_backend::infrastructure::plugin_list::Listed;

use super::adding::in_words;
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
    has_hooks: bool,
    needed_by: Vec<String>,
}

/// What goes with a plugin.
/// `needed_by`: the plugins that need this one in Claude Code.
/// `has_hooks`: Codex has a yes of its own to them, which stays.
pub(super) fn what_goes(is_kaels: bool, from: &[Provider], has_hooks: bool, needed_by: &[String]) -> String {
    let what = if is_kaels { "This deletes its folder from Kael." } else { "Its files go, and your yes to what it runs." };
    let claudes = if from.contains(&Provider::Claude) { " Claude Code also deletes the settings and the data that the plugin saved there." } else { "" };
    let codexs = if has_hooks && from.contains(&Provider::Codex) { " Codex keeps its own yes to its hooks: with the same ones it won't ask again." } else { "" };
    let others: Vec<&str> = needed_by.iter().map(String::as_str).filter(|_| from.contains(&Provider::Claude)).collect();
    let others = match others.as_slice() {
        [] => String::new(),
        [one] => format!(" {one} needs it there, and stops working."),
        several => format!(" {} need it there, and stop working.", in_words(several)),
    };
    format!("{what}{claudes}{codexs}{others} You can add it again.")
}

pub(super) fn has_hooks_in_codex(plugin: &Listed) -> bool {
    plugin.by(Provider::Codex).and_then(|held| held.files.as_ref()).is_some_and(|files| !files.parts.hooks.is_empty())
}

impl Deleting {
    /// `only`: the AIs that are ticked at first, where there are any, and `id`: what the person
    /// called it. Two AIs can have another plugin each under one name.
    pub fn of(plugin: &Listed, only: &[Provider], id: Option<&str>, needed_by: Vec<String>) -> Self {
        let id = id.filter(|id| plugin.held.iter().any(|held| held.id.eq_ignore_ascii_case(id)));
        let is_one = plugin.held.iter().all(|held| held.id == plugin.held[0].id);
        let all: Vec<Tick> = plugin.held.iter().map(|held| Tick {
            provider: held.provider,
            from: held.from.clone().filter(|_| !is_one),
            is_on: (only.is_empty() || only.contains(&held.provider)) && id.is_none_or(|id| held.id.eq_ignore_ascii_case(id)),
            why_not: keeps(plugin, held),
        }).collect();
        let is_kaels = plugin.pack.is_some();
        let can_be = is_kaels || all.iter().any(|one| one.why_not.is_none());
        Self { ticks: Ticks::new(all), reader: Reader::default(), is_kaels, can_be, has_hooks: has_hooks_in_codex(plugin), needed_by }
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
            rows.extend(wrapped(&what_goes(self.is_kaels, &self.ticks.ticked(), self.has_hooks, &self.needed_by), width, |l| lk.ink(l)));
        }
        rows
    }
}
