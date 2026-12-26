//! Bringing a plugin that an AI has to the newest version, once the person saw what changes.

use std::borrow::Cow;
use std::path::Path;
use std::sync::atomic::Ordering;
use std::time::Instant;

use serde_json::Value;

use super::along::Along;
use super::change::{add_to, add_to_antigravity, also_new, as_its_marketplace_says, brings_more, came_with, do_the_same, is_the_same, keep_as_read, keeps, repository, uninstall, Done, Has, NO_FOLDER, YOURS};
use super::look::{bare, read_there};
use super::switch::{still_used_here, turn_off};
use super::marketplaces::{called, known_as, AS_BEFORE, UNSEEN};
use super::others::{that_come_along, Others, BRINGS};
use super::{kaels, mark, CHANGED_SINCE, GOES_WITH_CLAUDES, own_command, Found, Origin, Repo, Source, Stop, ToAdd, FROM_MARKETPLACES, PATIENCE, STOPPED};
use crate::infrastructure::mcp_list::{Place, Provider};
use crate::infrastructure::mcp_project_servers::settings;
use crate::infrastructure::plugin_list::{changed_files, expect, forget, is_alike, keep, read_in, For, Held, Listed, Sources, State, Unpacked};

const OWN_FOLDER: &str = "it is a folder of yours, so it is as new as you make it";
/// Notes that are so only while these AIs are still to be updated.
const CODEXS_TOO: &str = "Codex brings all that it has from ";
const TOGETHER: &str = "Claude Code and Codex get it from one copy of your folder, so they get it together.";
const ANEW: &str = "To update it in Antigravity, Kael deletes the old one there and adds the new one. If you turned it off there, it can be on again.";
const KEEPS_ITS_OWN: &str = "It keeps the version that it had";

/// The newest version of a plugin, and the AIs that have another one.
#[derive(Debug, Clone)]
pub struct ToUpdate {
    pub plugin: ToAdd,
    pub of: Vec<Update>,
    /// What else there is to know, each a sentence.
    pub notes: Vec<String>,
}

impl ToUpdate {
    /// Leave out those that aren't left to update, with what there was to know of them.
    pub fn keep_those(&mut self, is_left: impl Fn(&Held) -> bool) {
        self.of.retain(|one| is_left(&one.was));
        let is_there = |provider: Provider| self.of.iter().any(|one| one.was.provider == provider && one.why_not.is_none());
        self.notes.retain(|note| match note.as_str() {
            TOGETHER => is_there(Provider::Claude) && is_there(Provider::Codex),
            ANEW => is_there(Provider::Antigravity),
            note => !note.starts_with(CODEXS_TOO) || is_there(Provider::Codex),
        });
    }
}

#[derive(Debug, Clone)]
pub struct Update {
    /// What the AI has now.
    pub was: Held,
    /// The files that change, by their paths in the plugin; `None` when Kael can't tell.
    pub files: Option<Vec<String>>,
    /// Why the AI can't have the newest version.
    pub why_not: Option<String>,
    /// It names no marketplace, and can be another plugin that only has the same name.
    pub can_be_another: bool,
}

/// Why Kael looks for no newer version of `listed`, wherever that is. `only`: the AIs that were named.
pub fn stays_at_its_version(from: &Sources, listed: &Listed, only: &[Provider]) -> Option<String> {
    if listed.pack.is_some() {
        return Some(format!("it is a pack of Kael's own. To update it, run: kael ext update {}", listed.name));
    }
    if listed.place != Place::Everywhere {
        let own = listed.by(Provider::Claude).filter(|held| is_only_for_this_project(from, &held.id));
        return Some(own.map_or_else(|| "this project brings it, so it changes with the project".into(), |held| format!("you have it for this project only. To update it, run: claude plugin update {} --scope local", held.id)));
    }
    let named: Vec<&Held> = only.iter().filter_map(|provider| listed.by(*provider)).collect();
    let first = named.first().filter(|_| named.iter().all(|held| held.through_claude))?;
    Some(format!("{}: {GOES_WITH_CLAUDES}", first.provider.name()))
}

