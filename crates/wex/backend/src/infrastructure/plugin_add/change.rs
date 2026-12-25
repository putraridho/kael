//! Adding a plugin that the person read, and deleting one.

use std::path::Path;
use std::sync::atomic::Ordering;

use kael_approval::application::extension_market::installer;
use kael_shared::infrastructure::system_host::SystemHost;

use super::{kaels, own_command, Origin, Stop, ToAdd, ADDS_TO};
use crate::infrastructure::mcp_list::{Place, Provider};
use crate::infrastructure::plugin_hold::trust_in_codex;
use crate::infrastructure::plugin_list::{expect, forget, read, Held, Listed, Sources, State, Why};

const STOPPED: &str = "you stopped it";
const NO_FOLDER: &str = "there is no folder to keep your yes in";

type Done = Vec<(Provider, Result<(), String>)>;

/// Add `plugin` to each of `providers`, with the person's yes to what they read. One that fails
/// leaves the others as they are.
pub fn add(from: &Sources, plugin: &ToAdd, providers: &[Provider], stop: &Stop, mut now: impl FnMut(Provider)) -> Done {
    let put = if plugin.is_bare { put(from, plugin) } else { Ok(()) };
    let mut one = |provider: Provider| {
        now(provider);
        put.clone().and_then(|()| add_to(from, plugin, provider, stop))
    };
    let done: Done = providers.iter().map(|provider| (*provider, one(*provider))).collect();
    if plugin.is_bare {
        tidy(from, &plugin.offer.name);
    }
    done
}

/// Put a plugin that is in no marketplace in Kael's own, unless an AI has another one of its name
/// from there: that one would change with it.
fn put(from: &Sources, plugin: &ToAdd) -> Result<(), String> {
    let user = from.kael.as_deref().ok_or(NO_FOLDER)?;
    let has_it = |provider: &Provider| held(from, *provider, &plugin.offer.id()).is_some();
    match ADDS_TO.iter().find(|provider| has_it(provider)) {
        Some(provider) if !kaels::has(user, plugin, is_same) => Err(format!("{} has another plugin called {} that you added in Kael: delete that one first", provider.name(), plugin.offer.name)),
        Some(_) => Ok(()),
        None => kaels::put(user, plugin),
    }
}

fn add_to(from: &Sources, plugin: &ToAdd, provider: Provider, stop: &Stop) -> Result<(), String> {
    let user = from.kael.as_deref().ok_or(NO_FOLDER)?;
    let (read_by, id) = (plugin.of(provider)?, plugin.offer.id());
    if stop.load(Ordering::Relaxed) {
        return Err(STOPPED.into());
    }
    let origin = if plugin.is_bare { Origin::Folder(kaels::folder(user)) } else { plugin.offer.origin.clone() };
    own_command::know(from, provider, &plugin.offer.marketplace, &origin, stop)?;
    expect(user, provider, &id, Some(&read_by.files))?;
    let done = own_command::install(&from.dir, provider, &id, stop);
    let Some(held) = held(from, provider, &id) else {
        forget(user, provider, &id)?;
        return Err(done.err().unwrap_or_else(|| "it says that it added the plugin, but it isn't there".into()));
    };
    let files = held.files.as_ref().ok_or("its files are missing")?;
    if !is_same(&plugin.folder, &files.folder) || held.is_held_back() {
        expect(user, provider, &id, None)?;
        return Err("it got other files than the ones you read, so the plugin stays off there until you say yes to those".into());
    }
    if held.state == State::Off {
        return Err("it is added, but turned off there".into());
    }
    if held.waits.as_ref().is_some_and(|waits| waits.why == Why::Hooks) {
        trust_in_codex(&held).map_err(|why| format!("it is added, but your yes to its hooks didn't reach it: {why}"))?;
    }
    done
}

