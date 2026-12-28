//! Adding a plugin that the person read, and deleting one.

use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use kael_approval::application::extension_market::installer;
use kael_shared::infrastructure::settings_file;
use kael_shared::infrastructure::system_host::SystemHost;
use serde_json::Value;

use super::along::Along;
use super::look::goes_before;
use super::others::Others;
use super::update::keep_the_projects;
use super::{is_a_name, kaels, CHANGED_SINCE, GOES_WITH_CLAUDES, own_command, Origin, Repo, Source, Stop, ToAdd, FROM_MARKETPLACES, PATIENCE, STOPPED};
use crate::infrastructure::mcp_list::{Place, Provider};
use crate::infrastructure::plugin_hold::trust_in_codex;
use crate::infrastructure::toml_tables;
use crate::infrastructure::mcp_project_servers::settings;
use crate::infrastructure::plugin_list::market::{comes_with_now, with_what_it_says_now};
use crate::infrastructure::plugin_list::{expect, forget, is_copy, keep_only, read_in, AtWork, Files, For, Held, Listed, Sources, Standing, State, Unpacked, LATE};

const STILL_NAMED: &str = "it is deleted, but its name is still in";
/// Where Grok keeps what it installed.
const INSTALLED: &str = "installed-plugins";
/// What a sentence calls one that nobody but the person changes.
pub(super) const YOURS: &str = "folder of yours";
const MEANWHILE: &str = "it got this plugin in the meantime, so Kael left it as it is";
pub(super) const NOT_THERE: &str = "it says that it added the plugin, but it isn't there";
const PLUGINS_OF_ANTIGRAVITY: &str = ".gemini/config/plugins";
pub(super) const NO_FOLDER: &str = "there is no folder to keep your yes in";

pub(super) type Done = Vec<(Provider, Result<(), String>)>;

/// Add `plugin` to each of `providers`, with the person's yes to what they read. One that fails
/// leaves the others as they are.
pub fn add(from: &Sources, plugin: &ToAdd, providers: &[Provider], stop: &Stop) -> Done {
    let is_as_read = if plugin.is_as_read() { Ok(()) } else { Err(format!("{CHANGED_SINCE}. Open it again to read it as it is now")) };
    let put = is_as_read.clone().and_then(|()| if plugin.is_bare && providers.iter().any(|provider| FROM_MARKETPLACES.contains(provider)) { put(from, plugin) } else { Ok(()) });
    let done: Done = FROM_MARKETPLACES.into_iter().chain([Provider::Antigravity, Provider::Grok]).filter(|provider| providers.contains(provider)).map(|provider| (provider, if FROM_MARKETPLACES.contains(&provider) { &put } else { &is_as_read }.clone().and_then(|()| match provider {
        Provider::Antigravity => add_to_antigravity(from, plugin, stop),
        Provider::Grok if uses_claudes(from, &plugin.offer.id()) => Ok(()),
        _ => add_to(from, plugin, provider, stop),
    }))).collect();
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
    match FROM_MARKETPLACES.iter().find(|provider| has_it(provider)) {
        Some(provider) if !kaels::has(user, plugin) => Err(format!("{} has another plugin called {} that you added in Kael: delete that one first", provider.name(), plugin.offer.name)),
        Some(_) => {
            kaels::clean(user, plugin);
            Ok(())
        }
        None => kaels::put(user, plugin),
    }
}

/// Whether Grok loads Claude Code's plugin `id`: its own settings can keep it from that.
fn uses_claudes(from: &Sources, id: &str) -> bool {
    let rows = read_in(&from.with_the_yeses_of_now(), PATIENCE).plugins;
    rows.iter().filter_map(|listed| listed.by(Provider::Grok)).any(|held| held.through_claude && held.id == id && matches!(held.state, State::On | State::Installed))
}

pub(super) fn add_to(from: &Sources, plugin: &ToAdd, provider: Provider, stop: &Stop) -> Result<(), String> {
    let user = from.kael.as_deref().ok_or(NO_FOLDER)?;
    plugin.of(provider)?;
    let id = plugin.id_in(provider);
    if stop.load(Ordering::Relaxed) {
        return Err(STOPPED.into());
    }
    let before = Has::now(from, provider);
    if let Some(why) = before.unread {
        return Err(format!("Kael can't tell what it has: {why}"));
    }
    if before.own(&id).is_some() {
        return Err(MEANWHILE.into());
    }
    if let Some(why) = Some(provider).filter(|provider| *provider == Provider::Grok).and_then(|_| goes_before(&read_in(&from.with_the_yeses_of_now(), PATIENCE).plugins, &id)) {
        return Err(why);
    }
    let origin = if plugin.is_bare { Origin::Folder(kaels::folder(user)) } else { plugin.offer.origin.clone() };
    let others = Others::known(from, user, provider, &before, (&id, &origin))?;
    let _at_work = before.while_at_work(from, user, provider)?;
    let know = || if FROM_MARKETPLACES.contains(&provider) { own_command::know(from, provider, &plugin.offer.marketplace, &origin, stop) } else { Ok(()) };
    if let Err(why) = know().and_then(|()| expect(user, provider, &id)) {
        let now = Has::now(from, provider);
        others.settle(user, &now)?;
        return Along::by_chance(from, &before, &now, &id).hold(user).and(Err(why));
    }
    let done = own_command::install(&from.dir, provider, &id, plugin, stop);
    let now = Has::now(from, provider);
    others.settle(user, &now)?;
    if let Some(why) = &now.unread {
        let meanwhile = Along::by_chance(from, &before, &now, &id);
        return meanwhile.said_with("added", Err(format!("Kael can't tell whether it was added, and keeps it off: {why}")), meanwhile.hold(user));
    }
    let along = Along::with(from, &before, &now, &id);
    let is_held = along.hold(user);
    let kept = keep_what_came(from, user, plugin, provider, done, (&before, &now, &along));
    let is_held = if kept.is_err() { Along::by_chance(from, &before, &Has::now(from, provider), &id).hold(user).and(is_held) } else { is_held };
    along.said_with("added", kept, is_held)
}

