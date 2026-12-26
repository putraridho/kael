//! Adding a plugin that the person read, and deleting one.

use std::path::Path;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use kael_approval::application::extension_market::installer;
use kael_shared::infrastructure::system_host::SystemHost;

use super::files::is_same;
use super::{kaels, own_command, Origin, Stop, ToAdd, ADDS_TO};
use crate::infrastructure::mcp_list::{Place, Provider};
use crate::infrastructure::plugin_hold::trust_in_codex;
use crate::infrastructure::plugin_list::{expect, forget, keep_only, read, For, Files, Held, Listed, Sources, State, Why};

/// The time that is given to look at all of what was installed.
const PATIENCE: Duration = Duration::from_secs(10);
const STOPPED: &str = "you stopped it";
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
        Some(provider) if !kaels::has(user, plugin) => Err(format!("{} has another plugin called {} that you added in Kael: delete that one first", provider.name(), plugin.offer.name)),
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
    expect(user, provider, &id)?;
    let done = own_command::install(&from.dir, provider, &id, stop);
    let Some(held) = held(from, provider, &id) else {
        forget(user, provider, &id)?;
        return Err(done.err().unwrap_or_else(|| "it says that it added the plugin, but it isn't there".into()));
    };
    let mut files = held.files.clone().ok_or("its files are missing")?;
    files.look_at_all(Instant::now() + PATIENCE);
    let is_it = is_same(&plugin.folder, &files.folder) && plugin.is_as_read() && !brings_more(&read_by.files, &files);
    match from.yeses.to(For::Everywhere, provider, &id, Some(&files), false).filter(|_| is_it) {
        Some(yes) => keep_only(user, &yes)?,
        None => return Err(take_out_again(from, user, provider, &id)),
    }
    let held = self::held(from, provider, &id).unwrap_or(held);
    if held.is_held_back() {
        return Err(take_out_again(from, user, provider, &id));
    }
    if held.state == State::Off {
        return Err("it is added, but turned off there".into());
    }
    if held.waits.as_ref().is_some_and(|waits| waits.why == Why::Hooks) {
        trust_in_codex(&held).map_err(|why| format!("it is added, but your yes to its hooks didn't reach it: {why}"))?;
    }
    done
}

/// Whether the installed files run something else than the person read, or have another skill, command
/// or agent.
fn brings_more(read: &Files, installed: &Files) -> bool {
    let all = |files: &Files| [files.parts.skills.clone(), files.parts.commands.clone(), files.parts.agents.clone()];
    read.parts.mark() != installed.parts.mark() || all(read).iter().zip(all(installed)).any(|(read, installed)| installed.iter().any(|name| !read.contains(name)))
}

/// Delete the plugin `id` that `provider` installed with other files than the ones that the person
/// read, and say so. Where that fails Kael keeps it off, but the provider by itself doesn't.
fn take_out_again(from: &Sources, user: &Path, provider: Provider, id: &str) -> String {
    const OTHERS: &str = "it got other files than the ones you read";
    let not_kept = expect(user, provider, id).err();
    let _ = own_command::uninstall(&from.dir, provider, id, &Stop::default());
    if held(from, provider, id).is_none() {
        let _ = forget(user, provider, id);
        return format!("{OTHERS}, so Kael deleted it there again. Open it again to read the new ones");
    }
    let off = if not_kept.is_none() { "Kael keeps it off, but" } else { "Careful:" };
    format!("{OTHERS}, and Kael couldn't delete it there again. {off} {name} itself uses it until you delete it in {name}", name = provider.name())
}

/// The provider's own copy of the plugin `id` for all projects, as it is now.
fn held(from: &Sources, provider: Provider, id: &str) -> Option<Held> {
    let now = from.with_the_yeses_of_now();
    let own = |listed: Listed| listed.held.into_iter().find(|held| held.provider == provider && held.id == id && !held.through_claude);
    read(&now).plugins.into_iter().filter(|listed| listed.place == Place::Everywhere).find_map(own)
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
        let done = own_command::uninstall(&from.dir, held.provider, &held.id, stop);
        if self::held(from, held.provider, &held.id).is_some() {
            return Err(done.err().unwrap_or_else(|| "it says that it deleted the plugin, but it is still there".into()));
        }
        forget(user, held.provider, &held.id)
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
    if let Some(user) = from.kael.as_deref().filter(|_| ADDS_TO.into_iter().all(|provider| held(from, provider, &id).is_none())) {
        let _ = kaels::take_out(user, name);
    }
}
