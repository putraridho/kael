//! What else changed in Claude Code while it added a plugin, updated one or turned one on. For all projects each other plugin is to be
//! as it was before, whatever the project in the folder says of it: what Claude Code gets or turns on
//! along with the one that the person read goes again, and what somebody did in the same moment is named.

use std::path::Path;
use std::time::Instant;

use super::change::Has;
use super::{own_command, Stop, PATIENCE};
use crate::infrastructure::mcp_list::Provider;
use crate::infrastructure::plugin_list::{expect, expect_unless_known, forget, Change, For, Kind, Sources};

/// What changed along with the plugin that was added.
#[derive(Debug, Default)]
pub(super) struct Along {
    /// Through it, or nobody can tell.
    with_it: Vec<Change>,
    /// It doesn't need these, or the person said yes to them as they are, for all projects.
    by_chance: Vec<Change>,
    /// The plugin itself isn't there.
    is_alone: bool,
    /// That one which Kael turns off again has another version now, each in a sentence.
    moved: Vec<String>,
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
        let changes: Vec<Change> = now.standing.new_since(&before.standing).into_iter().filter(|change| change.id != id).collect();
        if changes.is_empty() {
            return Self::default();
        }
        let needed = now.own(id).and_then(|_| now.all_needed(from, id));
        let has_a_yes = has_a_yes(from, now);
        let is_with_it = |change: &Change| change.kind != Kind::Fetched && !(change.kind == Kind::Came && has_a_yes(change)) && needed.as_ref().is_none_or(|needed| needed.contains(&change.id));
        let (with_it, by_chance): (Vec<Change>, Vec<Change>) = changes.into_iter().partition(is_with_it);
        let moved = |change: &Change| {
            let [was, is] = [before, now].map(|has| has.standing.of(&change.id).version.filter(|version| !version.is_empty()));
            was.zip(is).filter(|(was, is)| change.kind == Kind::TurnedOn && was != is).map(|(was, is)| format!("{} is {is} there now, and was {was}", change.id))
        };
        let unread = by_chance.iter().filter(|change| !has_a_yes(change)).map(|change| change.id.clone()).collect();
        Self { unread, moved: with_it.iter().filter_map(moved).collect(), with_it, by_chance, is_alone: now.own(id).is_none() }
    }

    /// All that is new, where the plugin `id` needs none of it: another one can have taken its place.
    pub(super) fn by_chance(from: &Sources, before: &Has, now: &Has, id: &str) -> Self {
        if !before.has_its_files || !now.has_its_files {
            return Self::default();
        }
        let by_chance: Vec<Change> = now.standing.new_since(&before.standing).into_iter().filter(|change| change.id != id).collect();
        let has_a_yes = has_a_yes(from, now);
        let unread = by_chance.iter().filter(|change| !has_a_yes(change)).map(|change| change.id.clone()).collect();
        Self { by_chance, unread, ..Self::default() }
    }

    /// Have those that nobody read wait for a yes, whoever added them.
    pub(super) fn hold(&self, user: &Path) -> Result<(), String> {
        self.unread.iter().try_for_each(|id| expect_unless_known(user, Provider::Claude, id))
    }

    pub(super) fn is_more(&self) -> bool {
        !self.with_it.is_empty()
    }

    /// The same, where the plugin isn't there any more by now.
    pub(super) fn without_it(self) -> Self {
        Self { is_alone: true, ..self }
    }

    /// What came with it, in a sentence without its end.
    pub(super) fn why(&self) -> String {
        let (came, turned_on) = (ids(&self.with_it, Kind::Came), ids(&self.with_it, Kind::TurnedOn));
        let (it, when) = if self.is_alone { ("Claude Code", "in the same moment") } else { ("it", "along with it") };
        let got = format!("{it} got other plugins {when}, which you haven't read ({came})");
        match (came.is_empty(), turned_on.is_empty()) {
            (_, true) => got,
            (true, _) => format!("{it} turned on other plugins {when}, which were off ({turned_on})"),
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
    /// that was added goes before, and the others are gone through again while one more goes off.
    /// FOUND with claude 2.1.358 (2026-12-26).
    pub(super) fn undo(&self, from: &Sources, user: &Path, before: &Has) -> (Vec<String>, bool) {
        const CLAUDE: Provider = Provider::Claude;
        let of = |kind: Kind| self.with_it.iter().filter(move |change| change.kind == kind).map(|change| change.id.as_str());
        let mut are_off = true;
        for id in of(Kind::Came) {
            are_off &= expect(user, CLAUDE, id).is_ok();
            let _ = own_command::uninstall(&from.dir, CLAUDE, id, true, &Stop::default());
        }
        let mut on: Vec<&str> = of(Kind::TurnedOn).collect();
        loop {
            let still_on: Vec<&str> = on.iter().copied().filter(|id| own_command::turn(&from.dir, CLAUDE, id, false, &Stop::default()).is_err()).collect();
            if still_on.is_empty() || still_on.len() == on.len() {
                break;
            }
            on = still_on;
        }
        let now = Has::now(from, CLAUDE);
        let still = now.standing.new_since(&before.standing);
        let is_left = |change: &&Change| now.unread.is_some() || still.iter().any(|one| one.id == change.id);
        let (left, gone): (Vec<&Change>, Vec<&Change>) = self.with_it.iter().partition(is_left);
        for change in gone.iter().filter(|change| change.kind == Kind::Came) {
            let _ = forget(user, CLAUDE, &change.id);
        }
        for change in left.iter().filter(|change| change.kind == Kind::TurnedOn) {
            are_off &= expect(user, CLAUDE, &change.id).is_ok();
        }
        (left.into_iter().map(|change| change.id.clone()).collect(), are_off)
    }

    /// That Kael couldn't undo what is `left`, after "and".
    pub(super) fn not_undone(&self, left: &[String], are_off: bool, provider: Provider) -> String {
        let off = if are_off { "Kael keeps that off, but" } else { "Careful:" };
        format!("Kael couldn't {undo} {left} there again. {off} {name} itself uses it until you do that in {name}", undo = self.undoing(), left = left.join(", "), name = provider.name())
    }

    /// `done` with what came along with the plugin, which stays there, once that is as it was `before`.
    pub(super) fn undone_after(&self, from: &Sources, user: &Path, before: &Has, done: Result<(), String>, what: &str) -> Result<(), String> {
        if !self.is_more() {
            return done;
        }
        let said = done.err().unwrap_or_else(|| format!("it is {what}"));
        let (left, are_off) = self.undo(from, user, before);
        let then = if left.is_empty() { format!("so Kael {}{}", self.undone(true), if self.is_alone { "" } else { self.first() }) } else { format!("and {}", self.not_undone(&left, are_off, Provider::Claude)) };
        Err(format!("{said}. Still, {}, {then}", self.why()))
    }

    /// `done`, with what else is another way now. `what`: what was done, such as "added". `is_held`: what came
    /// of [`Self::hold`].
    pub(super) fn said_with(&self, what: &str, done: Result<(), String>, is_held: Result<(), String>) -> Result<(), String> {
        let (came, turned_on) = (ids(&self.by_chance, Kind::Came), ids(&self.by_chance, Kind::TurnedOn));
        let one = |ids: String, what: &str, did: &str| (!ids.is_empty()).then(|| format!("Claude Code {what} {ids} in the same moment. If you didn't {did} yourself, look at it: /plugins"));
        let held = match is_held {
            Err(why) => Some(format!("Careful: Kael couldn't keep off what you haven't read ({why})")),
            Ok(()) => (!self.unread.is_empty()).then(|| "Kael keeps off what you haven't read until you say yes to it".to_string()),
        };
        let fetched = Some(ids(&self.by_chance, Kind::Fetched)).filter(|ids| !ids.is_empty()).map(|ids| format!("Claude Code also got {ids}, which your settings had on and which wasn't there"));
        let more = [one(came, "got", "add that"), one(turned_on, "turned on", "do that"), fetched].into_iter().flatten().chain(self.moved.iter().cloned()).chain(held).collect::<Vec<_>>().join(". ");
        match done {
            done if more.is_empty() => done,
            Ok(()) => Err(format!("it is {what}, but {more}")),
            Err(why) => Err(format!("{}. {more}", why.trim_end_matches('.'))),
        }
    }
}
