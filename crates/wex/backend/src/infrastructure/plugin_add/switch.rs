//! Turning a plugin on and off in an AI that has it, for all projects.

use std::sync::atomic::Ordering;

use kael_shared::infrastructure::settings_file;
use serde_json::json;

use super::along::Along;
use super::change::{can_be_installed_here, Done, Has, NO_FOLDER};
use super::look::ids_needed_by;
use super::update::is_the_one;
use super::{is_a_name, own_command, Stop, GOES_WITH_CLAUDES, FROM_MARKETPLACES, STOPPED};
use crate::infrastructure::mcp_list::{Place, Provider};
use crate::infrastructure::plugin_list::{Held, Listed, Sources, State};
use crate::infrastructure::toml_tables;

const GONE: &str = "it isn't there any more";

/// Whether the plugin is turned on there, also when something keeps it from working. One
/// that only this project has on isn't: the switch is for all projects.
pub fn is_on(held: &Held) -> bool {
    held.state != State::Off && !held.is_off_elsewhere()
}

/// Why Kael doesn't turn this copy of a plugin on or off, in a sentence. `have`: all that there are.
pub fn stays_as_it_is(listed: &Listed, held: &Held, have: &[Listed]) -> Option<String> {
    let all: Vec<&Held> = have.iter().filter_map(|listed| listed.by(held.provider)).collect();
    match held.provider {
        _ if held.through_claude => Some(GOES_WITH_CLAUDES.into()),
        _ if listed.place != Place::Everywhere && can_be_installed_here(held) => Some("this project brings it, or you installed it only here: say yes to it or take that back on its page, or turn it on or off in Claude Code".into()),
        _ if listed.place != Place::Everywhere => Some("this project brings it: say yes to it or take that back on its page".into()),
        Provider::Antigravity => Some(format!("Kael can't see whether it is on there. agy plugin disable {name} turns it off, and agy plugin enable {name} on", name = held.id)),
        provider if !FROM_MARKETPLACES.contains(&provider) && !is_a_name(&held.id) => Some("its name is not one that Kael passes on".into()),
        _ if !is_on(held) => first_needs(held, &all),
        _ => None,
    }
}

/// Why `held` can't be turned on yet: Claude Code turns on what a plugin needs along with it, and what
/// that needs, and nobody was shown what those run. It goes by the manifest: what only the marketplace says
/// that a plugin needs is left as it is.
/// FOUND with claude 2.1.260 and 2.1.358 (2026-12-26).
fn first_needs(held: &Held, all: &[&Held]) -> Option<String> {
    if held.provider != Provider::Claude {
        return None;
    }
    let (mut seen, mut left, mut off) = (vec![held.id.clone()], ids_needed_by(held), Vec::new());
    while let Some(id) = left.pop() {
        let Some(needed) = all.iter().find(|other| other.id == id).filter(|_| !seen.contains(&id)) else { continue };
        if !is_on(needed) {
            off.push(id.clone());
        }
        left.extend(ids_needed_by(needed));
        seen.push(id);
    }
    off.sort();
    (!off.is_empty()).then(|| format!("it needs {}, which Claude Code would turn on too without showing you what that runs. Turn that on first", off.join(" and ")))
}

