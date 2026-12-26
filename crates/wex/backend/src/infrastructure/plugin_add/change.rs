//! Adding a plugin that the person read, and deleting one.

use std::path::Path;
use std::sync::atomic::Ordering;
use std::time::Instant;

use kael_approval::application::extension_market::installer;
use kael_shared::infrastructure::system_host::SystemHost;
use serde_json::Value;

use super::along::{Along, Standing};
use super::others::Others;
use super::{kaels, own_command, Origin, Stop, ToAdd, ADDS_TO, PATIENCE, STOPPED};
use crate::infrastructure::mcp_list::{Place, Provider};
use crate::infrastructure::plugin_hold::trust_in_codex;
use crate::infrastructure::mcp_project_servers::settings;
use crate::infrastructure::plugin_list::market::{comes_with_now, with_what_it_says_now};
use crate::infrastructure::plugin_list::{expect, forget, is_copy, keep_only, read_in, Files, For, Held, Listed, Sources, State, Why};

const NO_FOLDER: &str = "there is no folder to keep your yes in";

type Done = Vec<(Provider, Result<(), String>)>;

/// Add `plugin` to each of `providers`, with the person's yes to what they read. One that fails
/// leaves the others as they are.
pub fn add(from: &Sources, plugin: &ToAdd, providers: &[Provider], stop: &Stop) -> Done {
    let put = match () {
        () if !plugin.is_as_read() => Err("its files changed since you read them. Open it again to read it as it is now".into()),
        () if plugin.is_bare => put(from, plugin),
        () => Ok(()),
    };
    let done: Done = providers.iter().map(|provider| (*provider, put.clone().and_then(|()| add_to(from, plugin, *provider, stop)))).collect();
    if plugin.is_bare && put.is_ok() {
        tidy(from, &plugin.offer.name);
    }
    done
}

/// Put a plugin that is in no marketplace in Kael's own, unless an AI has another one of its name
/// from there: that one would change with it.
fn put(from: &Sources, plugin: &ToAdd) -> Result<(), String> {
    let user = from.kael.as_deref().ok_or(NO_FOLDER)?;
    let has_it = |provider: &Provider| Has::now(from, *provider).own(&plugin.offer.id()).is_some();
    match ADDS_TO.iter().find(|provider| has_it(provider)) {
        Some(provider) if !kaels::has(user, plugin) => Err(format!("{} has another plugin called {} that you added in Kael: delete that one first", provider.name(), plugin.offer.name)),
        Some(_) => {
            kaels::clean(user, plugin);
            Ok(())
        }
        None => kaels::put(user, plugin),
    }
}

fn add_to(from: &Sources, plugin: &ToAdd, provider: Provider, stop: &Stop) -> Result<(), String> {
    let user = from.kael.as_deref().ok_or(NO_FOLDER)?;
    plugin.of(provider)?;
    let id = plugin.offer.id();
    if stop.load(Ordering::Relaxed) {
        return Err(STOPPED.into());
    }
    let before = Has::now(from, provider);
    if let Some(why) = before.unread {
        return Err(format!("Kael can't tell what it has: {why}"));
    }
    if before.own(&id).is_some() {
        return Err("it got this plugin in the meantime, so Kael left it as it is".into());
    }
    let origin = if plugin.is_bare { Origin::Folder(kaels::folder(user)) } else { plugin.offer.origin.clone() };
    let others = Others::known(from, user, provider, &before, (&id, &origin))?;
    if let Err(why) = own_command::know(from, provider, &plugin.offer.marketplace, &origin, stop).and_then(|()| expect(user, provider, &id)) {
        let now = Has::now(from, provider);
        others.settle(user, &now)?;
        return Along::by_chance(from, &before, &now, &id).hold(user).and(Err(why));
    }
    let done = own_command::install(&from.dir, provider, &id, stop);
    let now = Has::now(from, provider);
    others.settle(user, &now)?;
    if let Some(why) = &now.unread {
        return Err(format!("Kael can't tell whether it was added, and keeps it off: {why}"));
    }
    let along = Along::with(from, &before, &now, &id);
    let is_held = along.hold(user);
    let kept = keep_as_read(from, user, plugin, provider, done, (&before, &now, &along));
    if kept.is_err() {
        Along::by_chance(from, &before, &Has::now(from, provider), &id).hold(user)?;
    }
    along.said_with("added", kept.and(is_held))
}