/// Keep the person's yes to what `provider` installed when that is what they read, and delete it there
/// again when it isn't. `done`: what the provider says of its install.
fn keep_what_came(from: &Sources, user: &Path, plugin: &ToAdd, provider: Provider, done: Result<(), String>, (before, now, along): (&Has, &Has, &Along)) -> Result<(), String> {
    let (read_by, id) = (plugin.of(provider)?, plugin.id_in(provider));
    let out = |id: Option<&str>, why: Differs| Err(take_out_again(from, user, provider, id, (before, along), why));
    let Some(files) = now.own(&id).map(|held| held.files.clone().unwrap_or_default()) else {
        forget(user, provider, &id)?;
        if let Some(claudes) = claudes_goes_first(from, provider, &id).filter(|_| done.is_ok()) {
            return out(Some(&id), Differs::Hidden(claudes));
        }
        let is_groks = |held: &&Held| provider == Provider::Grok && !before.all.iter().any(|had| had.folder() == held.folder());
        let (instead, others): (Vec<&Held>, Vec<&Held>) = now.all.iter().filter(is_groks).partition(|held| held.given.is_none() && !before.all.iter().any(|had| had.id == held.id) && came_from(held, plugin));
        if !instead.is_empty() {
            return out(None, Differs::Instead(instead.into_iter().map(|held| held.id.clone()).collect()));
        }
        let others: Vec<String> = others.into_iter().map(|held| held.id.clone()).collect();
        let why = done.err().unwrap_or_else(|| NOT_THERE.into()) + &also_new(&others);
        return if along.is_more() { out(None, Differs::Along(format!("{why}. Still, {}", along.why()))) } else { Err(why) };
    };
    let out = |why: Differs| out(Some(&id), why);
    let is_with_it = |held: &&Held| provider == Provider::Grok && held.id != id && held.given.is_none() && !before.all.iter().any(|had| had.id == held.id) && held.files.as_ref().zip(repository(&files.folder)).is_some_and(|(other, root)| other.folder.starts_with(root));
    let others: Vec<String> = now.all.iter().filter(is_with_it).map(|held| held.id.clone()).collect();
    if !others.is_empty() {
        return out(Differs::Others(others));
    }
    if along.is_more() {
        return out(Differs::Along(along.why()));
    }
    let of_a_branch = |why: Differs| if matches!(why, Differs::Files) { named_twice(plugin, provider).map_or(why, Differs::Branch) } else { why };
    keep_as_read(from, plugin, provider)?.or_else(|why| out(of_a_branch(why)))?;
    match Has::now(from, provider).own(&id) {
        Some(held) if held.state == State::Off && read_by.starts_off => Err(format!("it is added, but it starts turned off. To turn it on: /plugins on {} {}", plugin.offer.name, provider.name())),
        Some(held) if held.state == State::Off => Err("it is added, but turned off there".into()),
        _ => Ok(()),
    }
}

/// The repository of `plugin` whose branch `provider` takes, where Kael read the tag of the same name.
/// FOUND with claude 2.1.358 (2026-12-26).
fn named_twice(plugin: &ToAdd, provider: Provider) -> Option<Repo> {
    let origin = if let Origin::Repo(repo) = &plugin.offer.origin { Some(repo) } else { None };
    let source = if let Source::Repo { repo, .. } = &plugin.offer.source { Some(repo) } else { None };
    [origin, source].into_iter().flatten().filter(|_| provider == Provider::Claude).find(|repo| repo.is_named_twice()).cloned()
}

/// The `files` of an installed plugin with what its marketplace says of it now, to compare with what
/// was read; `None` when only the files count. See [`with_what_it_says_now`].
pub(super) fn as_its_marketplace_says(from: &Sources, provider: Provider, id: &str, files: &Files) -> Option<Files> {
    let plugins = from.plugins_of_claude().filter(|_| provider == Provider::Claude);
    plugins.and_then(|plugins| with_what_it_says_now(&plugins, id, &files.folder))
}

