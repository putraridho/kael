//! What else changed in Claude Code while it added a plugin, updated one or turned one on. For all projects each other plugin is to be
//! as it was before, whatever the project in the folder says of it: what Claude Code gets or turns on
//! along with the one that the person read goes again, and what somebody did in the same moment is named.

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Instant;

use serde_json::Value;

use super::change::Has;
use super::{own_command, Stop, PATIENCE};
use crate::infrastructure::mcp_list::Provider;
use crate::infrastructure::plugin_list::{expect, forget, switches, For, Sources};

/// Where a plugin stands for all projects.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Stand {
    is_installed: bool,
    is_on: bool,
}

/// Each plugin that the person's own settings or the list of what is installed names.
#[derive(Debug, Default)]
pub(super) struct Standing(BTreeMap<String, Stand>);

impl Standing {
    /// `settings` and `installed`: the two files of Claude Code's.
    pub(super) fn read(settings: &Value, installed: &Value) -> Self {
        let mut all: BTreeMap<String, Stand> = switches(settings).into_iter().map(|(id, is_on)| (id, Stand { is_installed: false, is_on })).collect();
        let is_for_all = |installs: &Value| installs.as_array().is_some_and(|installs| installs.iter().any(|install| !install["projectPath"].is_string()));
        for (id, _) in installed["plugins"].as_object().into_iter().flatten().filter(|(_, installs)| is_for_all(installs)) {
            all.entry(id.clone()).or_default().is_installed = true;
        }
        Self(all)
    }

    pub(super) fn names(&self, id: &str) -> bool {
        self.0.contains_key(id)
    }

    fn of(&self, id: &str) -> Stand {
        self.0.get(id).copied().unwrap_or_default()
    }

    /// The plugins that are there or on now and weren't before, but for `id`.
    fn new_since(&self, before: &Self, id: &str) -> Vec<Change> {
        let changed = self.0.iter().filter(|(other, _)| *other != id).filter_map(|(other, now)| {
            let was = before.of(other);
            let kind = match () {
                () if was.is_on => return None,
                () if now.is_installed && !was.is_installed => Kind::Came,
                () if now.is_on => Kind::TurnedOn,
                () => return None,
            };
            Some(Change { id: other.clone(), kind })
        });
        changed.collect()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Came,
    /// It was there, and the person had it off.
    TurnedOn,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Change {
    id: String,
    kind: Kind,
}

/// What changed along with the plugin that was added.
#[derive(Debug, Default)]
pub(super) struct Along {
    /// Through it, or nobody can tell.
    with_it: Vec<Change>,
    /// It doesn't need these, or the person said yes to them as they are, for all projects.
    by_chance: Vec<Change>,
}

fn ids(changes: &[Change], kind: Kind) -> String {
    changes.iter().filter(|change| change.kind == kind).map(|change| change.id.as_str()).collect::<Vec<_>>().join(", ")
}

impl Along {
    pub(super) fn with(from: &Sources, before: &Has, now: &Has, id: &str) -> Self {
        let changes = now.standing.new_since(&before.standing, id);
        if changes.is_empty() {
            return Self::default();
        }
        let needed = now.own(id).and_then(|_| now.all_needed(from, id));
        let yeses = from.with_the_yeses_of_now().yeses;
        let has_a_yes = |change: &Change| change.kind == Kind::Came && now.own(&change.id).and_then(|held| held.files.clone()).is_some_and(|mut files| {
            files.look_at_all(Instant::now() + PATIENCE);
            yeses.has(For::Everywhere, Provider::Claude, &change.id, &files)
        });
        let (with_it, by_chance) = changes.into_iter().partition(|change| !has_a_yes(change) && needed.as_ref().is_none_or(|needed| needed.contains(&change.id)));
        Self { with_it, by_chance }
    }

    pub(super) fn is_more(&self) -> bool {
        !self.with_it.is_empty()
    }

    /// What came with it, in a sentence without its end.
    pub(super) fn why(&self) -> String {
        let (came, turned_on) = (ids(&self.with_it, Kind::Came), ids(&self.with_it, Kind::TurnedOn));
        let got = format!("it got other plugins along with it, which you haven't read ({came})");
        match (came.is_empty(), turned_on.is_empty()) {
            (_, true) => got,
            (true, _) => format!("it turned on other plugins along with it, which were off ({turned_on})"),
            _ => format!("{got}, and it turned on others, which were off ({turned_on})"),
        }
    }

    /// What Kael did about it, after "Kael". `is_only_these`: the plugin that was added isn't there.
    pub(super) fn undone(&self, is_only_these: bool) -> String {
        let deleted = self.with_it.iter().filter(|change| change.kind == Kind::Came).count() + usize::from(!is_only_these);
        let has_turned_on = self.with_it.iter().any(|change| change.kind == Kind::TurnedOn);
        match deleted {
            0 => "turned them off again".into(),
            _ => format!("deleted {} there again{}", if deleted > 1 { "them all" } else { "it" }, if has_turned_on { " and turned the others off" } else { "" }),
        }
    }

    /// How Kael tried to undo it.
    pub(super) fn undoing(&self) -> &'static str {
        if self.with_it.iter().any(|change| change.kind == Kind::TurnedOn) { "delete or turn off" } else { "delete" }
    }

    pub(super) fn first(&self) -> &'static str {
        if self.with_it.iter().any(|change| change.kind == Kind::Came) { ". Add those first" } else { ". Turn those on first" }
    }