/// Keep the person's yes to what `provider` has of `plugin` `now`, when that is what they read, and
/// delete it there again when it isn't. `done`: what the provider says of its install.
fn keep_as_read(from: &Sources, user: &Path, plugin: &ToAdd, provider: Provider, done: Result<(), String>, (before, now, along): (&Has, &Has, &Along)) -> Result<(), String> {
    let (read_by, id) = (plugin.of(provider)?, plugin.offer.id());
    let out = |why: Differs| Err(take_out_again(from, user, provider, &id, (before, along), why));
    let Some(mut files) = now.own(&id).map(|held| held.files.clone().unwrap_or_default()) else {
        forget(user, provider, &id)?;
        let why = done.err().unwrap_or_else(|| "it says that it added the plugin, but it isn't there".into());
        return if along.is_more() { out(Differs::NotThere(why)) } else { Err(why) };
    };
    let says_now = from.plugins_of_claude().filter(|_| provider == Provider::Claude).and_then(|plugins| with_what_it_says_now(&plugins, &id, &files.folder));
    let says_more = says_now.as_ref().is_some_and(|now| !now.says_as(&read_by.files));
    let seen = says_now.unwrap_or_else(|| files.clone());
    let end = Instant::now() + PATIENCE;
    files.look_at_all(end);
    if along.is_more() {
        return out(Differs::Others);
    }
    if !files.parts.unread.is_empty() {
        return out(Differs::Unread(files.parts.unread));
    }
    let is_it = is_copy(&plugin.folder, &files.folder, provider, end + PATIENCE) && plugin.is_as_read() && !says_more && !brings_more(&read_by.files, &seen);
    match from.yeses.to(For::Everywhere, provider, &id, Some(&files), false).filter(|_| is_it) {
        Some(yes) => keep_only(user, &yes)?,
        None => return out(Differs::Files),
    }
    let now = Has::now(from, provider);
    let Some(held) = now.own(&id).filter(|held| !held.is_held_back()) else { return out(Differs::Files) };
    match &held.state {
        State::Off if read_by.starts_off => return Err(format!("it is added, but it starts turned off. To turn it on, run: claude plugin enable {id}")),
        State::Off => return Err("it is added, but turned off there".into()),
        State::Unused(why) | State::Broken(why) => return Err(format!("it is added, but {why}")),
        _ => {}
    }
    if held.waits.as_ref().is_some_and(|waits| waits.why == Why::Hooks) {
        trust_in_codex(held).map_err(|why| format!("it is added, but your yes to its hooks didn't reach it: {why}"))?;
    }
    Ok(())
}

/// How what a provider installed differs from what the person read.
enum Differs {
    Files,
    /// Nobody can tell, because these can't be read.
    Unread(Vec<String>),
    /// More plugins came with it.
    Others,
    /// Those came, and the one that the person read didn't, for this reason.
    NotThere(String),
}

/// Whether the installed files run something else than the person read, or have another skill, command,
/// agent or other part.
fn brings_more(read: &Files, installed: &Files) -> bool {
    let all = |files: &Files| [files.parts.skills.clone(), files.parts.commands.clone(), files.parts.agents.clone()];
    read.parts.mark() != installed.parts.mark() || installed.parts.others.iter().any(|other| !read.parts.others.contains(other)) || all(read).iter().zip(all(installed)).any(|(read, installed)| installed.iter().any(|name| !read.contains(name)))
}

