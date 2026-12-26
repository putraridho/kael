//! The plugins that Claude Code has in the place of one that the person said yes to. It goes by what a
//! marketplace says of a new name, takes the old one out and gets the new one, without a question. Kael
//! keeps in mind that such a one waits for a yes of its own, also once the marketplace says nothing more.
//! FOUND with claude 2.1.358 (2026-12-26).

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use kael_shared::infrastructure::settings_file;
use serde::{Deserialize, Serialize};

use super::asked::{Claudes, Sources, Switches};
use super::market::{Markets, Told};
use super::yes::{keep_waiting, Instead};
use crate::infrastructure::mcp_list::Provider;

/// What was there at the last look, to tell what is new when one with a yes is gone.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
struct Seen {
    /// The person's plugins that were on, for each marketplace of one with a yes. Those that are on only in
    /// a project have its folder and a tab before the marketplace.
    on: BTreeMap<String, BTreeSet<String>>,
    /// Those with a yes that neither their settings nor their marketplace had any more.
    gone: BTreeSet<String>,
}

const FILE: &str = "plugins-seen.json";

fn market(id: &str) -> Option<&str> {
    id.rsplit_once('@').map(|(_, market)| market)
}

/// `from` with those that wait, where there are new ones.
pub(super) fn with_new_names(from: &Sources, markets: &mut Markets, claudes: &Claudes) -> Option<Sources> {
    let (user, own) = (from.kael.as_deref().filter(|_| from.yeses.unread().is_none())?, claudes.own.as_ref()?);
    let given = [Provider::Claude, Provider::Grok].map(|provider| (provider, from.yeses.for_all(provider)));
    if given.iter().all(|(_, ids)| ids.is_empty()) {
        return None;
    }
    let before: Seen = std::fs::read_to_string(user.join(FILE)).ok().and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default();
    let on_of = |all: &Switches, name: &str| all.iter().filter(|(id, on)| **on && market(id) == Some(name)).map(|(id, _)| id.clone()).collect::<BTreeSet<String>>();
    let here: Switches = claudes.on.iter().filter(|(id, _)| !own.contains_key(*id) && !claudes.turned_on.contains(*id)).map(|(id, on)| (id.clone(), *on)).collect();
    let folder = from.yeses.folder().unwrap_or_default();
    let mut now = Seen { on: before.on.iter().filter(|(place, _)| place.contains('\t')).map(|(place, on)| (place.clone(), on.clone())).collect(), ..Seen::default() };
    let mut new = Vec::new();
    for (provider, ids) in &given {
        for (id, has_a_yes, name) in ids.iter().filter_map(|(id, has_a_yes)| Some((id, *has_a_yes, market(id)?))) {
            let places = [(name.to_string(), on_of(own, name)), (format!("{folder}\t{name}"), on_of(&here, name))];
            let was_on = |id: &String, place: &String| before.on.get(place).is_some_and(|known| known.contains(id));
            let was_on_there = places.iter().any(|(place, _)| was_on(id, place));
            let is_there = own.contains_key(id) || claudes.on.contains_key(id);
            let names = if has_a_yes || is_there || was_on_there { markets.renamed(id) } else { Some(Vec::new()) };
            let has_left = names.as_ref().is_none_or(Vec::is_empty) && !is_there;
            let (told, was_gone) = (markets.entry(id), before.gone.contains(id));
            let is_gone = has_left && (names.is_none() || told == Told::NotListed || was_gone && !matches!(told, Told::Entry(_)));
            let old = from.yeses.first_of(*provider, id);
            new.extend(names.unwrap_or_default().into_iter().filter(|id| !places.iter().any(|(place, _)| was_on(id, place))).map(|new| (*provider, new, Instead::Of(old.clone()))));
            for (place, on) in &places {
                let is_noted = before.on.contains_key(place) || !before.on.contains_key(name);
                if has_left && was_on(id, place) || is_gone && !was_gone && is_noted {
                    new.extend(on.iter().filter(|id| !was_on(id, place)).map(|new| (*provider, new.clone(), Instead::MaybeOf(old.clone()))));
                }
            }
            if is_gone {
                now.gone.insert(id.clone());
            }
            let [own, (place, on)] = places;
            now.on.extend([own]);
            if on.is_empty() { now.on.remove(&place) } else { now.on.insert(place, on) };
        }
    }
    let has_a_line = |provider: Provider, id: &str| given.iter().any(|(of, ids)| *of == provider && ids.contains_key(id));
    let waits: Vec<(Provider, String, Instead)> = new.into_iter().filter(|(provider, id, _)| !has_a_line(*provider, id)).collect();
    let is_kept = waits.is_empty() || keep_waiting(user, &waits).is_ok();
    if is_kept && now != before {
        let _ = keep(user, &now);
    }
    (!waits.is_empty()).then(|| Sources { yeses: from.yeses.with_waiting(&waits), ..from.clone() })
}

fn keep(user: &Path, seen: &Seen) -> Result<(), String> {
    settings_file::update(&user.join(FILE), true, |_| serde_json::to_string(seen).map_err(|why| why.to_string()))
}