/// Keep the person's yes to what `provider` has of `plugin` now, when that is what they read. The
/// outer error is for one that it has as they read it, but that doesn't work.
pub(super) fn keep_as_read(from: &Sources, plugin: &ToAdd, provider: Provider) -> Result<Result<(), Differs>, String> {
    let user = from.kael.as_deref().ok_or(NO_FOLDER)?;
    let (read_by, id) = (plugin.of(provider)?, plugin.id_in(provider));
    let mut files = Has::now(from, provider).own(&id).and_then(|held| held.files.clone()).unwrap_or_default();
    let end = Instant::now() + PATIENCE;
    files.look_at_all(end);
    if !files.parts.unread.is_empty() {
        return Ok(Err(Differs::Unread(files.parts.unread)));
    }
    let says_now = as_its_marketplace_says(from, provider, &id, &files);
    let says_the_same = says_now.as_ref().is_none_or(|now| now.says_as(&read_by.files));
    let is_it = is_copy(&plugin.folder, &files.folder, provider, end + PATIENCE) && plugin.is_as_read() && says_the_same && !brings_more(&read_by.files, says_now.as_ref().unwrap_or(&files));
    match from.yeses.to(For::Everywhere, provider, &id, Some(&files), false).filter(|_| is_it) {
        Some(yes) => keep_only(user, &yes).map_err(|why| format!("it is added, but Kael couldn't keep your yes to it ({why}), so it stays off here until you say yes"))?,
        None => return Ok(Err(Differs::Files)),
    }
    let now = Has::now(from, provider);
    let is_it_still = |held: &&Held| {
        let mut files = held.files.clone().unwrap_or_default();
        files.look_at_all(end + PATIENCE);
        from.with_the_yeses_of_now().yeses.has(For::Everywhere, provider, &id, &files)
    };
    let Some(held) = now.own(&id).filter(is_it_still) else { return Ok(Err(Differs::Files)) };
    match &held.state {
        State::Unused(why) | State::Broken(why) if !held.gives_way_here() => return Err(format!("it is added, but {why}")),
        _ => {}
    }
    trust_in_codex(Some(user), &Held { files: Some(files), ..held.clone() }).map_err(|why| format!("it is added, but your yes to its hooks didn't reach it: {why}. Until you say yes to them there, with /hooks in codex, they don't run"))?;
    Ok(Ok(()))
}

/// Antigravity makes a plugin of its own of the folder that was read, so its files are others. What it
/// starts then still has to be what the person read, or it is deleted there again: nothing keeps
/// Antigravity from a plugin for a turn.
pub(super) fn add_to_antigravity(from: &Sources, plugin: &ToAdd, stop: &Stop) -> Result<(), String> {
    const PROVIDER: Provider = Provider::Antigravity;
    let (read_by, id) = (plugin.of(PROVIDER)?, plugin.id_in(PROVIDER));
    if stop.load(Ordering::Relaxed) {
        return Err(STOPPED.into());
    }
    let folder = from.home.as_ref().ok_or(NO_FOLDER)?.join(PLUGINS_OF_ANTIGRAVITY);
    let before = Has::now(from, PROVIDER);
    if let Some(why) = before.unread {
        return Err(format!("Kael can't tell what it has: {why}"));
    }
    if before.own(&id).is_some() {
        return Err(MEANWHILE.into());
    }
    if folder.join(&id).symlink_metadata().is_ok() {
        return Err(format!("there is something at {} already, which the plugin would go into", folder.join(&id).display()));
    }
    let had = names_in(&folder);
    let done = own_command::install(&from.dir, PROVIDER, &id, plugin, stop);
    let now = Has::now(from, PROVIDER);
    let its_folder = now.own(&id).and_then(|held| Some(held.files.as_ref()?.folder.file_name()?.to_string_lossy().into_owned())).unwrap_or_else(|| id.clone());
    let also = also_new(&names_in(&folder).into_iter().filter(|name| *name != its_folder && !had.contains(name)).collect::<Vec<_>>());
    if let Some(why) = now.unread {
        return Err(format!("Kael can't tell whether it was added: {why}. Careful: Antigravity may use it already{also}"));
    }
    let Some(held) = now.own(&id) else {
        let is_there = folder.join(&id).symlink_metadata().is_ok();
        let at = folder.join(&id).display().to_string();
        let why = match done {
            Err(why) if is_there => format!("{why}. A part of it is still at {at}: delete that before you try again"),
            Err(why) => why,
            Ok(()) if is_there => format!("Kael doesn't know what it made of the plugin. Look at {at}"),
            Ok(()) => NOT_THERE.into(),
        };
        return Err(why + &also);
    };
    let files = held.files.clone().unwrap_or_default();
    let known = commands(&read_by.files);
    let why = match done {
        Err(why) if stop.load(Ordering::Relaxed) => why,
        Err(why) => return Err(format!("{why}. Careful: there is a plugin called {id} there now, which can be a part of this one{also}")),
        Ok(()) if !files.parts.unread.is_empty() => format!("Kael can't read all that it made of the plugin ({})", files.parts.unread.join(", ")),
        Ok(()) if !commands(&files).iter().all(|made| known.contains(made)) || !has_only(&files, &read_by.files) || !plugin.is_as_read() => "it made something else of the plugin than you read".into(),
        Ok(()) if held.state == State::Off => return Err(format!("it is added, but turned off there{also}")),
        Ok(()) if left_out(&files, &read_by.files).is_some() => return Err(format!("it is added, but Antigravity left out {}{also}", left_out(&files, &read_by.files).unwrap_or_default())),
        Ok(()) if !also.is_empty() => return Err(format!("it is added{also}")),
        Ok(()) => return Ok(()),
    };
    let _ = uninstall(from, PROVIDER, &id, true, &Stop::default());
    let now = Has::now(from, PROVIDER);
    Err(if now.unread.is_none() && now.own(&id).is_none() { format!("{why}, so Kael deleted it there again{also}") } else { format!("{why}, and Kael couldn't delete it there again. Careful: Antigravity uses it until you delete it there{also}") })
}