    /// Have each that came with it be as it was `before`. What isn't is named in the answer, with whether
    /// Kael keeps it off. Claude Code turns one off only once nothing that is on needs it, so the plugin
    /// that was added goes before.
    /// FOUND with claude 2.1.358 (2026-12-26).
    pub(super) fn undo(&self, from: &Sources, user: &Path, before: &Has, id: &str) -> (Vec<String>, bool) {
        const CLAUDE: Provider = Provider::Claude;
        let of = |kind: Kind| self.with_it.iter().filter(move |change| change.kind == kind).map(|change| change.id.as_str());
        let mut are_off = true;
        for id in of(Kind::Came) {
            are_off &= expect(user, CLAUDE, id).is_ok();
            let _ = own_command::uninstall(&from.dir, CLAUDE, id, true, &Stop::default());
        }
        for id in of(Kind::TurnedOn) {
            let _ = own_command::turn(&from.dir, CLAUDE, id, false, &Stop::default());
        }
        let now = Has::now(from, CLAUDE);
        let still = now.standing.new_since(&before.standing, id);
        let is_left = |change: &&Change| now.unread.is_some() || still.iter().any(|one| one.id == change.id);
        let (left, gone): (Vec<&Change>, Vec<&Change>) = self.with_it.iter().partition(is_left);
        for change in gone.iter().filter(|change| change.kind == Kind::Came) {
            let _ = forget(user, CLAUDE, &change.id);
        }
        are_off &= left.iter().all(|change| change.kind == Kind::Came);
        (left.into_iter().map(|change| change.id.clone()).collect(), are_off)
    }

    /// That Kael couldn't undo what is `left`, after "and".
    pub(super) fn not_undone(&self, left: &[String], are_off: bool, provider: Provider) -> String {
        let off = if are_off { "Kael keeps that off, but" } else { "Careful:" };
        format!("Kael couldn't {undo} {left} there again. {off} {name} itself uses it until you do that in {name}", undo = self.undoing(), left = left.join(", "), name = provider.name())
    }

    /// `done` with what came along with the plugin `id`, which stays there, once that is as it was `before`.
    pub(super) fn undone_after(&self, from: &Sources, user: &Path, before: &Has, id: &str, done: Result<(), String>, what: &str) -> Result<(), String> {
        if !self.is_more() {
            return done;
        }
        let said = done.err().unwrap_or_else(|| format!("it is {what}"));
        let (left, are_off) = self.undo(from, user, before, id);
        let then = if left.is_empty() { format!("so Kael {}{}", self.undone(true), self.first()) } else { format!("and {}", self.not_undone(&left, are_off, Provider::Claude)) };
        Err(format!("{said}. Still, {}, {then}", self.why()))
    }

    /// `done`, with what somebody did in the same moment. `what`: what was done, such as "added".
    pub(super) fn said_with(&self, what: &str, done: Result<(), String>) -> Result<(), String> {
        let (came, turned_on) = (ids(&self.by_chance, Kind::Came), ids(&self.by_chance, Kind::TurnedOn));
        let one = |ids: String, what: &str, did: &str| (!ids.is_empty()).then(|| format!("Claude Code {what} {ids} in the same moment. If you didn't {did} yourself, look at it in /plugins"));
        let more = [one(came, "got", "add that"), one(turned_on, "turned on", "do that")].into_iter().flatten().collect::<Vec<_>>().join(". ");
        match done {
            done if more.is_empty() => done,
            Ok(()) => Err(format!("it is {what}, but {more}")),
            Err(why) => Err(format!("{why}. {more}")),
        }
    }
}