/// Delete the plugin `id` that `provider` installed with something else than the person read, have what
/// came along be as it was `before`, and say so. Where that fails Kael keeps it off, but the provider by
/// itself doesn't.
fn take_out_again(from: &Sources, user: &Path, provider: Provider, id: &str, (before, along): (&Has, &Along), differs: Differs) -> String {
    let (why, then) = match &differs {
        Differs::Files => ("it got other files than the ones you read".to_string(), ". Open it again to read the new ones"),
        Differs::Unread(what) => (format!("Kael can't read all that it got ({})", what.join(", ")), ""),
        Differs::Others => (along.why(), along.first()),
        Differs::NotThere(why) => (format!("{why}. Still, {}", along.why()), along.first()),
    };
    let (mut left, mut are_off) = (Vec::new(), true);
    if !matches!(differs, Differs::NotThere(_)) {
        are_off &= expect(user, provider, id).is_ok();
        let _ = own_command::uninstall(&from.dir, provider, id, true, &Stop::default());
        let now = Has::now(from, provider);
        if now.own(id).is_some() || now.unread.is_some() {
            left.push(id.to_string());
        } else {
            let _ = forget(user, provider, id);
        }
    }
    if along.is_more() {
        let (others, others_are_off) = along.undo(from, user, before, id);
        left.extend(others);
        are_off &= others_are_off;
    }
    if left.is_empty() {
        return format!("{why}, so Kael {}{then}", along.undone(matches!(differs, Differs::NotThere(_))));
    }
    let off = if are_off { "Kael keeps that off, but" } else { "Careful:" };
    format!("{why}, and Kael couldn't {undo} {left} there again. {off} {name} itself uses it until you do that in {name}", undo = along.undoing(), left = left.join(", "), name = provider.name())
}

/// The plugins that a provider has now.
pub(super) struct Has {
    /// Its own copies, in this project too.
    all: Vec<Held>,
    everywhere: Vec<String>,
    /// Why nobody can tell which it has, when a settings file of its own can't be read.
    pub(super) unread: Option<String>,
    /// How those of Claude Code stand for all projects.
    pub(super) standing: Standing,
}

impl Has {
    pub(super) fn now(from: &Sources, provider: Provider) -> Self {
        let files = match provider {
            Provider::Claude => vec![from.claude.as_ref().map(|home| home.join("settings.json")), from.plugins_of_claude().map(|plugins| plugins.join("installed_plugins.json"))],
            _ => vec![from.codex.as_ref().map(|home| home.join("config.toml"))],
        };
        let read: Vec<Result<Value, String>> = files.into_iter().map(|file| file.map_or(Ok(None), |file| settings(&file, true)).map(Option::unwrap_or_default)).collect();
        let standing = match read.as_slice() {
            [Ok(on), Ok(installed)] => Standing::read(on, installed),
            _ => Standing::default(),
        };
        let unread = read.into_iter().find_map(Result::err);
        let (mut all, mut everywhere) = (Vec::new(), Vec::new());
        for listed in read_in(&from.with_the_yeses_of_now(), PATIENCE).plugins {
            for held in listed.held.into_iter().filter(|held| held.provider == provider && !held.through_claude) {
                if listed.place == Place::Everywhere {
                    everywhere.push(held.id.clone());
                    all.insert(0, held);
                } else {
                    all.push(held);
                }
            }
        }
        Self { all, everywhere, unread, standing }
    }

    /// The plugins that Claude Code installs with `id`: those that it names, and those that these name.
    /// One without a marketplace is of the same one. `None` when Kael can't read what one of them names.
    pub(super) fn all_needed(&self, from: &Sources, id: &str) -> Option<Vec<String>> {
        let plugins = from.plugins_of_claude()?;
        let (mut found, mut left) = (Vec::new(), vec![id.to_string()]);
        while let Some(id) = left.pop() {
            let Some(held) = self.all.iter().find(|held| held.id == id) else { if self.standing.names(&id) { return None } else { continue } };
            let folder = &held.files.as_ref()?.folder;
            let market = id.rsplit_once('@').map_or("", |(_, market)| market);
            for needed in comes_with_now(&plugins, &id, folder)? {
                let needed = if needed.contains('@') { needed } else { format!("{needed}@{market}") };
                if !found.contains(&needed) {
                    left.push(needed.clone());
                    found.push(needed);
                }
            }
        }
        Some(found)
    }

