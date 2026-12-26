//! Bringing a plugin that an AI has to the newest version, once the person saw what changes.

use std::path::Path;
use std::sync::atomic::Ordering;
use std::time::Instant;

use super::change::{add_to, add_to_antigravity, brings_more, do_the_same, keep_as_read, repository, uninstall, Done, Has, NO_FOLDER, STOPPED};
use super::look::{bare, read_there};
use super::marketplaces::known_as;
use super::{kaels, mark, own_command, Found, Repo, Source, Stop, ToAdd, FROM_MARKETPLACES, PATIENCE};
use crate::infrastructure::mcp_list::{Place, Provider};
use crate::infrastructure::mcp_project_servers::settings;
use crate::infrastructure::plugin_list::{changed_files, expect, forget, is_copy, For, Held, Listed, Sources, State};

/// The newest version of a plugin, and the AIs that have another one.
#[derive(Debug, Clone)]
pub struct ToUpdate {
    pub plugin: ToAdd,
    pub of: Vec<Update>,
}

#[derive(Debug, Clone)]
pub struct Update {
    /// What the AI has now.
    pub was: Held,
    /// The files that change, by their paths in the plugin; `None` when Kael can't tell.
    pub files: Option<Vec<String>>,
    /// Why the AI can't have the newest version.
    pub why_not: Option<String>,
}

/// The newest version of `listed`, from where it came. `id`: which one, where two AIs have another
/// plugin each under one name.
pub fn read_newest(from: &Sources, listed: &Listed, id: Option<&str>, have: &[Listed], stop: &Stop) -> Result<ToUpdate, String> {
    if listed.pack.is_some() {
        return Err(format!("it is a pack of Kael's own. To update it, run: kael plugins update {}", listed.name));
    }
    if listed.place != Place::Everywhere {
        return Err("this project brings it, so it changes with the project".into());
    }
    let own = || listed.held.iter().filter(|held| !held.through_claude);
    let in_a_market = || own().filter(|held| FROM_MARKETPLACES.contains(&held.provider));
    let its = in_a_market().find(|held| Some(held.id.as_str()) == id).or_else(|| in_a_market().next());
    let others: Vec<Listed> = have.iter().filter(|other| (&other.name, other.place) != (&listed.name, listed.place)).cloned().collect();
    let plugin = match (its, own().find(|held| held.provider == Provider::Grok)) {
        (Some(held), _) => of_a_marketplace(from, held, &others, stop)?,
        (None, Some(held)) => of_grok(held, &others, stop)?,
        (None, None) => return Err("Antigravity doesn't say where a plugin came from, so Kael can't look for a newer one. Delete it and add it again".into()),
    };
    let of = own().filter(|held| !is_the_newest(&plugin, held)).map(|held| Update {
        files: held.files.as_ref().filter(|_| held.provider != Provider::Antigravity).and_then(|files| changed_files(&plugin.folder, &files.folder, held.provider, Instant::now() + PATIENCE)),
        why_not: why_not(from, &plugin, held),
        was: held.clone(),
    }).collect();
    Ok(ToUpdate { plugin, of })
}

fn of_a_marketplace(from: &Sources, held: &Held, have: &[Listed], stop: &Stop) -> Result<ToAdd, String> {
    let (name, market) = held.id.rsplit_once('@').ok_or("it came from no marketplace")?;
    let user = from.kael.as_deref().ok_or(NO_FOLDER)?;
    match market {
        "skills-dir" => Err("it is a folder of yours, so it is as new as you make it".into()),
        "synced" => Err("it comes from your claude.ai account, which keeps it up to date".into()),
        kaels::NAME if kaels::is_copied(user, name) => {
            let folder = kaels::made_of(user, name).ok_or("Kael doesn't know which folder it was made of. Delete it and add it again")?;
            alone(bare(Source::Folder(folder.clone()), &folder, have, stop).map_err(|why| format!("{}: {why}", folder.display()))?)
        }
        _ => read_there(from, (name, market), Some(held.provider), have, stop),
    }
}

/// The plugin of Grok's own, from the repository or folder that Grok got it from.
/// FOUND with grok 1.0.116 (2026-12-26): what its registry says under `kind`.
fn of_grok(held: &Held, have: &[Listed], stop: &Stop) -> Result<ToAdd, String> {
    const UNKNOWN: &str = "Grok doesn't say where it came from";
    let root = held.files.as_ref().and_then(|files| repository(&files.folder)).ok_or(UNKNOWN)?;
    let all = settings(&root.parent().ok_or(UNKNOWN)?.join("registry.json"), true)?.ok_or(UNKNOWN)?;
    let its = all["repos"].as_object().into_iter().flatten().map(|(_, repo)| repo).find(|repo| repo["path"].as_str().is_some_and(|path| Path::new(path) == root)).ok_or(UNKNOWN)?;
    let kind = &its["kind"];
    let at = kind["git_ref"].as_str();
    if at.is_some_and(|at| at.len() == 40 && at.bytes().all(|b| b.is_ascii_hexdigit())) {
        return Err("Grok got one version of it, by its commit. Delete it there and add it again to get the newest".into());
    }
    let source = match (kind["url"].as_str(), kind["source_path"].as_str()) {
        (Some(url), _) => Source::Repo { repo: Repo::read(url).ok_or(UNKNOWN)?.at(at), folder: kind["subdir"].as_str().map(str::to_string) },
        (None, Some(folder)) => Source::Folder(Path::new(folder).canonicalize().map_err(|_| format!("{folder} is not there any more"))?),
        _ => return Err(UNKNOWN.into()),
    };
    alone(bare(source, Path::new(&held.id), have, stop)?)
}

