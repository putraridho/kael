//! The other plugins that Codex has from the marketplace of the one that is added: it gets the whole
//! marketplace anew first, and those with it.

use std::path::{Path, PathBuf};
use std::time::Instant;

use super::change::Has;
use super::{mark, Offer, Origin, PATIENCE};
use crate::infrastructure::mcp_list::{Place, Provider};
use crate::infrastructure::plugin_list::{expect, forget, keep, sizes_of, For, Held, Listed, Sources, State};

const CODEX: Provider = Provider::Codex;
/// How the note for them starts on the page of one that is added.
pub(super) const BRINGS: &str = "Codex brings all that it has from";

/// The names of those that are on.
/// FOUND with codex 0.180.0 (2026-12-26): a marketplace that is a folder is read as it is, and only for
/// the plugin asked for.
pub(super) fn that_come_along(offer: &Offer, have: &[Listed]) -> Vec<String> {
    if !matches!(offer.origin, Origin::Repo(_)) {
        return Vec::new();
    }
    let is_from_there = |held: &&Held| held.state != State::Off && held.id != offer.id() && held.id.rsplit_once('@').is_some_and(|(_, market)| market == offer.marketplace);
    have.iter().filter(|listed| listed.place == Place::Everywhere).filter(|listed| listed.by(CODEX).filter(is_from_there).is_some()).map(|listed| listed.name.clone()).collect()
}

/// The folder of a plugin and what is in it.
#[derive(Debug, Clone, PartialEq)]
struct There {
    folder: PathBuf,
    /// `None` when that is too much, or takes too long.
    all: Option<String>,
    sizes: Option<String>,
    /// Its servers, hooks and programs.
    runs: String,
}

impl There {
    fn of(held: &Held) -> Option<Self> {
        let files = held.files.as_ref()?;
        Some(Self { folder: files.folder.clone(), all: mark(&files.folder), sizes: sizes_of(&files.folder, Instant::now() + PATIENCE), runs: files.parts.mark() })
    }

    /// Whether this is `now` as it was, so far as Kael could look at both.
    fn is_still(&self, now: &Self) -> bool {
        let same = |was: &Option<String>, now: &Option<String>| was.as_ref().zip(now.as_ref()).map(|(was, now)| was == now);
        self.folder == now.folder && same(&self.all, &now.all).unwrap_or_else(|| self.runs == now.runs && same(&self.sizes, &now.sizes) != Some(false))
    }
}

/// Codex's plugins from the marketplace that it gets anew, which are on for all projects and never
/// had a yes, so that each would be on whatever becomes of it. While Codex works, the person's yes to
/// what each is counts for it.
#[derive(Default)]
pub(super) struct Others(Vec<(String, Option<There>)>);

impl Others {
    /// Keep those yeses: all but for the plugin `id`, which comes from `origin`. What can't have a yes waits
    /// for one in any case. Where one can't be kept, those before it go again.
    pub(super) fn known(from: &Sources, user: &Path, provider: Provider, had: &Has, (id, origin): (&str, &Origin)) -> Result<Self, String> {
        let mut known = Self::default();
        let market = |id: &str| id.rsplit_once('@').map(|(_, market)| market.to_string());
        if provider != CODEX || !matches!(origin, Origin::Repo(_)) {
            return Ok(known);
        }
        let yeses = from.with_the_yeses_of_now().yeses;
        let was_given = |held: &Held| yeses.was_given(For::Everywhere, CODEX, &held.id);
        for held in had.everywhere().filter(|held| held.id != id && market(&held.id) == market(id) && held.state != State::Off && !was_given(held)) {
            let mut files = held.files.clone().unwrap_or_default();
            files.look_at_all(Instant::now() + PATIENCE);
            let kept = match yeses.to(For::Everywhere, CODEX, &held.id, held.files.as_ref().map(|_| &files), false) {
                Some(yes) => keep(user, &yes),
                None => expect(user, CODEX, &held.id),
            };
            if let Err(why) = kept {
                known.0.iter().for_each(|(id, _)| drop(forget(user, CODEX, id)));
                return Err(why);
            }
            known.0.push((held.id.clone(), There::of(held)));
        }
        Ok(known)
    }

    /// Drop them again where the plugin is as it was. One that changed waits as one without a yes of the
    /// person's.
    pub(super) fn settle(&self, user: &Path, now: &Has) -> Result<(), String> {
        let is_as_it_was = |was: &Option<There>, held: &Held| match (was, There::of(held)) {
            (Some(was), Some(now)) => was.is_still(&now),
            (was, now) => was.is_none() && now.is_none(),
        };
        self.0.iter().filter(|_| now.unread.is_none()).try_for_each(|(id, was)| match now.own(id) {
            Some(held) if held.given.is_none() && !is_as_it_was(was, held) => expect(user, CODEX, id),
            _ => forget(user, CODEX, id),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plugin_that_kael_got_to_look_at_all_of_only_once_is_still_the_same() {
        let there = |all: Option<&str>, sizes: Option<&str>, runs: &str| There { folder: "/p/1".into(), all: all.map(str::to_string), sizes: sizes.map(str::to_string), runs: runs.into() };
        let was = there(None, Some("s"), "r");
        assert!(was.is_still(&was) && was.is_still(&there(Some("a"), Some("s"), "r")) && was.is_still(&there(Some("a"), None, "r")));
        assert!(!was.is_still(&there(None, Some("other"), "r")) && !was.is_still(&there(None, Some("s"), "other")));
        assert!(!was.is_still(&There { folder: "/p/2".into(), ..was.clone() }));
        assert!(!there(Some("a"), Some("s"), "r").is_still(&there(Some("b"), Some("s"), "r")), "the size says less than what is in it");
    }
}