/// The end of a sentence on what came with a plugin, or in the same moment, which stays as it is.
pub(super) fn also_new(others: &[String]) -> String {
    if others.is_empty() { String::new() } else { format!(". Careful: there is more now that you haven't read ({})", others.join(", ")) }
}

fn names_in(folder: &Path) -> Vec<String> {
    let names = std::fs::read_dir(folder).into_iter().flatten().flatten().map(|entry| entry.file_name().to_string_lossy().into_owned());
    names.filter(|name| !name.starts_with('.')).collect()
}

/// How many of the servers and of the hooks that were `read` aren't in what was `made` of them.
fn left_out(made: &Files, read: &Files) -> Option<String> {
    let of = |made: usize, read: usize, what: &str| (made < read).then(|| format!("{} of its {read} {what}", read - made));
    let each = [of(made.parts.servers.len(), read.parts.servers.len(), "MCP servers"), of(made.parts.hooks.len(), read.parts.hooks.len(), "hooks")];
    Some(each.into_iter().flatten().collect::<Vec<_>>().join(" and ")).filter(|said| !said.is_empty())
}

/// Whether each server that was `made` has only words that the one of the same command or address has too,
/// such as those of its environment. A bare number or yes or no says how it runs, and not what.
fn has_only(made: &Files, read: &Files) -> bool {
    let own = |files: &Files| {
        let real = files.folder.canonicalize().unwrap_or_else(|_| files.folder.clone());
        let plain = |value: &Value| without_its_folder(value.to_string(), &[&real, &files.folder]);
        files.parts.servers.iter().map(|server| {
            let more = server.entry.as_object().into_iter().flatten().filter(|(key, value)| !STARTS.contains(&key.as_str()) && (value.is_string() || value.is_array() || value.is_object()));
            (words_of(files, &server.entry), more.map(|(key, value)| (key.clone(), plain(value))).collect::<Vec<_>>())
        }).collect::<Vec<_>>()
    };
    let read = own(read);
    own(made).iter().all(|(words, more)| read.iter().any(|(known, theirs)| known == words && more.iter().all(|one| theirs.contains(one))))
}

/// The words of a server that say what is started or where it is, and of which kind it is.
const STARTS: [&str; 7] = ["command", "args", "url", "serverUrl", "httpUrl", "type", "transport"];

fn without_its_folder(line: String, folders: &[&Path]) -> String {
    let line = ["${CLAUDE_PLUGIN_ROOT}", "$CLAUDE_PLUGIN_ROOT", "${PLUGIN_ROOT}"].iter().fold(line, |line, root| line.replace(root, "<plugin>"));
    folders.iter().fold(line, |line, folder| line.replace(&folder.display().to_string(), "<plugin>"))
}

/// The command or the address in `entry`. An entry that Kael can't read goes in as it is.
fn words_of(files: &Files, entry: &Value) -> String {
    let real = files.folder.canonicalize().unwrap_or_else(|_| files.folder.clone());
    let args = entry["args"].as_array().into_iter().flatten();
    let words = [&entry["command"], &entry["url"], &entry["serverUrl"], &entry["httpUrl"]].into_iter().chain(args).filter_map(Value::as_str);
    let line = words.collect::<Vec<_>>().join(" ");
    let line = if line.trim().is_empty() || entry["command"].is_array() || entry["command"].is_object() { entry.to_string() } else { line };
    without_its_folder(line, &[&real, &files.folder])
}