/// The newest version of `listed`, from where it came. `id`: which one, where two AIs have another
/// plugin each under one name.
pub fn read_newest(from: &Sources, listed: &Listed, id: Option<&str>, have: &[Listed], stop: &Stop) -> Result<ToUpdate, String> {
    if let Some(why) = stays_at_its_version(from, listed, &[]) {
        return Err(why);
    }
    let own = || listed.held.iter().filter(|held| !held.through_claude);
    let in_a_market = || own().filter(|held| FROM_MARKETPLACES.contains(&held.provider));
    let has_a_place = |held: &&Held| !["@skills-dir", "@synced"].iter().any(|end| held.id.ends_with(end));
    let its = in_a_market().find(|held| id.is_some_and(|id| held.id.eq_ignore_ascii_case(id))).or_else(|| in_a_market().find(has_a_place)).or_else(|| in_a_market().next());
    let source = its.or_else(|| own().find(|held| held.provider == Provider::Grok)).ok_or("Antigravity doesn't say where a plugin came from, so Kael can't look for a newer one. Delete it and add it again")?;
    let others: Vec<Listed> = have.iter().filter(|other| (&other.name, other.place) != (&listed.name, listed.place)).cloned().collect();
    let mut plugin = if source.provider == Provider::Grok { of_grok(source, &others, stop).map_err(|why| only_together(source).unwrap_or(why))? } else { of_a_marketplace(from, source, &others, stop)? };
    let mut of: Vec<Update> = own().filter(|held| !is_the_newest(from, &plugin, held)).map(|held| Update {
        files: held.files.as_ref().filter(|_| held.provider != Provider::Antigravity).and_then(|files| changed_files(&plugin.folder, &files.folder, held.provider, Instant::now() + PATIENCE)),
        why_not: why_not(from, &plugin, listed, (held, source)),
        can_be_another: held.provider != source.provider && !held.id.contains('@') && !is_the_same(source, held),
        was: held.clone(),
    }).collect();
    let claudes = of.iter().find(|one| one.was.provider == Provider::Claude && one.was.files.is_some()).and_then(|one| one.why_not.clone()).filter(|_| is_kaels_copy(&plugin));
    if let Some((why, codexs)) = claudes.zip(of.iter_mut().find(|one| one.was.provider == Provider::Codex && one.why_not.is_none())) {
        codexs.why_not = Some(format!("Claude Code has it from the same copy of your folder, and can't have the new one: {}", why.trim_end_matches('.')));
    }
    let along = that_come_along(&plugin.offer, have);
    plugin.notes.retain(|(_, note)| !note.starts_with(BRINGS));
    let is_there = |provider: Provider| of.iter().any(|one| one.was.provider == provider && one.why_not.is_none());
    let has = |provider: Provider| own().any(|held| held.provider == provider);
    let only_known = if let Origin::OnlyIn(provider) = plugin.offer.origin { Some(format!("Only {} knows where its marketplace is, so this is the newest version that it has seen.", provider.name())) } else { None };
    let notes = [
        only_known,
        (!of.is_empty() && listed.held.iter().any(|held| held.through_claude)).then(|| "Grok uses Claude Code's, so it goes with that one.".into()),
        (is_there(Provider::Codex) && !along.is_empty()).then(|| format!("{CODEXS_TOO}{} to the newest version together, so {} too. Kael keeps off what changes in those until you say yes to it, but Codex itself can use it.", plugin.offer.marketplace, along.join(", "))),
        (is_there(Provider::Claude) && is_there(Provider::Codex) && is_kaels_copy(&plugin)).then(|| TOGETHER.into()),
        (has(Provider::Antigravity) && !is_there(Provider::Antigravity)).then(|| "For Antigravity, Kael goes only by the version, the names of its skills and what it starts.".into()),
        is_there(Provider::Antigravity).then(|| ANEW.into()),
    ];
    Ok(ToUpdate { plugin, of, notes: notes.into_iter().flatten().collect() })
}

/// Why Kael doesn't update a plugin that Grok got with others from one repository, in a sentence.
fn only_together(held: &Held) -> Option<String> {
    came_with(held).map(|others| format!("it came with {others}, and Grok updates them only together. To do that, run: grok plugin update {}", held.id))
}

/// Whether the person installed it in Claude Code for themselves in one project.
fn is_only_for_this_project(from: &Sources, id: &str) -> bool {
    let list = from.plugins_of_claude().and_then(|plugins| settings(&plugins.join("installed_plugins.json"), true).ok().flatten()).unwrap_or_default();
    list["plugins"][id].as_array().is_some_and(|installs| installs.iter().any(|install| install["scope"] == "local"))
}

