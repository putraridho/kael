//! The other plugins that Codex has from the marketplace of the one that is added: it gets the whole
//! marketplace anew first, and those with it.

use std::path::{Path, PathBuf};
use std::time::Instant;

use super::change::Has;
use super::{mark, Offer, Origin, PATIENCE};
use crate::infrastructure::mcp_list::{Place, Provider};
use crate::infrastructure::plugin_list::{expect, forget, keep, For, Held, Listed, Sources, State};

const CODEX: Provider = Provider::Codex;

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

/// The folder of a plugin and a mark of what is in it.
type There = Option<(PathBuf, Option<String>)>;

fn there(held: &Held) -> There {
    held.files.as_ref().map(|files| (files.folder.clone(), mark(&files.folder)))
}

/// Codex's plugins that are on for all projects and never had a yes, so that each would be on whatever
/// becomes of it. While Codex works, the person's yes to what each is counts for it.
#[derive(Default)]
pub(super) struct Others(Vec<(String, There)>);

impl Others {
    /// Keep those yeses: all but for the plugin `id`, and what can't have a yes waits for one in any case.
    pub(super) fn known(from: &Sources, user: &Path, provider: Provider, had: &Has, id: &str) -> Result<Self, String> {
        let mut known = Self::default();
        let yeses = from.with_the_yeses_of_now().yeses;
        let was_given = |held: &Held| yeses.was_given(For::Everywhere, CODEX, &held.id);
        for held in had.everywhere().filter(|held| provider == CODEX && held.id != id && held.state != State::Off && !was_given(held)) {
            let mut files = held.files.clone().unwrap_or_default();
            files.look_at_all(Instant::now() + PATIENCE);
            match yeses.to(For::Everywhere, CODEX, &held.id, held.files.as_ref().map(|_| &files), false) {
                Some(yes) => keep(user, &yes)?,
                None => expect(user, CODEX, &held.id)?,
            }
            known.0.push((held.id.clone(), there(held)));
        }
        Ok(known)
    }

    /// Drop them again where the plugin is as it was.
    pub(super) fn settle(&self, user: &Path, now: &Has) -> Result<(), String> {
        let is_as_it_was = |(id, was): &&(String, There)| !matches!(was, Some((_, None))) && now.unread.is_none() && now.own(id).is_none_or(|held| there(held) == *was);
        self.0.iter().filter(is_as_it_was).try_for_each(|(id, _)| forget(user, CODEX, id))
    }
}
