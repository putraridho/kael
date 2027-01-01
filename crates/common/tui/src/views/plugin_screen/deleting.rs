//! Deleting a plugin from the AIs that have it.

use kael_shared::domain::kbd::{cap, text};
use std::path::Path;

use kael_approval::domain::visible_text::visible;
use kael_backend::infrastructure::mcp_list::{Place, Provider};
use kael_backend::infrastructure::plugin_add::{can_be_another, keeps, KAELS};
use kael_backend::infrastructure::plugin_list::{Held, Listed, State, Why};

use super::adding::in_words;
use super::draw::{title, unread, Keys, Told};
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
    needed_by: Vec<String>,
}

/// What becomes of the files, and of the person's yes where there is one. A folder of theirs stays.
fn its_files(shelf: &Shelf, plugin: &Listed, from: &[Provider]) -> String {
    let goes = || plugin.held.iter().filter(|held| from.contains(&held.provider));
    let own: Option<String> = goes().find_map(|held| Some(visible(&held.own_folder()?.display().to_string())));
    let had_one = |held: &Held| held.waits.as_ref().is_some_and(|waits| matches!(waits.why, Why::Changed | Why::Python));
    let yes = if goes().any(|held| held.given.is_some() || had_one(held)) { ", and your yes to what it runs" } else { "" };
    match own {
        _ if goes().all(|held| held.files.is_none()) => format!("Its files are gone already{}.", if yes.is_empty() { "" } else { ". Your yes to what it ran goes" }),
        Some(folder) if goes().all(|held| held.own_folder().is_some()) => format!("The plugin goes{yes}, but not its files: {folder} is a folder of yours, and stays."),
        Some(folder) => format!("Its files go{yes}. {folder} is a folder of yours, and stays."),
        None => {
            let made_of = shelf.places.get(&plugin.name).filter(|place| Path::new(place).is_absolute() && goes().any(|held| held.from.as_deref() == Some(KAELS)));
            let stays = made_of.map(|folder| format!(" {} is a folder of yours, and stays.", visible(folder))).unwrap_or_default();
            format!("Its files go{yes}.{stays}")
        }
    }
}

/// What goes with a plugin.
/// `needed_by`: the plugins that need this one in Claude Code.
pub(super) fn what_goes(shelf: &Shelf, plugin: &Listed, from: &[Provider], needed_by: &[String]) -> String {
    let what = if plugin.pack.is_some() { "This deletes its folder from Kael.".to_string() } else { its_files(shelf, plugin, from) };
    let claudes = match (from.contains(&Provider::Claude), from.contains(&Provider::Grok)) {
        (true, true) => " Claude Code and Grok also delete the settings and the data that the plugin saved there.",
        (true, false) => " Claude Code also deletes the settings and the data that the plugin saved there.",
        (false, true) => " Grok also deletes the data that the plugin saved there.",
        (false, false) => "",
    };
    let later = if from.contains(&Provider::Claude) && plugin.by(Provider::Claude).is_some_and(|held| held.files.is_some()) { " Claude Code stops using its copy at once, and clears the files away later." } else { "" };
    let its = plugin.by(Provider::Claude).filter(|_| from.contains(&Provider::Claude) && plugin.place == Place::Everywhere).map(|held| &held.id);
    let has_its_own = |other: &Listed| other.place == Place::Project && other.by(Provider::Claude).is_some_and(|held| held.files.is_some() && Some(&held.id) == its);
    let here = if shelf.plugins.iter().any(has_its_own) { " This project's own copy stays in Claude Code." } else { "" };
    let again = if from.contains(&Provider::Antigravity) { "You can add it again, unless you made it yourself in Antigravity: then no copy is left." } else { "You can add it again." };
    let needy: Vec<&str> = needed_by.iter().map(String::as_str).filter(|_| from.contains(&Provider::Claude)).collect();
    let needy = match needy.as_slice() {
        [] => String::new(),
        [one] => format!(" {one} needs it there, and stops working."),
        several => format!(" {} need it there, and stop working.", in_words(several)),
    };
    let is_on = |provider: Provider| plugin.by(provider).is_some_and(|held| held.state == State::On);
    let still = if from.contains(&Provider::Grok) && !from.contains(&Provider::Claude) && is_on(Provider::Claude) { " Grok then uses Claude Code's, so it still has the plugin." } else { "" };
    let others: Vec<&str> = plugin.held.iter().filter(|held| !from.contains(&held.provider) && can_be_another(plugin, held)).map(|held| held.provider.name()).collect();
    let others = if others.is_empty() { String::new() } else { format!(" In {} it can be another plugin of the same name.", in_words(&others)) };
    let elsewhere: String = shelf.called_otherwise(plugin).into_iter().map(|(provider, name)| format!(" In {} it is called {name}, and stays there.", provider.name())).collect();
    let has_hooks = plugin.by(Provider::Codex).and_then(|held| held.files.as_ref()).is_some_and(|files| !files.parts.hooks.is_empty());
    let codexs = if has_hooks && from.contains(&Provider::Codex) { " Codex keeps its own yes to its hooks: for the same version it won't ask again." } else { "" };
    format!("{what}{claudes}{later}{here}{codexs}{needy}{still}{others}{elsewhere} {again}")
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
            is_on: (only.is_empty() && !can_be_another(plugin, held) || only.contains(&held.provider)) && id.is_none_or(|id| held.id.eq_ignore_ascii_case(id)),
            why_not: keeps(plugin, held),
        }).collect();
        let is_kaels = plugin.pack.is_some();
        let can_be = is_kaels || all.iter().any(|one| one.why_not.is_none());
        Self { ticks: Ticks::new(all), reader: Reader::default(), is_kaels, can_be, needed_by }
    }

    pub fn can_go(&self) -> bool {
        self.is_kaels || !self.ticks.ticked().is_empty()
    }

    pub fn draw(&self, (shelf, plugin): (&Shelf, &Listed), said: Told, at_work: Option<AtWork>, (width, height): (usize, usize), lk: &Look) -> Parts {
        let head = vec![menu_top(&format!("delete {}", title(shelf, plugin)), "", width, lk)];
        let yes = self.ticks.yes("delete it", "from", width);
        let hints = [self.can_go().then_some(("y", yes.as_str())), self.ticks.has_a_choice().then_some((text!(cap::LEFT_RIGHT, " ", cap::SPACE), "choose")), Some((cap::UP_DOWN, "scroll")), Some((cap::ESC, if self.can_be { "keep it" } else { "back" }))];
        let keys = Keys::new(hints, width, lk);
        let (room, said) = said.beside(height.saturating_sub(head.len() + 2 + keys.rows), &self.reader);
        let shown = self.reader.shown(|| self.page((shelf, plugin), width, lk), width, room, self.can_go().then_some("delete it"), lk);
        let keys = keys.shown(at_work, self.reader.is_read(), shown.is_cut, width, lk);
        Parts { head, body: shown.body, foot: std::iter::once(shown.under).chain(said).collect(), keys, ..Parts::default() }
    }

    fn page(&self, (shelf, plugin): (&Shelf, &Listed), width: usize, lk: &Look) -> Vec<String> {
        let mut rows = vec![String::new()];
        if !self.is_kaels {
            rows.push(section("delete it from", "", width, lk));
            rows.extend(self.ticks.rows(width, lk));
            rows.extend(unread(shelf, width, lk));
            rows.push(String::new());
        }
        if self.can_be {
            rows.extend(wrapped(&what_goes(shelf, plugin, &self.ticks.ticked(), &self.needed_by), width, |l| lk.ink(l)));
        }
        rows
    }
}