/// Whether Claude Code and Codex have it from the copy of a folder that Kael keeps. Claude Code loads
/// that one as it is there.
fn is_kaels_copy(plugin: &ToAdd) -> bool {
    plugin.is_bare && matches!(plugin.offer.source, Source::Folder(_))
}

fn of_a_marketplace(from: &Sources, held: &Held, have: &[Listed], stop: &Stop) -> Result<ToAdd, String> {
    let (name, market) = held.id.rsplit_once('@').ok_or("it came from no marketplace")?;
    let user = from.kael.as_deref().ok_or(NO_FOLDER)?;
    match market {
        "skills-dir" => Err(OWN_FOLDER.into()),
        "synced" => Err("it comes from your claude.ai account, which keeps it up to date".into()),
        kaels::NAME if kaels::is_copied(user, name) || kaels::made_of(user, name).is_some() => {
            let folder = kaels::made_of(user, name).ok_or("Kael doesn't know which folder it was made of. Delete it and add it again")?;
            alone(bare(Source::Folder(folder.clone()), &folder, have, stop).map_err(|why| format!("{}: {why}", folder.display()))?)
        }
        _ => match called(from, market, Some(held.provider), stop) {
            Ok((marketplace, None)) => read_there(marketplace, name, have, stop).map_err(|why| if why.contains(UNSEEN) { format!("Kael can't read a newer version from npm or a zip file. To update it without that, run: claude plugin update {}", held.id) } else { why }),
            Ok((_, Some(why))) | Err(why) => Err(format!("Kael couldn't look for a newer version: {}", why.trim_end_matches(AS_BEFORE))),
        },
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
fn is_the_newest(from: &Sources, plugin: &ToAdd, held: &Held) -> bool {
    let Some(files) = &held.files else { return false };
    let refused = || Unpacked::read(&plugin.folder, if FROM_MARKETPLACES.contains(&held.provider) { &plugin.offer.entry } else { &Value::Null }, held.provider);
    let newest = &*plugin.of(held.provider).map_or_else(|_| Cow::Owned(refused()), Cow::Borrowed);
    match held.provider {
        Provider::Antigravity => plugin.of(held.provider).is_ok() && held.version == newest.version && do_the_same(files, &newest.files),
        provider => is_alike(&plugin.folder, &files.folder, provider, Instant::now() + PATIENCE) && !brings_more(&newest.files, as_its_marketplace_says(from, provider, &held.id, files).as_ref().unwrap_or(files)),
    }
}

fn why_not(from: &Sources, plugin: &ToAdd, listed: &Listed, (held, source): (&Held, &Held)) -> Option<String> {
    let is_from_there = |market: &str| plugin.is_bare || known_as(from, held.provider, market).is_none_or(|known| known.is(&plugin.offer.origin));
    let own_folder = |why: String| if why.contains(YOURS) { OWN_FOLDER.into() } else { why };
    let newest = match plugin.of(held.provider) {
        Ok(newest) => newest,
        Err(why) => return Some(why),
    };
    let id = plugin.id_in(held.provider);
    match held.provider {
        _ if held.id != id && held.id == source.id => Some(format!("it calls itself {id} now. Delete it there and add it again")),
        _ if held.id != id => Some(format!("it has another one, which is to be updated by its whole name: {}", held.id)),
        _ if held.id.rsplit_once('@').is_some_and(|(_, market)| !is_from_there(market)) => Some("it has another marketplace of that name, so its plugin can be another one".into()),
        Provider::Claude if held.files.is_none() => Some(format!("its files are gone. To get them again, run: claude plugin install {id}")),
        _ if held.files.is_none() => Some("its files are gone. Delete it there and add it again".into()),
        Provider::Claude if !is_kaels_copy(plugin) && !newest.version.is_empty() && newest.version == held.version => Some(format!("something in it changed, but it still calls itself {}, and Claude Code gets only a new version", held.version)),
        Provider::Codex | Provider::Grok if held.state == State::Off => Some("it is off there, and an update can turn it on. Turn it on first".into()),
        Provider::Grok if came_with(held).is_some() => only_together(held),
        Provider::Grok | Provider::Antigravity => keeps(listed, held).map(own_folder),
        _ => None,
    }
}

/// Bring the plugin to the version that the person read, in each of `providers`.
pub fn update(from: &Sources, newest: &ToUpdate, providers: &[Provider], stop: &Stop) -> Done {
    let plugin = &newest.plugin;
    let is_ready = |one: &Update| {
        let now = Has::now(from, one.was.provider);
        match (&one.why_not, &now.unread) {
            (Some(why), _) => Err(why.clone()),
            (None, Some(why)) => Err(format!("Kael can't tell what it has: {why}")),
            _ if !plugin.is_as_read() => Err(format!("{CHANGED_SINCE}. Look for the update again")),
            _ if !now.own(&one.was.id).is_some_and(|now| is_the_one(now, &one.was)) => Err("it changed there since you looked. Look for the update again".into()),
            _ => Ok(()),
        }
    };
    let is_wanted = |one: &&Update| providers.contains(&one.was.provider);
    let of_a_market = |one: &Update| FROM_MARKETPLACES.contains(&one.was.provider);
    let brings_both = is_kaels_copy(plugin) && newest.of.iter().any(|one| is_wanted(&one) && of_a_market(one));
    let of: Vec<(&Held, Result<(), String>)> = newest.of.iter().filter(|one| is_wanted(one) || brings_both && of_a_market(one) && one.why_not.is_none()).map(|one| (&one.was, is_ready(one))).collect();
    let befores: Vec<Option<String>> = of.iter().map(|(was, _)| mark_there(was)).collect();
    let puts = plugin.is_bare && !stop.load(Ordering::Relaxed) && of.iter().any(|(was, ready)| ready.is_ok() && FROM_MARKETPLACES.contains(&was.provider));
    let put = match from.kael.as_deref() {
        Some(user) if puts => kaels::put(user, plugin),
        _ => Ok(()),
    };
    of.into_iter().zip(befores).map(|((was, ready), before)| {
        let put = if FROM_MARKETPLACES.contains(&was.provider) { put.clone() } else { Ok(()) };
        let has_it_already = puts && was.provider == Provider::Claude && is_kaels_copy(plugin);
        let done = ready.and(put).and_then(|()| if stop.load(Ordering::Relaxed) && !has_it_already { Err(format!("{STOPPED}. {KEEPS_ITS_OWN}")) } else { bring(from, plugin, was, before, stop) });
        (was.provider, done)
    }).collect()
}

/// Whether the AI's copy is `now` what it `was`, and as much on.
pub fn is_the_one(now: &Held, was: &Held) -> bool {
    let has = |held: &Held| held.files.as_ref().map(|files| (files.folder.clone(), files.parts.clone()));
    now.version == was.version && has(now) == has(was) && (now.state == State::Off) == (was.state == State::Off)
}

fn mark_there(held: &Held) -> Option<String> {
    mark(&held.files.as_ref()?.folder)
}

/// Have the person's yes to the project's own copy, which stays as it is, outlive the one for all projects.
pub(super) fn keep_the_projects(from: &Sources, user: &Path, was: &Held) -> Result<(), String> {
    let read = if was.provider == Provider::Claude { read_in(from, PATIENCE) } else { return Ok(()) };
    let of_the_project = read.plugins.iter().filter(|listed| listed.place == Place::Project).filter_map(|listed| listed.by(Provider::Claude)).filter(|held| held.id == was.id);
    let covered = of_the_project.filter_map(|held| held.files.clone()).filter_map(|mut files| {
        files.look_at_all(Instant::now() + PATIENCE);
        from.yeses.to(For::ThisProject, Provider::Claude, &was.id, Some(&files), false).filter(|_| from.yeses.has(For::Everywhere, Provider::Claude, &was.id, &files))
    });
    covered.collect::<Vec<_>>().iter().try_for_each(|yes| keep(user, yes))
}

/// `before`: the mark of the files that it had.
fn bring(from: &Sources, plugin: &ToAdd, was: &Held, before: Option<String>, stop: &Stop) -> Result<(), String> {
    let (user, provider) = (from.kael.as_deref().ok_or(NO_FOLDER)?, was.provider);
    if provider == Provider::Antigravity {
        return anew(from, plugin, was, stop, |from| add_to_antigravity(from, plugin, stop));
    }
    let had = Has::now(from, provider);
    let had_a_yes = from.yeses.was_given(For::Everywhere, provider, &was.id);
    if !had_a_yes {
        expect(user, provider, &was.id)?;
    }
    let market = was.id.rsplit_once('@').map_or("", |(_, market)| market);
    let origin = known_as(from, provider, market).unwrap_or_else(|| plugin.offer.origin.clone());
    let others = Others::known(from, user, provider, &had, (&was.id, &origin))?;
    let _at_work = had.while_at_work(from, user, provider)?;
    keep_the_projects(from, user, was)?;
    let done = own_command::update(&from.dir, provider, &was.id, stop);
    let now = Has::now(from, provider);
    let may_be = |why: String| format!("it may be updated already, but {why}");
    others.settle(user, &now).map_err(may_be)?;
    if let Some(why) = &now.unread {
        let meanwhile = Along::by_chance(from, &had, &now, &was.id);
        let cant_tell = format!("Kael can't tell what it has now, and keeps it off: {why}. Careful: {} itself can use it", provider.name());
        return meanwhile.said_with("updated", Err(cant_tell), meanwhile.hold(user));
    }
    let Some(held) = now.own(&was.id) else {
        let instead = Along::by_chance(from, &had, &now, &was.id);
        let gone = format!("{}. It isn't there any more: add {} again", done.err().unwrap_or_else(|| "something went wrong".into()), plugin.offer.name);
        return instead.said_with("updated", Err(gone), instead.hold(user));
    };
    let along = Along::with(from, &had, &now, &was.id);
    let is_held = along.hold(user);
    let is_as_before = before.is_some() && held.files.as_ref().map(|files| &files.folder) == was.files.as_ref().map(|files| &files.folder) && mark_there(held) == before;
    let new: Vec<String> = now.everywhere().filter(|held| provider != Provider::Claude && had.own(&held.id).is_none()).map(|held| held.id.clone()).collect();
    new.iter().try_for_each(|id| expect(user, provider, id)).map_err(may_be)?;
    let is_kept = keep_as_read(from, plugin, provider).map_err(|why| why.replacen("it is added", "it is updated", 1));
    let done = is_kept.and_then(|is_kept| match is_kept {
        Ok(()) => {
            if provider == Provider::Claude {
                forget(user, Provider::Grok, &was.id).map_err(|why| format!("it is updated, but {why}"))?;
            }
            if new.is_empty() { Ok(()) } else { Err(format!("it is updated{}. Kael keeps that off, but {} itself can use it", also_new(&new), provider.name())) }
        }
        Err(_) if is_as_before && provider == Provider::Grok && done.is_ok() => anew(from, plugin, was, stop, |from| add_to(from, plugin, provider, stop)),
        Err(_) if is_as_before => {
            if !had_a_yes {
                forget(user, provider, &was.id)?;
            }
            Err(done.err().map_or_else(|| "it found no newer version".into(), |why| if why == STOPPED { format!("{why}. {KEEPS_ITS_OWN}") } else { why }))
        }
        Err(differs) => Err(match std::iter::once(&was.id).chain(&new).map(|id| turn_off(from, provider, id)).fold(Ok(()), Result::and) {
            Ok(()) if new.is_empty() => format!("{}, so it is off there now{}. Read it on its page before you turn it on again", differs.why(), still_used_here(from, provider, &was.id).map(|why| format!(", but {why}")).unwrap_or_default()),
            Ok(()) => format!("{}, so it is off there now, and so is what came along ({}). Read each on its page before you turn it on", differs.why(), new.join(", ")),
            Err(why) => format!("{}, and Kael couldn't turn it off there ({why}). Kael keeps it off, but {} itself can use it until you turn it off or delete it there{}", differs.why(), provider.name(), also_new(&new)),
        }),
    });
    let is_changed_again = provider == Provider::Claude && (done.is_err() || along.is_more());
    let done = along.undone_after(from, user, &had, done, "updated");
    let is_held = if is_changed_again { Along::by_chance(from, &had, &Has::now(from, provider), &was.id).hold(user).and(is_held) } else { is_held };
    along.said_with("updated", done, is_held)
}

/// Delete the old one and add the new one, where the AI can't do both at once.
fn anew(from: &Sources, plugin: &ToAdd, was: &Held, stop: &Stop, add: impl FnOnce(&Sources) -> Result<(), String>) -> Result<(), String> {
    let is_there = || {
        let now = Has::now(from, was.provider);
        let is_there = now.own(&was.id).is_some();
        now.unread.map_or(Ok(is_there), |why| Err(format!("Kael can't tell what it has now: {why}")))
    };
    let deleted = uninstall(from, was.provider, &was.id, true, stop);
    if is_there()? {
        return Err(deleted.err().unwrap_or_else(|| "it didn't delete the old one".into()));
    }
    add(from).or_else(|why| Err(if is_there()? { why } else { format!("{why}. The old version is deleted there: add {} again", plugin.offer.name) }))
}