fn alone(found: Found) -> Result<ToAdd, String> {
    match found {
        Found::Plugin(plugin) => Ok(*plugin),
        Found::Marketplace(_) => Err("there are more plugins in it now".into()),
    }
}

/// Antigravity's copy has other files than the ones it was made of, so there what it starts, its skills
/// and its version have to say it.
fn is_the_newest(plugin: &ToAdd, held: &Held) -> bool {
    let (Some(files), Ok(newest)) = (&held.files, plugin.of(held.provider)) else { return false };
    match held.provider {
        Provider::Antigravity => held.version == newest.version && do_the_same(files, &newest.files),
        provider => is_copy(&plugin.folder, &files.folder, provider, Instant::now() + PATIENCE) && !brings_more(&newest.files, files),
    }
}

fn why_not(from: &Sources, plugin: &ToAdd, held: &Held) -> Option<String> {
    let is_from_there = |market: &str| plugin.is_bare || known_as(from, held.provider, market).is_none_or(|known| known.is(&plugin.offer.origin));
    let newest = match plugin.of(held.provider) {
        Ok(newest) => newest,
        Err(why) => return Some(why),
    };
    match held.provider {
        _ if held.id != plugin.id_in(held.provider) => Some(format!("it has another one, {id}: /plugins update {id}", id = held.id)),
        _ if held.id.rsplit_once('@').is_some_and(|(_, market)| !is_from_there(market)) => Some("it has another marketplace of that name, so its plugin can be another one".into()),
        _ if held.files.is_none() => Some("its files are gone. Delete it there and add it again".into()),
        Provider::Claude if !newest.version.is_empty() && newest.version == held.version => Some(format!("something in it changed, but it still calls itself {}, and Claude Code gets only a new version", held.version)),
        Provider::Codex if held.state == State::Off => Some("it is off there, and Codex turns on what it updates. Turn it on first".into()),
        _ => None,
    }
}

/// Bring the plugin to the version that the person read, in each of `providers`.
pub fn update(from: &Sources, newest: &ToUpdate, providers: &[Provider], stop: &Stop) -> Done {
    let plugin = &newest.plugin;
    let is_ready = |one: &Update| {
        let now = Has::now(from, one.was.provider);
        match &one.why_not {
            Some(why) => Err(why.clone()),
            None if !plugin.is_as_read() => Err("its files changed since you read them. Look for the update again".into()),
            None if !now.own(&one.was.id).is_some_and(|now| is_the_one(now, &one.was)) => Err("it changed there since you looked. Look for the update again".into()),
            None => Ok(()),
        }
    };
    let of: Vec<(&Held, Result<(), String>)> = newest.of.iter().filter(|one| providers.contains(&one.was.provider)).map(|one| (&one.was, is_ready(one))).collect();
    let befores: Vec<Option<String>> = of.iter().map(|(was, _)| mark_there(was)).collect();
    let put = match from.kael.as_deref() {
        Some(user) if plugin.is_bare && of.iter().any(|(was, ready)| ready.is_ok() && FROM_MARKETPLACES.contains(&was.provider)) => kaels::put(user, plugin),
        _ => Ok(()),
    };
    of.into_iter().zip(befores).map(|((was, ready), before)| {
        let put = if FROM_MARKETPLACES.contains(&was.provider) { put.clone() } else { Ok(()) };
        let done = ready.and(put).and_then(|()| if stop.load(Ordering::Relaxed) { Err(STOPPED.into()) } else { bring(from, plugin, was, before, stop) });
        (was.provider, done)
    }).collect()
}

fn is_the_one(now: &Held, was: &Held) -> bool {
    let has = |held: &Held| held.files.as_ref().map(|files| (files.folder.clone(), files.parts.clone()));
    now.version == was.version && has(now) == has(was)
}

fn mark_there(held: &Held) -> Option<String> {
    mark(&held.files.as_ref()?.folder)
}

/// `before`: the mark of the files that it had.
fn bring(from: &Sources, plugin: &ToAdd, was: &Held, before: Option<String>, stop: &Stop) -> Result<(), String> {
    let (user, provider) = (from.kael.as_deref().ok_or(NO_FOLDER)?, was.provider);
    if provider == Provider::Antigravity {
        return anew(from, plugin, was, stop, |from| add_to_antigravity(from, plugin, stop));
    }
    let had_a_yes = from.yeses.was_given(For::Everywhere, provider, &was.id);
    if !had_a_yes {
        expect(user, provider, &was.id)?;
    }
    let done = own_command::update(&from.dir, provider, &was.id, stop);
    let kept = keep_as_read(from, plugin, provider)?;
    let now = Has::now(from, provider);
    let is_as_before = now.own(&was.id).is_some_and(|now| now.files.as_ref().map(|files| &files.folder) == was.files.as_ref().map(|files| &files.folder) && mark_there(now) == before);
    match kept {
        Ok(()) => Ok(()),
        Err(_) if is_as_before && provider == Provider::Grok && !stop.load(Ordering::Relaxed) => anew(from, plugin, was, stop, |from| add_to(from, plugin, provider, stop)),
        Err(_) if is_as_before => {
            if !had_a_yes {
                forget(user, provider, &was.id)?;
            }
            Err(done.err().unwrap_or_else(|| "it found no newer version".into()))
        }
        Err(differs) => Err(format!("{}, so Kael keeps it off until you say yes to it on its page", differs.why())),
    }
}

/// Delete the old one and add the new one, where the AI can't do both at once.
fn anew(from: &Sources, plugin: &ToAdd, was: &Held, stop: &Stop, add: impl FnOnce(&Sources) -> Result<(), String>) -> Result<(), String> {
    uninstall(from, was.provider, &was.id, stop)?;
    add(from).map_err(|why| format!("{why}. The old version is deleted there: add {} again", plugin.offer.name))
}
