//! Turning a plugin on and off in the AIs that have it.

use kael_shared::domain::kbd::{cap, text};
use kael_backend::infrastructure::mcp_list::Provider;
use kael_backend::infrastructure::plugin_add::{is_on, stays_as_it_is};
use kael_backend::infrastructure::plugin_list::Listed;

use super::adding::in_words;
use super::draw::{title, unread, Keys, Told};
use super::reader::Reader;
use super::ticks::{Tick, Ticks};
use super::{AtWork, Shelf};
use crate::render::look::{menu_top, section, Look};
use crate::views::page::{wrapped, Parts};

/// What Grok's own command for it does besides.
pub const GROKS_COMMENTS: &str = "Grok writes its config.toml anew for that, and the comments in it go.";

pub(super) struct Switching {
    pub ticks: Ticks,
    pub reader: Reader,
}

impl Switching {
    /// `typed`: what was asked for already, in these AIs or in all of them.
    pub fn of(plugin: &Listed, have: &[Listed], typed: Option<(bool, &[Provider])>) -> Self {
        let wanted = |provider: &Provider| typed.filter(|(_, only)| only.is_empty() || only.contains(provider)).map(|(on, _)| on);
        let tick = |held: &kael_backend::infrastructure::plugin_list::Held| Tick { provider: held.provider, from: None, is_on: wanted(&held.provider).filter(|_| stays_as_it_is(plugin, held, have).is_none()).unwrap_or_else(|| is_on(held)), why_not: stays_as_it_is(plugin, held, have).map(|why| if held.through_claude && is_on(held) { format!("on, and {why}") } else { why }) };
        Self { ticks: Ticks::as_they_are(plugin.held.iter().map(tick)), reader: Reader::default() }
    }

    /// The AIs where it is to be another way than it is, and which.
    pub fn wanted(&self, plugin: &Listed, have: &[Listed]) -> Vec<(Provider, bool)> {
        let ticked = self.ticks.ticked();
        let can = plugin.held.iter().filter(|held| stays_as_it_is(plugin, held, have).is_none());
        can.map(|held| (held.provider, ticked.contains(&held.provider), is_on(held))).filter(|(_, wants, is)| wants != is).map(|(provider, wants, _)| (provider, wants)).collect()
    }

    pub fn draw(&self, (shelf, plugin): (&Shelf, &Listed), said: Told, at_work: Option<AtWork>, (width, height): (usize, usize), lk: &Look) -> Parts {
        let head = vec![menu_top(&format!("turn on or off {}", title(shelf, plugin)), "", width, lk)];
        let wanted = self.wanted(plugin, &shelf.plugins);
        let yes = said_of(&wanted);
        let hints = [(!wanted.is_empty()).then_some(("y", yes.as_str())), self.ticks.has_a_choice().then_some((text!(cap::LEFT_RIGHT, " ", cap::SPACE), "on or off")), Some((cap::UP_DOWN, "scroll")), Some((cap::ESC, "back"))];
        let keys = Keys::new(hints, width, lk);
        let (room, said) = said.beside(height.saturating_sub(head.len() + 2 + keys.rows), &self.reader);
        let shown = self.reader.shown(|| self.page(shelf, &wanted, width, lk), width, room, (!wanted.is_empty()).then_some("change it"), lk);
        let keys = keys.shown(at_work, self.reader.is_read(), shown.is_cut, width, lk);
        Parts { head, body: shown.body, foot: std::iter::once(shown.under).chain(said).collect(), keys, ..Parts::default() }
    }

    fn page(&self, shelf: &Shelf, wanted: &[(Provider, bool)], width: usize, lk: &Look) -> Vec<String> {
        let mut body = vec![String::new(), section("on in", "", width, lk)];
        body.extend(self.ticks.rows(width, lk));
        body.extend(unread(shelf, width, lk));
        body.push(String::new());
        body.extend(wrapped("This counts for all your projects. Off, it stays installed, and nothing of it runs.", width, |l| lk.ink(l)));
        if wanted.iter().any(|(provider, _)| *provider == Provider::Grok) {
            body.extend(wrapped(GROKS_COMMENTS, width, |l| lk.secondary(l)));
        }
        body
    }
}

/// `turn it on in claude and off in codex`.
pub(super) fn said_of(wanted: &[(Provider, bool)]) -> String {
    let of = |on: bool| wanted.iter().filter(|(_, wants)| *wants == on).map(|(provider, _)| provider.name()).collect::<Vec<_>>();
    let parts: Vec<String> = [("on", of(true)), ("off", of(false))].into_iter().filter(|(_, names)| !names.is_empty()).map(|(word, names)| format!("{word} in {}", in_words(&names))).collect();
    format!("turn it {}", parts.join(" and "))
}