/// What a plugin starts or connects to, without where its folder is. Antigravity runs a hook in the
/// plugin's folder, so `./x` of one is a file there.
pub(super) fn commands(files: &Files) -> Vec<String> {
    let words = |entry: &Value| words_of(files, entry);
    let in_folder = |line: String| line.replace("\"<plugin>\"", "<plugin>").split(' ').map(|word| {
        let bare = word.trim_start_matches(['"', '\'']);
        bare.strip_prefix("./").map_or_else(|| word.to_string(), |rest| format!("{}<plugin>/{rest}", &word[..word.len() - bare.len()]))
    }).collect::<Vec<_>>().join(" ");
    let sidecars = files.parts.programs.iter().filter(|program| program.kind == "sidecars").map(|program| program.entry.to_string());
    files.parts.servers.iter().map(|server| words(&server.entry)).chain(files.parts.hooks.iter().map(|hook| in_folder(words(&hook.entry)))).chain(sidecars).collect()
}

/// How what a provider installed differs from what the person read.
pub(super) enum Differs {
    Files,
    /// The provider takes the branch, and Kael read the tag of the same name.
    Branch(Repo),
    /// Nobody can tell, because these can't be read.
    Unread(Vec<String>),
    /// These plugins came with it.
    Others(Vec<String>),
    /// More changed along with it in Claude Code: what, in a sentence.
    Along(String),
    /// These came, and the one that the person read didn't.
    Instead(Vec<String>),
    /// Grok takes this one of Claude Code's before it.
    Hidden(String),
}

/// The plugin of Claude Code's that Grok takes before one of its own called `id`.
fn claudes_goes_first(from: &Sources, provider: Provider, id: &str) -> Option<String> {
    let read = if provider == Provider::Grok { read_in(&from.with_the_yeses_of_now(), PATIENCE) } else { return None };
    read.plugins.iter().filter_map(|listed| listed.by(Provider::Grok)).find(|held| held.through_claude && held.id.split('@').next() == Some(id)).map(|held| held.id.clone())
}

impl Differs {
    pub(super) fn why(&self) -> String {
        match self {
            Self::Files => "it got other files than the ones you read".into(),
            Self::Branch(repo) => format!("{} is a branch and a tag: Claude Code takes the branch, and Kael takes the tag", repo.shown()),
            Self::Unread(what) => format!("Kael can't read all that it got ({})", what.join(", ")),
            Self::Others(others) => format!("it got other plugins along with it, which you haven't read ({})", others.join(", ")),
            Self::Along(why) => why.clone(),
            Self::Instead(all) => format!("it got something else than you read ({})", all.join(", ")),
            Self::Hidden(claudes) => format!("Grok takes {claudes} of Claude Code's before it"),
        }
    }
}

/// Whether the installed files run something else than the person read, or have another skill, command,
/// agent or other part.
pub(super) fn brings_more(read: &Files, installed: &Files) -> bool {
    let all = |files: &Files| [files.parts.skills.clone(), files.parts.commands.clone(), files.parts.agents.clone()];
    read.parts.mark() != installed.parts.mark() || installed.parts.others.iter().any(|other| !read.parts.others.contains(other)) || installed.parts.texts.iter().any(|text| !read.parts.texts.contains(text)) || !installed.names_the_apps_of(read) || all(read).iter().zip(all(installed)).any(|(read, installed)| installed.iter().any(|name| !read.contains(name)))
}

/// Delete the plugin `id` that `provider` installed with something else than the person read, have what
/// came along be as it was `before`, and say so. Where that fails Kael keeps it off, but the provider by
/// itself doesn't.
fn take_out_again(from: &Sources, user: &Path, provider: Provider, id: Option<&str>, (before, along): (&Has, &Along), differs: Differs) -> String {
    let is_one = match &differs {
        Differs::Others(_) => false,
        Differs::Instead(all) => all.len() == 1,
        _ => true,
    };
    let is_hidden = matches!(differs, Differs::Hidden(_));
    let why = differs.why();
    let (all, then) = match differs {
        Differs::Files => (Vec::new(), ". Open it again to read the new ones"),
        Differs::Branch(_) => (Vec::new(), ". Name another branch or tag"),
        Differs::Unread(_) => (Vec::new(), ""),
        Differs::Others(others) => (others, ". Add those first"),
        Differs::Along(_) => (Vec::new(), along.first()),
        Differs::Instead(all) => (all, ". Open it again to read what is there now"),
        Differs::Hidden(_) => (Vec::new(), ""),
    };
    let (mut left, mut are_off, mut named) = (Vec::new(), true, None);
    for id in id.map(str::to_string).into_iter().chain(all) {
        are_off &= expect(user, provider, &id).is_ok();
        let done = if before.named.contains(&id) { own_command::uninstall(&from.dir, provider, &id, true, &Stop::default()) } else { uninstall(from, provider, &id, true, &Stop::default()) };
        let failed = is_hidden && done.is_err();
        named = done.err().filter(|why| why.starts_with(STILL_NAMED)).or(named);
        let now = Has::now(from, provider);
        if now.own(&id).is_some() || now.unread.is_some() || failed {
            left.push(id);
        } else {
            let _ = forget(user, provider, &id);
        }
    }
    if along.is_more() {
        let (others, others_are_off) = along.undo(from, user, before);
        left.extend(others);
        are_off &= others_are_off;
    }
    if left.is_empty() {
        let named = named.map(|named| format!(". Careful: {named}")).unwrap_or_default();
        let did = if along.is_more() { along.undone(id.is_none()) } else { format!("deleted {} there again", if is_one { "it" } else { "them all" }) };
        return format!("{why}, so Kael {did}{then}{named}");
    }
    format!("{why}, and {}", along.not_undone(&left, are_off, provider))
}

