//! Adding a plugin that the person read, and deleting one.

use std::path::Path;
use std::sync::atomic::Ordering;
use std::time::Instant;

use kael_approval::application::extension_market::installer;
use kael_shared::infrastructure::settings_file;
use kael_shared::infrastructure::system_host::SystemHost;
use serde_json::Value;

use super::{kaels, own_command, Origin, Stop, ToAdd, FROM_MARKETPLACES, PATIENCE};
use crate::infrastructure::mcp_list::{Place, Provider};
use crate::infrastructure::plugin_hold::trust_in_codex;
use crate::infrastructure::toml_tables;
use crate::infrastructure::mcp_project_servers::settings;
use crate::infrastructure::plugin_list::{expect, forget, is_copy, keep_only, read_in, Files, For, Held, Listed, Sources, State, Why};

/// Where Grok keeps what it installed.
const INSTALLED: &str = "installed-plugins";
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
    let done: Done = FROM_MARKETPLACES.into_iter().chain([Provider::Antigravity, Provider::Grok]).filter(|provider| providers.contains(provider)).map(|provider| (provider, put.clone().and_then(|()| match provider {
        Provider::Antigravity => add_to_antigravity(from, plugin, stop),
        Provider::Grok if Has::now(from, Provider::Claude).own(&plugin.offer.id()).is_some_and(|held| held.state == State::On) => Ok(()),
        _ => add_to(from, plugin, provider, stop),
    }))).collect();
    if plugin.is_bare {
        tidy(from, &plugin.offer.name);
    }
    done
}

/// Put a plugin that is in no marketplace in Kael's own, unless an AI has another one of its name
/// from there: that one would change with it.
fn put(from: &Sources, plugin: &ToAdd) -> Result<(), String> {
    let user = from.kael.as_deref().ok_or(NO_FOLDER)?;
    let has_it = |provider: &Provider| Has::now(from, *provider).own(&plugin.offer.id()).is_some();
    match FROM_MARKETPLACES.iter().find(|provider| has_it(provider)) {
        Some(provider) if !kaels::has(user, plugin) => Err(format!("{} has another plugin called {} that you added in Kael: delete that one first", provider.name(), plugin.offer.name)),
        Some(_) => Ok(()),
        None => kaels::put(user, plugin),
    }
}

fn add_to(from: &Sources, plugin: &ToAdd, provider: Provider, stop: &Stop) -> Result<(), String> {
    let user = from.kael.as_deref().ok_or(NO_FOLDER)?;
    let (read_by, id) = (plugin.of(provider)?, plugin.id_in(provider));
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
    if FROM_MARKETPLACES.contains(&provider) {
        let origin = if plugin.is_bare { Origin::Folder(kaels::folder(user)) } else { plugin.offer.origin.clone() };
        own_command::know(from, provider, &plugin.offer.marketplace, &origin, stop)?;
    }
    expect(user, provider, &id)?;
    let done = own_command::install(&from.dir, provider, &id, plugin, stop);
    let now = Has::now(from, provider);
    let Some(mut files) = now.own(&id).map(|held| held.files.clone().unwrap_or_default()) else {
        if let Some(why) = now.unread {
            return Err(format!("Kael can't tell whether it was added, and keeps it off: {why}"));
        }
        forget(user, provider, &id)?;
        return Err(done.err().unwrap_or_else(|| "it says that it added the plugin, but it isn't there".into()));
    };
    let brings_others = provider == Provider::Claude && (!read_by.needs.is_empty() || !files.says_as(&read_by.files));
    let others = now.all.iter().filter(|held| brings_others && held.id != id && !before.all.iter().any(|had| had.id == held.id)).map(|held| held.id.clone()).collect::<Vec<_>>();
    let out = |why: Differs| Err(take_out_again(from, user, provider, &id, why));
    let end = Instant::now() + PATIENCE;
    files.look_at_all(end);
    if !others.is_empty() {
        return out(Differs::Others(others));
    }
    if !files.parts.unread.is_empty() {
        return out(Differs::Unread(files.parts.unread));
    }
    let is_it = is_copy(&plugin.folder, &files.folder, provider, end + PATIENCE) && plugin.is_as_read() && !brings_more(&read_by.files, &files);
    match from.yeses.to(For::Everywhere, provider, &id, Some(&files), false).filter(|_| is_it) {
        Some(yes) => keep_only(user, &yes)?,
        None => return out(Differs::Files),
    }
    let now = Has::now(from, provider);
    let Some(held) = now.own(&id).filter(|held| !held.is_held_back()) else { return out(Differs::Files) };
    match &held.state {
        State::Off => return Err("it is added, but turned off there".into()),
        State::Unused(why) | State::Broken(why) => return Err(format!("it is added, but {why}")),
        _ => {}
    }
    if held.waits.as_ref().is_some_and(|waits| waits.why == Why::Hooks) {
        trust_in_codex(held).map_err(|why| format!("it is added, but your yes to its hooks didn't reach it: {why}"))?;
    }
    Ok(())
}

