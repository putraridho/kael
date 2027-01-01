//! The page that brings a plugin to its newest version: what changes, and then all of the new one.

use kael_shared::domain::kbd::{cap, text};
use std::path::Path;

use kael_approval::domain::visible_text::visible;
use kael_backend::infrastructure::mcp_list::Provider;
use kael_backend::infrastructure::plugin_add::{is_the_one, ToUpdate, Update};
use kael_backend::infrastructure::plugin_list::Held;

use super::adding::{in_words, page, what};
use super::draw::{caps_first, facts, unread, Keys, Told};
use super::reader::Reader;
use super::ticks::{Tick, Ticks};
use super::{AtWork, Job, Pause, Shelf};
use crate::render::look::{keys, menu_top, section, Look};
use crate::views::page::{wrapped, Parts};

/// The most files that are named, but for those that a command names: all of them are.
const MOST_FILES: usize = 6;

pub(super) struct Updating {
    name: String,
    asked: Option<Job<Result<ToUpdate, String>>>,
    pub newest: Option<Box<ToUpdate>>,
    error: Option<String>,
    pub ticks: Ticks,
    pub reader: Reader,
    /// Since the plugin came: nobody can have read it at once.
    pub pause: Pause,
    /// Its files are others now than the ones on the page, so a yes to that updates nothing.
    pub is_old: bool,
}

/// Those of `newest` that `only` names, or all, but for one that can be another plugin.
pub(super) fn first_ticked(newest: &ToUpdate, only: &[Provider]) -> Vec<Provider> {
    newest.of.iter().filter(|one| one.why_not.is_none() && (only.contains(&one.was.provider) || only.is_empty() && !one.can_be_another)).map(|one| one.was.provider).collect()
}

/// What there is to know besides, for those that can be updated and where all are the newest.
fn notes(newest: &ToUpdate) -> Vec<String> {
    let others: Vec<&str> = newest.of.iter().filter(|one| one.can_be_another && one.why_not.is_none()).map(|one| one.was.provider.name()).collect();
    let others = (!others.is_empty()).then(|| format!("In {} it can be another plugin of the same name, which this one would take the place of.", in_words(&others)));
    others.into_iter().chain(newest.notes.iter().cloned()).collect()
}

impl Updating {
    pub fn asked(name: &str, asked: Job<Result<ToUpdate, String>>) -> Self {
        Self { name: name.into(), asked: Some(asked), newest: None, error: None, ticks: Ticks::default(), reader: Reader::default(), pause: Pause::default(), is_old: false }
    }

    pub fn waiting(&self) -> bool {
        self.asked.is_some()
    }

    pub fn poll(&mut self, only: &[Provider]) {
        match Job::take(&mut self.asked) {
            None => {}
            Some(Some(Ok(newest))) => {
                let on = first_ticked(&newest, only);
                self.ticks = Ticks::new(newest.of.iter().map(|one| Tick { provider: one.was.provider, from: None, is_on: on.contains(&one.was.provider), why_not: one.why_not.clone() }));
                (self.newest, self.pause) = (Some(Box::new(newest)), Pause::default());
            }
            Some(Some(Err(why))) => self.error = Some(why),
            Some(None) => self.error = Some("something went wrong. Try again".into()),
        }
    }

    /// After an update that didn't work in all of them: `None` where each has it. `now`: what the AIs have.
    pub fn with_what_is_left(mut self, now: &[Held]) -> Option<Self> {
        let newest = self.newest.as_mut()?;
        newest.keep_those(|was| now.iter().any(|held| held.provider == was.provider && held.id == was.id && is_the_one(held, was)));
        self.reader.turned();
        let on = self.ticks.ticked();
        self.ticks = Ticks::new(newest.of.iter().map(|one| Tick { provider: one.was.provider, from: None, is_on: on.contains(&one.was.provider), why_not: one.why_not.clone() }));
        newest.of.iter().any(|one| one.why_not.is_none()).then_some(self)
    }

    pub fn can_go(&self) -> bool {
        self.newest.is_some() && !self.is_old && !self.ticks.ticked().is_empty()
    }

    pub fn draw(&self, shelf: &Shelf, said: Told, at_work: Option<AtWork>, (width, height): (usize, usize), lk: &Look) -> Parts {
        let mut head = vec![menu_top(&format!("update {}", visible(&self.name)), "", width, lk)];
        let Some(newest) = self.newest.as_ref().filter(|newest| !newest.of.is_empty()) else {
            let mut body = match &self.error {
                Some(why) => wrapped(&visible(&format!("✗ {}", caps_first(why))), width, |l| lk.alert(l)),
                None if self.newest.is_some() => wrapped(&self.newest.as_ref().map(|newest| is_new(&self.name, newest)).unwrap_or_default(), width, |l| lk.ink(l)),
                None => wrapped("Getting the newest version, to show you what changes. Nothing is updated yet…", width, |l| lk.faint(l)),
            };
            if self.newest.is_some() {
                body.extend(unread(shelf, width, lk));
            }
            return Parts { head, body, keys: vec![keys(&[(cap::ESC, "back")], width, lk)], ..Parts::default() };
        };
        head.push(section("update it in", "", width, lk));
        head.extend(self.ticks.rows(width, lk));
        head.push(String::new());
        let yes = self.ticks.yes("update it", "in", width);
        let hints = [self.can_go().then_some(("y", yes.as_str())), (!self.is_old && self.ticks.has_a_choice()).then_some((text!(cap::LEFT_RIGHT, " ", cap::SPACE), "choose")), Some((cap::UP_DOWN, "scroll")), Some((cap::ESC, "back"))];
        let keys = Keys::new(hints, width, lk);
        let (room, said) = said.beside(height.saturating_sub(head.len() + 2 + keys.rows), &self.reader);
        let shown = self.reader.shown(|| [unread(shelf, width, lk), text(newest, width, lk)].concat(), width, room, self.can_go().then_some("update it"), lk);
        let keys = keys.shown(at_work, self.reader.is_read(), shown.is_cut, width, lk);
        Parts { head, body: shown.body, foot: std::iter::once(shown.under).chain(said).collect(), keys, ..Parts::default() }
    }
}