/// How long Kael looks at what a provider has. A test leaves none from the moment that it writes the file
/// named there.
fn patience() -> Duration {
    let has_none = cfg!(test) && std::env::var_os("KAEL_TEST_LATE").is_some_and(|file| Path::new(&file).exists());
    if has_none { Duration::ZERO } else { PATIENCE }
}

/// The plugins that a provider has now.
pub(super) struct Has {
    /// Its own copies, in this project too.
    pub all: Vec<Held>,
    everywhere: Vec<String>,
    /// Why nobody can tell which it has, when a settings file of its own can't be read.
    pub(super) unread: Option<String>,
    /// Whether that is so of none of them.
    pub(super) has_its_files: bool,
    /// How those of Claude Code stand for all projects.
    pub(super) standing: Standing,
    /// Those that Grok's settings name as on, there or not.
    named: Vec<String>,
}

impl Has {
    /// The files that say what a provider has.
    fn files(from: &Sources, provider: Provider) -> Vec<PathBuf> {
        let files = match provider {
            Provider::Claude => vec![from.claude.as_ref().map(|home| home.join("settings.json")), from.plugins_of_claude().map(|plugins| plugins.join("installed_plugins.json"))],
            Provider::Codex => vec![from.codex.as_ref().map(|home| home.join("config.toml"))],
            Provider::Grok => ["config.toml", "installed-plugins/registry.json"].map(|file| from.grok.as_ref().map(|home| home.join(file))).into(),
            Provider::Antigravity => Vec::new(),
        };
        files.into_iter().flatten().collect()
    }

    /// Have what Claude Code gets or turns on from now on wait for a yes, until what this gives goes.
    pub(super) fn while_at_work(&self, from: &Sources, user: &Path, provider: Provider) -> Result<Option<AtWork>, String> {
        (provider == Provider::Claude).then(|| AtWork::start(user, &Self::files(from, provider), &self.standing)).transpose()
    }

    pub(super) fn now(from: &Sources, provider: Provider) -> Self {
        Self::within(patience(), from, provider)
    }