/// Antigravity makes a plugin of its own of the folder that was read, so its files are others. What it
/// starts then still has to be what the person read. It has no way to go without a plugin for a turn.
fn add_to_antigravity(from: &Sources, plugin: &ToAdd, stop: &Stop) -> Result<(), String> {
    const PROVIDER: Provider = Provider::Antigravity;
    let (read_by, id) = (plugin.of(PROVIDER)?, plugin.id_in(PROVIDER));
    if stop.load(Ordering::Relaxed) {
        return Err(STOPPED.into());
    }
    if Has::now(from, PROVIDER).own(&id).is_some() {
        return Err("it got this plugin in the meantime, so Kael left it as it is".into());
    }
    let done = own_command::install(&from.dir, PROVIDER, &id, plugin, stop);
    let now = Has::now(from, PROVIDER);
    let Some(held) = now.own(&id) else {
        return Err(done.err().unwrap_or_else(|| "it says that it added the plugin, but it isn't there".into()));
    };
    let files = held.files.clone().unwrap_or_default();
    let known = commands(&read_by.files);
    if !commands(&files).iter().all(|made| known.iter().any(|read| made.contains(read))) {
        return Err("it is added, but it starts something else there than you read: look at its page, and delete it if that isn't what you want".into());
    }
    if held.state == State::Off { Err("it is added, but turned off there".into()) } else { Ok(()) }
}

/// What a plugin starts or connects to, without where its folder is.
fn commands(files: &Files) -> Vec<String> {
    let words = |entry: &Value| {
        let args = entry["args"].as_array().into_iter().flatten();
        let words = [&entry["command"], &entry["url"], &entry["serverUrl"], &entry["httpUrl"]].into_iter().chain(args).filter_map(Value::as_str);
        let line = words.collect::<Vec<_>>().join(" ");
        ["${CLAUDE_PLUGIN_ROOT}", "$CLAUDE_PLUGIN_ROOT", "${PLUGIN_ROOT}", &files.folder.display().to_string()].iter().fold(line, |line, root| line.replace(root, ""))
    };
    files.parts.servers.iter().map(|server| words(&server.entry)).chain(files.parts.hooks.iter().map(|hook| words(&hook.entry))).filter(|line| !line.trim().is_empty()).collect()
}

/// How what a provider installed differs from what the person read.
enum Differs {
    Files,
    /// Nobody can tell, because these can't be read.
    Unread(Vec<String>),
    /// These plugins came with it.
    Others(Vec<String>),
}

/// Whether the installed files run something else than the person read, or have another skill, command
/// or agent.
fn brings_more(read: &Files, installed: &Files) -> bool {
    let all = |files: &Files| [files.parts.skills.clone(), files.parts.commands.clone(), files.parts.agents.clone()];
    read.parts.mark() != installed.parts.mark() || all(read).iter().zip(all(installed)).any(|(read, installed)| installed.iter().any(|name| !read.contains(name)))
}

/// Delete the plugin `id` that `provider` installed with something else than the person read, and
/// say so. Where that fails Kael keeps it off, but the provider by itself doesn't.
fn take_out_again(from: &Sources, user: &Path, provider: Provider, id: &str, differs: Differs) -> String {
    let is_one = !matches!(differs, Differs::Others(_));
    let (why, all, then) = match differs {
        Differs::Files => ("it got other files than the ones you read".to_string(), Vec::new(), ". Open it again to read the new ones"),
        Differs::Unread(what) => (format!("Kael can't read all that it got ({})", what.join(", ")), Vec::new(), ""),
        Differs::Others(others) => (format!("it got other plugins along with it, which you haven't read ({})", others.join(", ")), others, ". Add those first"),
    };
    let (mut left, mut are_off) = (Vec::new(), true);
    for id in std::iter::once(id.to_string()).chain(all) {
        are_off &= expect(user, provider, &id).is_ok();
        let _ = uninstall(from, provider, &id, &Stop::default());
        let now = Has::now(from, provider);
        if now.own(&id).is_some() || now.unread.is_some() {
            left.push(id);
        } else {
            let _ = forget(user, provider, &id);
        }
    }
    if left.is_empty() {
        return format!("{why}, so Kael deleted {} there again{then}", if is_one { "it" } else { "them all" });
    }
    let off = if are_off { "Kael keeps that off, but" } else { "Careful:" };
    format!("{why}, and Kael couldn't delete {left} there again. {off} {name} itself uses it until you delete it in {name}", left = left.join(", "), name = provider.name())
}

/// The plugins that a provider has now.
struct Has {
    /// Its own copies, in this project too.
    all: Vec<Held>,
    everywhere: Vec<String>,
    /// Why nobody can tell which it has, when a settings file of its own can't be read.
    unread: Option<String>,
}