    /// Its copies for all projects.
    pub(super) fn everywhere(&self) -> impl Iterator<Item = &Held> {
        self.everywhere.iter().filter_map(|id| self.own(id))
    }

    /// Its copy of the plugin `id` for all projects.
    pub(super) fn own(&self, id: &str) -> Option<&Held> {
        self.all.iter().find(|held| held.id == id).filter(|_| self.everywhere.iter().any(|known| known == id))
    }
}

/// Why Kael doesn't delete this copy of a plugin, in a sentence.
pub fn keeps(listed: &Listed, held: &Held) -> Option<String> {
    let name = held.provider.name();
    match held.provider {
        _ if held.through_claude => Some("it uses Claude's, so it goes with that one".into()),
        _ if listed.place != Place::Everywhere => Some("this project brings it: take it out of the project's own files".into()),
        Provider::Claude if held.id.ends_with("@skills-dir") => Some(format!("it is a folder of yours: delete {}", held.files.as_ref().map_or_else(|| "it in ~/.claude/skills".into(), |files| files.folder.display().to_string()))),
        provider if !ADDS_TO.contains(&provider) => Some(format!("delete it in {name} itself")),
        _ => None,
    }
}

/// Delete `listed` from each of `providers`; a pack of Kael's own from Kael, and then the list is
/// empty.
pub fn delete(from: &Sources, listed: &Listed, providers: &[Provider], stop: &Stop) -> Result<Done, String> {
    let user = from.kael.as_deref().ok_or("there is no folder with Kael's settings")?;
    if listed.pack.is_some() {
        return installer::remove(&SystemHost, user, &listed.name).map(|()| Vec::new()).map_err(|e| e.to_string());
    }
    let one = |held: &Held| {
        if let Some(why) = keeps(listed, held) {
            return Err(why);
        }
        if stop.load(Ordering::Relaxed) {
            return Err(STOPPED.into());
        }
        let before = Has::now(from, held.provider);
        let done = own_command::uninstall(&from.dir, held.provider, &held.id, false, stop);
        let now = Has::now(from, held.provider);
        let along = Along::by_chance(from, &before, &now, &held.id);
        along.hold(user)?;
        if let Some(why) = now.unread {
            return Err(format!("Kael can't tell whether it is gone: {why}"));
        }
        if now.own(&held.id).is_some() {
            return along.said_with("deleted", Err(done.err().unwrap_or_else(|| "it says that it deleted the plugin, but it is still there".into())));
        }
        if held.provider == Provider::Claude {
            forget(user, Provider::Grok, &held.id)?;
        }
        along.said_with("deleted", forget(user, held.provider, &held.id))
    };
    let done: Done = listed.held.iter().filter(|held| providers.contains(&held.provider)).map(|held| (held.provider, one(held))).collect();
    let is_kaels = |provider: &Provider| listed.by(*provider).is_some_and(|held| held.id == format!("{}@{}", listed.name, kaels::NAME));
    if done.iter().any(|(provider, done)| done.is_ok() && is_kaels(provider)) {
        tidy(from, &listed.name);
    }
    Ok(done)
}

/// Take the plugin called `name` out of Kael's marketplace once no AI has it.
fn tidy(from: &Sources, name: &str) {
    let id = format!("{name}@{}", kaels::NAME);
    if let Some(user) = from.kael.as_deref().filter(|_| ADDS_TO.into_iter().map(|provider| Has::now(from, provider)).all(|has| has.unread.is_none() && has.own(&id).is_none())) {
        let _ = kaels::take_out(user, name);
    }
}