    pub(super) fn within(patience: Duration, from: &Sources, provider: Provider) -> Self {
        let read: Vec<Result<Value, String>> = Self::files(from, provider).iter().map(|file| settings(file, true).map(Option::unwrap_or_default).map_err(|why| why.to_string())).collect();
        let whole = read.iter().filter_map(|read| read.as_ref().ok()).cloned().collect::<Vec<_>>();
        let standing = if provider == Provider::Claude { Standing::read(&whole) } else { Standing::default() };
        let config = read.first().filter(|_| provider == Provider::Grok).and_then(|config| config.as_ref().ok());
        let named = config.and_then(|config| config["plugins"]["enabled"].as_array()).into_iter().flatten().filter_map(|name| name.as_str().map(str::to_string)).collect();
        let its_folder = from.home.as_ref().map(|home| home.join(PLUGINS_OF_ANTIGRAVITY)).filter(|folder| provider == Provider::Antigravity && folder.is_dir());
        let closed = its_folder.filter(|folder| std::fs::read_dir(folder).is_err()).map(|folder| format!("{} can't be read", folder.display()));
        let unread = read.into_iter().find_map(Result::err).or(closed);
        let has_its_files = unread.is_none();
        let (mut all, mut everywhere) = (Vec::new(), Vec::new());
        let read = read_in(&from.with_the_yeses_of_now(), patience);
        let unread = unread.or(read.unread.into_iter().find(|why| why == LATE));
        for listed in read.plugins {
            for held in listed.held.into_iter().filter(|held| held.provider == provider && !held.through_claude) {
                if listed.place == Place::Everywhere {
                    everywhere.push(held.id.clone());
                    all.insert(0, held);
                } else {
                    all.push(held);
                }
            }
        }
        Self { all, everywhere, unread, has_its_files, standing, named }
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

/// The AIs that have a settings file which can't be read: nobody can tell what they have, and nothing is changed there.
pub fn unreadable(from: &Sources) -> Vec<Provider> {
    Provider::ALL.into_iter().filter(|provider| Has::files(from, *provider).iter().any(|file| settings(file, true).is_err())).collect()
}

/// Whether the person can have installed it for this one project: Claude Code has a place for that.
pub(super) fn can_be_installed_here(held: &Held) -> bool {
    held.provider == Provider::Claude && held.id.contains('@') && !held.id.ends_with("@skills-dir")
}

/// Why Kael doesn't delete this copy of a plugin, in a sentence.
pub fn keeps(listed: &Listed, held: &Held) -> Option<String> {
    match held.provider {
        _ if held.through_claude => Some(GOES_WITH_CLAUDES.into()),
        _ if listed.place != Place::Everywhere && can_be_installed_here(held) => Some("this project brings it, or you installed it only here: take it out of the project's own files, or delete it in Claude Code".into()),
        _ if listed.place != Place::Everywhere => Some("this project brings it: take it out of the project's own files".into()),
        Provider::Claude if held.id.ends_with("@skills-dir") => Some(format!("it is a {YOURS}: delete {}", held.files.as_ref().map_or_else(|| "it in ~/.claude/skills".into(), |files| files.folder.display().to_string()))),
        provider if !FROM_MARKETPLACES.contains(&provider) && !is_a_name(&held.id) => Some("its name is not one that Kael passes on: delete it there yourself".into()),
        Provider::Antigravity if held.files.as_ref().is_some_and(|files| files.folder.is_symlink()) => Some(format!("it is a link to a {YOURS}: delete {}", held.files.as_ref().map(|files| files.folder.display().to_string()).unwrap_or_default())),
        Provider::Antigravity => is_not_clear(held),
        Provider::Grok if held.files.as_ref().is_some_and(|files| !files.folder.components().any(|part| part.as_os_str() == INSTALLED)) => Some(format!("it is a {YOURS}: delete {}", held.files.as_ref().map(|files| files.folder.display().to_string()).unwrap_or_default())),
        Provider::Grok => came_with(held).map(|others| format!("it came with {others}, and Grok can only delete them together. To do that, run: grok plugin uninstall {}", held.id)),
        _ => None,
    }
}

fn sorted(mut all: Vec<String>) -> Vec<String> {
    all.sort();
    all
}

/// The names of the skills and the commands, which Antigravity makes skills of.
fn names(files: &Files) -> Vec<String> {
    sorted([files.parts.skills.clone(), files.parts.commands.clone()].concat())
}

/// Whether both start the same and have the same skills.
pub(super) fn do_the_same(one: &Files, other: &Files) -> bool {
    names(one) == names(other) && sorted(commands(one)) == sorted(commands(other))
}

/// Antigravity's docs don't say whether it deletes by the name in the manifest or by that of the folder,
/// so Kael leaves it to the person where those could be two plugins.
fn is_not_clear(held: &Held) -> Option<String> {
    let folder = &held.files.as_ref()?.folder;
    let called = |folder: &Path| folder.file_name().is_some_and(|name| name == held.id.as_str());
    let others = std::fs::read_dir(folder.parent()?).into_iter().flatten().flatten().map(|entry| entry.path()).filter(|other| other != folder && other.is_dir());
    let is_twice = others.into_iter().any(|other| called(&other) || Unpacked::name_and_version(&other, Provider::Antigravity).0 == held.id);
    (is_twice || !called(folder)).then(|| format!("its folder is not called {}, or another plugin there has that name too, so Kael can't tell which one Antigravity would delete. Delete {} yourself", held.id, folder.display()))
}

/// Whether two providers' copies in one row are one plugin. Grok and Antigravity name no marketplace, so
/// for theirs the version in the manifest and what is in them have to say it. Claude Code gives one
/// without a version that of its commit.
pub fn is_the_same(one: &Held, other: &Held) -> bool {
    let is_alike = |one: &Files, other: &Files| if names(one).is_empty() { !commands(one).is_empty() && sorted(commands(one)) == sorted(commands(other)) } else { names(one) == names(other) };
    if one.id.contains('@') && other.id.contains('@') {
        return one.id == other.id;
    }
    let version = |held: &Held, files: &Files| Unpacked::name_and_version(&files.folder, held.provider).1;
    one.files.as_ref().zip(other.files.as_ref()).is_some_and(|(its, others)| is_alike(its, others) && version(one, its) == version(other, others))
}

/// Whether `held` may be another plugin that only has the name of the others in `listed`: its AI names no
/// marketplace, and it is the same as none of those from one. Where none is, it has to be the same as all.
pub fn can_be_another(listed: &Listed, held: &Held) -> bool {
    let others = || listed.held.iter().filter(|other| other.provider != held.provider && !other.through_claude);
    let mut from_a_market = others().filter(|other| other.id.contains('@')).peekable();
    !held.id.contains('@') && !if from_a_market.peek().is_some() { from_a_market.any(|other| is_the_same(held, other)) } else { others().all(|other| is_the_same(held, other)) }
}

/// The repository in Grok's folder that has the plugin in `folder`.
pub(super) fn repository(folder: &Path) -> Option<&Path> {
    folder.ancestors().find(|at| at.parent().is_some_and(|above| above.ends_with(INSTALLED)))
}

/// Whether Grok got its plugin from where it was just told to get `plugin`.
fn came_from(held: &Held, plugin: &ToAdd) -> bool {
    let Some(root) = held.folder().and_then(repository) else { return false };
    let all = root.parent().and_then(|all| settings(&all.join("registry.json"), true).ok().flatten()).unwrap_or_default();
    let Some(kind) = all["repos"].as_object().into_iter().flatten().map(|(_, repo)| repo).find(|repo| repo["path"].as_str().is_some_and(|path| Path::new(path) == root)).map(|repo| &repo["kind"]) else { return false };
    if let Some(path) = kind["source_path"].as_str() {
        return Path::new(path).canonicalize().ok().is_some_and(|path| plugin.folder.canonicalize().ok() == Some(path));
    }
    let Ok(told) = own_command::for_grok(&plugin.offer, &plugin.folder) else { return false };
    let (repo, folder) = told.split_once('#').map_or((told.as_str(), None), |(repo, folder)| (repo, Some(folder)));
    let plain = |repo: Option<Repo>| repo.map(|repo| Repo { at: None, ..repo });
    let is_there = plain(kind["url"].as_str().and_then(Repo::read)).zip(plain(Repo::read(repo))).is_some_and(|(its, told)| its.is(&told));
    is_there && kind["subdir"].as_str().map(|at| at.trim_matches('/')) == folder.map(|at| at.trim_start_matches("./").trim_matches('/'))
}

/// The plugins that Grok got together with this one, which it updates and deletes together.
pub(super) fn came_with(held: &Held) -> Option<String> {
    let root = repository(&held.files.as_ref()?.folder)?;
    let all = settings(&root.parent()?.join("registry.json"), true).ok().flatten()?;
    let mine = all["repos"].as_object()?.values().find(|repo| repo["path"].as_str().is_some_and(|path| Path::new(path) == root))?;
    let others: Vec<&str> = mine["plugins"].as_object()?.keys().map(String::as_str).filter(|name| *name != held.id).collect();
    (!others.is_empty()).then(|| others.join(", "))
}

/// Have the provider delete its plugin `id`. Grok leaves the name in its settings, which would turn on
/// one of Claude Code's of that name that the person has off, or keep a new one off.
/// FOUND with grok 1.0.116 (2026-12-26).
pub(super) fn uninstall(from: &Sources, provider: Provider, id: &str, keeps_data: bool, stop: &Stop) -> Result<(), String> {
    let done = own_command::uninstall(&from.dir, provider, id, keeps_data, stop);
    let file = from.grok.as_ref().filter(|_| provider == Provider::Grok).map(|home| home.join("config.toml"));
    let is_gone = |has: Has| has.unread.is_none() && has.own(id).is_none();
    if let Some(file) = file.filter(|file| file.is_file() && is_gone(Has::now(from, provider))) {
        settings_file::update(&file, true, |text| ["enabled", "disabled"].iter().try_fold(text.to_string(), |text, list| toml_tables::without(&text, Some("plugins"), list, id))).map_err(|why| format!("{STILL_NAMED} {}: {why}", file.display()))?;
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
        if let Some(why) = keeps(listed, held) {
            return Err(why);
        }
        if stop.load(Ordering::Relaxed) {
            return Err(STOPPED.into());
        }
        keep_the_projects(from, user, held)?;
        let before = Has::now(from, held.provider);
        let done = uninstall(from, held.provider, &held.id, false, stop);
        let now = Has::now(from, held.provider);
        let along = Along::by_chance(from, &before, &now, &held.id);
        let is_held = along.hold(user);
        if let Some(why) = now.unread {
            return along.said_with("deleted", Err(format!("Kael can't tell whether it is gone: {why}")), is_held);
        }
        if let Some(other) = now.own(&held.id).and_then(Held::folder).filter(|other| held.provider == Provider::Grok && Some(*other) != held.folder() && held.folder().is_some_and(|gone| !gone.exists())) {
            return Err(format!("it deleted that one, but has another one called {} from {}. To delete it too, do this again", held.id, other.display()));
        }
        if now.own(&held.id).is_some() {
            let why = done.err().unwrap_or_else(|| "it says that it deleted the plugin, but it is still there".into());
            let is_only_named = held.provider == Provider::Claude && held.files.is_none();
            let why = if is_only_named { format!("its files are gone, and Claude Code deletes only what is installed. To be rid of it, turn it off: /plugins off {} claude", listed.name) } else { why };
            return along.said_with("deleted", Err(why), is_held);
        }
        let of = if is_held.is_err() { Vec::new() } else if held.provider == Provider::Claude { vec![Provider::Grok, Provider::Claude] } else { vec![held.provider] };
        let taken_back = of.into_iter().try_for_each(|provider| forget(user, provider, &held.id)).map_err(|why| format!("it is deleted, but your yes to it couldn't be taken back: {why}"));
        along.said_with("deleted", taken_back.and(if held.provider == Provider::Grok { done } else { Ok(()) }), is_held)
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