/// The provider's own copy of the plugin `id` for all projects, as it is now.
fn held(from: &Sources, provider: Provider, id: &str) -> Option<Held> {
    let now = from.with_the_yeses_of_now();
    let own = |listed: Listed| listed.held.into_iter().find(|held| held.provider == provider && held.id == id && !held.through_claude);
    read(&now).plugins.into_iter().filter(|listed| listed.place == Place::Everywhere).find_map(own)
}

/// Whether each file of `read` is in `installed` as it was. What an installer adds doesn't count,
/// as what a plugin runs is compared by itself, nor does a link that it left out.
/// FOUND with codex 0.180.0 (2026-12-25): it copies no links.
fn is_same(read: &Path, installed: &Path) -> bool {
    if read.canonicalize().ok().zip(installed.canonicalize().ok()).is_some_and(|(read, installed)| read == installed) {
        return true;
    }
    let Ok(entries) = std::fs::read_dir(read) else { return false };
    entries.flatten().filter(|entry| entry.file_name() != ".git" && entry.file_name() != "node_modules").all(|entry| {
        let (one, other) = (entry.path(), installed.join(entry.file_name()));
        match entry.file_type() {
            Ok(kind) if kind.is_symlink() => other.symlink_metadata().is_err() || std::fs::read_link(&one).ok() == std::fs::read_link(&other).ok() || std::fs::read(&one).ok() == std::fs::read(&other).ok(),
            Ok(kind) if kind.is_dir() => is_same(&one, &other),
            _ => std::fs::read(&one).ok().zip(std::fs::read(&other).ok()).is_some_and(|(one, other)| one == other),
        }
    })
}

/// Why Kael doesn't delete this copy of a plugin, in a sentence.
pub fn keeps(listed: &Listed, held: &Held) -> Option<String> {
    let name = held.provider.name();
    match held.provider {
        _ if held.through_claude => Some(format!("{name} uses Claude's, so it goes with that one")),
        _ if listed.place != Place::Everywhere => Some("this project brings it: take it out of the project's own files".into()),
        Provider::Claude if held.id.ends_with("@skills-dir") => Some(format!("it is a folder of yours: delete {}", held.files.as_ref().map_or_else(|| "it in ~/.claude/skills".into(), |files| files.folder.display().to_string()))),
        provider if !ADDS_TO.contains(&provider) => Some(format!("delete it in {name} itself")),
        _ => None,
    }
}

/// Delete `listed` from each of `providers`; a pack of Kael's own from Kael, and then the list is
/// empty.
pub fn delete(from: &Sources, listed: &Listed, providers: &[Provider], stop: &Stop, mut now: impl FnMut(Provider)) -> Result<Done, String> {
    let user = from.kael.as_deref().ok_or("there is no folder with Kael's settings")?;
    if listed.pack.is_some() {
        return installer::remove(&SystemHost, user, &listed.name).map(|()| Vec::new()).map_err(|e| e.to_string());
    }
    let mut one = |held: &Held| {
        now(held.provider);
        if let Some(why) = keeps(listed, held) {
            return Err(why);
        }
        if stop.load(Ordering::Relaxed) {
            return Err(STOPPED.into());
        }
        let done = own_command::uninstall(&from.dir, held.provider, &held.id, stop);
        if self::held(from, held.provider, &held.id).is_some() {
            return Err(done.err().unwrap_or_else(|| "it says that it deleted the plugin, but it is still there".into()));
        }
        forget(user, held.provider, &held.id)
    };
    let done = listed.held.iter().filter(|held| providers.contains(&held.provider)).map(|held| (held.provider, one(held))).collect();
    if listed.held.iter().any(|held| held.from.as_deref() == Some(kaels::NAME)) {
        tidy(from, &listed.name);
    }
    Ok(done)
}

/// Take the plugin called `name` out of Kael's marketplace once no AI has it.
fn tidy(from: &Sources, name: &str) {
    let id = format!("{name}@{}", kaels::NAME);
    if let Some(user) = from.kael.as_deref().filter(|_| ADDS_TO.into_iter().all(|provider| held(from, provider, &id).is_none())) {
        let _ = kaels::take_out(user, name);
    }
}