pub(super) fn is_new(name: &str, newest: &ToUpdate) -> String {
    std::iter::once(format!("Every AI that has {} has its newest version.", visible(name))).chain(notes(newest)).collect::<Vec<_>>().join(" ")
}

/// What changes in one AI: a line that goes with `−`, one that comes with `+`.
fn changes(newest: &ToUpdate, one: &Update) -> Vec<String> {
    let new = newest.plugin.of.iter().find(|(provider, _)| *provider == one.was.provider).and_then(|(_, of)| of.as_ref().ok());
    let (mut rows, mut run) = (Vec::new(), Vec::new());
    if one.was.is_held_back() {
        rows.push(format!("Kael keeps {} off, because you haven't said yes to it as it is.{}", if one.was.version.is_empty() { "the one it has".to_string() } else { format!("version {}", one.was.version) }, if one.why_not.is_some() { "" } else { " So read all of the new version, and not only what changes." }));
    }
    if let Some(new) = new {
        let (old, now) = (one.was.files.as_ref().map(|files| facts(&files.parts)).unwrap_or_default(), facts(&new.files.parts));
        if new.version != one.was.version && !new.version.is_empty() {
            rows.push(if one.was.version.is_empty() { format!("version {}", new.version) } else { format!("version {} → {}", one.was.version, new.version) });
        }
        rows.extend(old.iter().filter(|fact| !now.contains(fact)).map(|fact| format!("− {fact}")));
        rows.extend(now.iter().filter(|fact| !old.contains(fact)).map(|fact| format!("+ {fact}")));
        run = old.into_iter().chain(now).filter(|fact| fact.contains(':')).collect();
    }
    match &one.files {
        Some(files) if files.is_empty() => {}
        Some(files) => {
            rows.push(format!("{} file{} changed: {}", files.len(), if files.len() == 1 { "" } else { "s" }, named(files, &run)));
        }
        None => rows.push("Kael can't tell which files change".into()),
    }
    rows
}

/// The files, first those that a line of `run` names.
fn named(files: &[String], run: &[String]) -> String {
    let is_run = |file: &&String| Path::new(file.as_str()).file_name().is_some_and(|name| run.iter().any(|fact| fact.contains(&*name.to_string_lossy())));
    let (first, others): (Vec<&String>, Vec<&String>) = files.iter().partition(is_run);
    let most = MOST_FILES.max(first.len());
    let more = files.len().saturating_sub(most);
    let named = first.into_iter().chain(others).take(most).cloned().collect::<Vec<_>>().join(", ");
    if more > 0 { format!("{named} and {more} more") } else { named }
}

/// What changes, and then all of the new version for the AIs that can get it: the yes is for that. Nothing is hidden.
pub(super) fn text(newest: &ToUpdate, width: usize, lk: &Look) -> Vec<String> {
    let mut all: Vec<(Vec<&str>, Vec<String>)> = Vec::new();
    for one in &newest.of {
        let changes = changes(newest, one);
        match all.iter_mut().find(|(_, other)| *other == changes) {
            Some((names, _)) => names.push(one.was.provider.name()),
            None => all.push((vec![one.was.provider.name()], changes)),
        }
    }
    let mut rows = Vec::new();
    for (names, changes) in &all {
        rows.push(section("what changes", &if all.len() > 1 { in_words(names) } else { String::new() }, width, lk));
        rows.extend(changes.iter().flat_map(|change| wrapped(&visible(change), width, |l| match () {
            () if change.starts_with('+') => lk.decide(l),
            () if change.starts_with('−') => lk.faint(l),
            () => lk.ink(l),
        })));
        rows.push(String::new());
    }
    let notes = notes(newest);
    if !notes.is_empty() {
        rows.extend(notes.iter().flat_map(|note| wrapped(&visible(note), width, |l| lk.secondary(l))));
        rows.push(String::new());
    }
    rows.push(section("the new version", "", width, lk));
    rows.extend(what(&newest.plugin, width, lk));
    rows.push(String::new());
    let theirs: Vec<Provider> = newest.of.iter().map(|one| one.was.provider).collect();
    let when = if newest.of.iter().all(|one| one.why_not.is_some()) { "In the new version" } else { "Once updated" };
    rows.extend(page(&newest.plugin, &theirs, when, width, lk));
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_changed_file_that_a_command_names_is_always_named() {
        let files = |names: &[&str]| names.iter().map(ToString::to_string).collect::<Vec<_>>();
        let run = files(&["hook SessionStart: sh ${CLAUDE_PLUGIN_ROOT}/bin/run.sh"]);
        let many = files(&["a1.txt", "a2.txt", "a3.txt", "a4.txt", "a5.txt", "a6.txt", "a7.txt", "bin/run.sh"]);
        assert_eq!(named(&many, &run), "bin/run.sh, a1.txt, a2.txt, a3.txt, a4.txt, a5.txt and 2 more");
        let eight = [run.clone(), many.iter().map(|file| format!("hook Stop: sh {file}")).collect()].concat();
        assert_eq!(named(&many, &eight), many.join(", "));
        assert_eq!(named(&files(&["b", "a"]), &[]), "b, a");
    }
}