impl Has {
    fn now(from: &Sources, provider: Provider) -> Self {
        let files = match provider {
            Provider::Claude => vec![from.claude.as_ref().map(|home| home.join("settings.json")), from.plugins_of_claude().map(|plugins| plugins.join("installed_plugins.json"))],
            Provider::Codex => vec![from.codex.as_ref().map(|home| home.join("config.toml"))],
            Provider::Grok => ["config.toml", "installed-plugins/registry.json"].map(|file| from.grok.as_ref().map(|home| home.join(file))).into(),
            Provider::Antigravity => Vec::new(),
        };
        let unread = files.into_iter().flatten().find_map(|file| settings(&file, true).err());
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
        Self { all, everywhere, unread }
    }

    /// Its copy of the plugin `id` for all projects.
    fn own(&self, id: &str) -> Option<&Held> {
        self.all.iter().find(|held| held.id == id).filter(|_| self.everywhere.iter().any(|known| known == id))
    }
}

/// Why Kael doesn't delete this copy of a plugin, in a sentence.
pub fn keeps(listed: &Listed, held: &Held) -> Option<String> {
    match held.provider {
        _ if held.through_claude => Some("it uses Claude's, so it goes with that one".into()),
        _ if listed.place != Place::Everywhere => Some("this project brings it: take it out of the project's own files".into()),
        Provider::Claude if held.id.ends_with("@skills-dir") => Some(format!("it is a folder of yours: delete {}", held.files.as_ref().map_or_else(|| "it in ~/.claude/skills".into(), |files| files.folder.display().to_string()))),
        Provider::Grok if held.files.as_ref().is_some_and(|files| !files.folder.components().any(|part| part.as_os_str() == INSTALLED)) => Some(format!("it is a folder of yours: delete {}", held.files.as_ref().map(|files| files.folder.display().to_string()).unwrap_or_default())),
        _ => None,
    }
}

/// Why Grok can't delete only this plugin: it deletes a whole repository.
fn goes_with(from: &Sources, held: &Held) -> Option<String> {
    let root = |held: &Held| held.files.as_ref()?.folder.ancestors().find(|at| at.parent().is_some_and(|above| above.ends_with(INSTALLED))).map(Path::to_path_buf);
    let mine = root(held).filter(|_| held.provider == Provider::Grok)?;
    let others: Vec<String> = Has::now(from, Provider::Grok).all.iter().filter(|other| other.id != held.id && root(other).as_ref() == Some(&mine)).map(|other| other.id.clone()).collect();
    (!others.is_empty()).then(|| format!("it came with {}, and Grok deletes them only together: grok plugin uninstall {}", others.join(", "), held.id))
}

/// Have the provider delete its plugin `id`. Grok leaves the name in its settings, which would turn on
/// one of Claude Code's of that name that the person has off.
/// FOUND with grok 1.0.116 (2026-12-26).
fn uninstall(from: &Sources, provider: Provider, id: &str, stop: &Stop) -> Result<(), String> {
    let done = own_command::uninstall(&from.dir, provider, id, stop);
    let file = from.grok.as_ref().filter(|_| provider == Provider::Grok).map(|home| home.join("config.toml"));
    if let Some(file) = file.filter(|file| file.is_file() && Has::now(from, provider).own(id).is_none()) {
        settings_file::update(&file, true, |text| toml_tables::without(text, Some("plugins"), "enabled", id)).map_err(|why| format!("it is deleted, but still named in {}: {why}", file.display()))?;
    }
    done
}

/// Delete `listed` from each of `providers`; a pack of Kael's own from Kael, and then the list is
/// empty.
pub fn delete(from: &Sources, listed: &Listed, providers: &[Provider], stop: &Stop) -> Result<Done, String> {
    let user = from.kael.as_deref().ok_or("there is no folder with Kael's settings")?;
    if listed.pack.is_some() {
        return installer::remove(&SystemHost, user, &listed.name).map(|()| Vec::new()).map_err(|e| e.to_string());
    }
    let one = |held: &Held| {
        if let Some(why) = keeps(listed, held).or_else(|| goes_with(from, held)) {
            return Err(why);
        }
        if stop.load(Ordering::Relaxed) {
            return Err(STOPPED.into());
        }
        let done = uninstall(from, held.provider, &held.id, stop);
        let now = Has::now(from, held.provider);
        if let Some(why) = now.unread {
            return Err(format!("Kael can't tell whether it is gone: {why}"));
        }
        if now.own(&held.id).is_none() && held.provider == Provider::Grok {
            done.clone()?;
        }
        if now.own(&held.id).is_some() {
            return Err(done.err().unwrap_or_else(|| "it says that it deleted the plugin, but it is still there".into()));
        }
        if held.provider == Provider::Claude {
            forget(user, Provider::Grok, &held.id)?;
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
    if let Some(user) = from.kael.as_deref().filter(|_| FROM_MARKETPLACES.into_iter().map(|provider| Has::now(from, provider)).all(|has| has.unread.is_none() && has.own(&id).is_none())) {
        let _ = kaels::take_out(user, name);
    }
}