/// Turn `listed` on or off in each of the AIs in `wanted`.
pub fn turn(from: &Sources, listed: &Listed, wanted: &[(Provider, bool)], stop: &Stop) -> Done {
    let one = |held: &Held, on: bool| {
        let before = Has::now(from, held.provider);
        if let Some(why) = &before.unread {
            return Err(format!("Kael can't tell what it has: {why}"));
        }
        if on && before.own(&held.id).is_some_and(|now| !is_the_one(now, held)) {
            return Err("it changed there since you looked. Look at it again before you turn it on".into());
        }
        let stopped = || format!("{STOPPED}. It is {} there, as before", if on { "off" } else { "on" });
        let needs = || first_needs(held, &before.all.iter().collect::<Vec<_>>()).filter(|_| on);
        if let Some(why) = stays_as_it_is(listed, held, &[]).or_else(needs) {
            return Err(why);
        }
        if stop.load(Ordering::Relaxed) {
            return Err(stopped());
        }
        let user = from.kael.as_deref().ok_or(NO_FOLDER)?;
        let _at_work = if on { before.while_at_work(from, user, held.provider)? } else { None };
        let done = if held.provider == Provider::Codex { in_codex(from, &held.id, on) } else { own_command::turn(&from.dir, held.provider, &held.id, on, stop) };
        let now = Has::now(from, held.provider);
        let is_gone = |now: &Has| now.unread.is_none() && now.own(&held.id).is_none();
        let along = if on && !is_gone(&now) { Along::with(from, &before, &now, &held.id) } else { Along::by_chance(from, &before, &now, &held.id) };
        let is_held = along.hold(user);
        if along.is_more() {
            let is_off = turn_off(from, held.provider, &held.id);
            if is_off.is_err() && is_gone(&Has::now(from, held.provider)) {
                let undone = along.without_it().undone_after(from, user, &before, Err(GONE.into()), "on");
                let after = Along::by_chance(from, &before, &Has::now(from, held.provider), &held.id);
                return after.said_with("on", undone, is_held.and(after.hold(user)));
            }
            let is_off = is_off.map_or_else(|why| format!("it is on, and Kael couldn't turn it off again ({why})"), |()| "Kael turned it off again".into());
            let undone = along.undone_after(from, user, &before, Err(is_off), "on");
            let after = Along::by_chance(from, &before, &Has::now(from, held.provider), &held.id);
            return along.said_with("on", undone, is_held.and(after.hold(user)));
        }
        let is_on_now = now.own(&held.id).map(is_on);
        let done = match (now.unread, is_on_now) {
            (Some(why), _) => Err(format!("Kael can't tell whether it is on now: {why}")),
            (None, Some(is_on)) if is_on == on => still_used_here(from, held.provider, &held.id).filter(|_| !on).map_or(Ok(()), |why| Err(format!("it is off, but {why}. Kael leaves it off here too"))),
            (None, Some(_)) => Err(done.err().map(|why| if why == STOPPED { stopped() } else { why }).filter(|why| !why.contains("already ")).unwrap_or_else(|| format!("it is still {}: another settings file of yours, this project's or your organization's goes first", if on { "off" } else { "on" }))),
            (None, None) if !on && held.files.is_none() && now.standing.names(&held.id) && !now.standing.of(&held.id).is_on => Ok(()),
            (None, None) => Err(GONE.into()),
        };
        along.said_with(if on { "on" } else { "off" }, done, is_held)
    };
    wanted.iter().filter_map(|(provider, on)| Some((*provider, one(listed.by(*provider)?, *on)))).collect()
}

/// Turn a plugin off in the AI itself, for all projects, and say why where that didn't work.
pub(super) fn turn_off(from: &Sources, provider: Provider, id: &str) -> Result<(), String> {
    let done = if provider == Provider::Codex { in_codex(from, id, false) } else { own_command::turn(&from.dir, provider, id, false, &Stop::default()) };
    let now = Has::now(from, provider);
    match now.own(id).map(is_on) {
        Some(false) if now.unread.is_none() => Ok(()),
        _ => Err(done.err().or(now.unread).unwrap_or_else(|| "it is still on".into())),
    }
}

/// Why the AI itself still uses the plugin `id` in this project after it was turned off for all of them.
/// FOUND with claude 2.1.358 (2026-12-26): what the project's settings turn on goes before.
pub(super) fn still_used_here(from: &Sources, provider: Provider, id: &str) -> Option<String> {
    let is_asked = match provider {
        Provider::Claude => from.claudes(&[]).asked.contains(id),
        Provider::Codex => from.codexs().asked.contains(id),
        _ => false,
    };
    is_asked.then(|| format!("this project's own settings turn it on, so {} itself still uses it here", provider.name()))
}

/// Codex has no command for it, only the settings that its own screen changes.
/// VERIFIED against codex 0.180.0 (2026-12-25): `enabled = false` turns the plugin off.
fn in_codex(from: &Sources, id: &str, on: bool) -> Result<(), String> {
    let file = from.codex.as_ref().ok_or("its settings aren't there")?.join("config.toml");
    let entry = json!({ "enabled": on });
    let entry = entry.as_object().cloned().unwrap_or_default();
    settings_file::update(&file, true, |text| {
        let is_there = text.parse::<toml::Table>().is_ok_and(|all| all.get("plugins").and_then(|plugins| plugins.get(id)).is_some());
        if is_there { toml_tables::set(text, "plugins", id, &["enabled"], &entry) } else { toml_tables::put(text, "plugins", id, &entry) }
    }).map_err(|why| format!("{}: {why}", file.display()))
}

