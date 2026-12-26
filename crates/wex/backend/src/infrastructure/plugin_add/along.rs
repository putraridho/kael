//! What else changed in Claude Code while it added a plugin. For all projects each other plugin is to be
//! as it was before, whatever the project in the folder says of it: what Claude Code gets or turns on
//! along with the one that the person read goes again, and what somebody did in the same moment is named.

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Instant;

use serde_json::Value;

use super::change::Has;
use super::{own_command, Stop, PATIENCE};
use crate::infrastructure::mcp_list::Provider;
use crate::infrastructure::plugin_list::{expect, forget, switches, For, Sources, Yeses};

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
    /// Those of them that the person has said no yes to as they are.
    unread: Vec<String>,
}

fn ids(changes: &[Change], kind: Kind) -> String {
    changes.iter().filter(|change| change.kind == kind).map(|change| change.id.as_str()).collect::<Vec<_>>().join(", ")
}

/// Whether the person said yes to one for all projects, as it is `now`.
fn has_a_yes<'a>(from: &Sources, now: &'a Has) -> impl Fn(&Change) -> bool + 'a {
    let yeses = from.with_the_yeses_of_now().yeses;
    move |change| now.own(&change.id).and_then(|held| held.files.clone()).is_some_and(|mut files| {
        files.look_at_all(Instant::now() + PATIENCE);
        yeses.has(For::Everywhere, Provider::Claude, &change.id, &files)
    })
}

impl Along {
    pub(super) fn with(from: &Sources, before: &Has, now: &Has, id: &str) -> Self {
        let changes = now.standing.new_since(&before.standing, id);
        if changes.is_empty() {
            return Self::default();
        }
        let needed = now.own(id).and_then(|_| now.all_needed(from, id));
        let has_a_yes = has_a_yes(from, now);
        let (with_it, by_chance): (Vec<Change>, Vec<Change>) = changes.into_iter().partition(|change| !(change.kind == Kind::Came && has_a_yes(change)) && needed.as_ref().is_none_or(|needed| needed.contains(&change.id)));
        let unread = by_chance.iter().filter(|change| !has_a_yes(change)).map(|change| change.id.clone()).collect();
        Self { with_it, by_chance, unread }
    }

    /// All that is new, where the plugin `id` needs none of it: another one can have taken its place.
    pub(super) fn by_chance(from: &Sources, before: &Has, now: &Has, id: &str) -> Self {
        if before.unread.is_some() || now.unread.is_some() {
            return Self::default();
        }
        let by_chance = now.standing.new_since(&before.standing, id);
        let has_a_yes = has_a_yes(from, now);
        let unread = by_chance.iter().filter(|change| !has_a_yes(change)).map(|change| change.id.clone()).collect();
        Self { by_chance, unread, ..Self::default() }
    }

    /// Have those that nobody read wait for a yes, whoever added them.
    pub(super) fn hold(&self, user: &Path) -> Result<(), String> {
        let has_a_line = Yeses::of(Some(user), Path::new("/"));
        self.unread.iter().filter(|id| !has_a_line.was_given(For::Everywhere, Provider::Claude, id)).try_for_each(|id| expect(user, Provider::Claude, id))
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
            let _ = own_command::turn_off(&from.dir, CLAUDE, id, &Stop::default());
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

    /// `done`, with what else is another way now. `what`: what was done, such as "added".
    pub(super) fn said_with(&self, what: &str, done: Result<(), String>) -> Result<(), String> {
        let (came, turned_on) = (ids(&self.by_chance, Kind::Came), ids(&self.by_chance, Kind::TurnedOn));
        let held = (!self.unread.is_empty()).then(|| "Kael keeps off what you haven't read until you say yes to it".to_string());
        let one = |ids: String, verb: &str, did: &str| (!ids.is_empty()).then(|| format!("Claude Code {verb} {ids} in the same moment. If you didn't {did} yourself, look at it in /plugins"));
        let more = [one(came, "got", "add that"), one(turned_on, "turned on", "do that"), held].into_iter().flatten().collect::<Vec<_>>().join(". ");
        match done {
            done if more.is_empty() => done,
            Ok(()) => Err(format!("it is {what}, but {more}")),
            Err(why) => Err(format!("{why}. {more}")),
        }
    }
}
