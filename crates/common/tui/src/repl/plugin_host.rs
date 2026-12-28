//! The plugins as `/plugins` shows them and takes a yes to one, apart from the conversation: the
//! screen asks for them while it has the terminal.

use std::path::{Path, PathBuf};

use kael_approval::application::extension_hooks::trust::project_settings_trusted;
use kael_approval::application::extension_library::Library;
use kael_approval::application::extensions::Places;
use kael_backend::infrastructure::mcp_list::{self, Place, Provider};
use kael_backend::infrastructure::mcp_project_servers;
use kael_backend::infrastructure::plugin_add::{self, Found, Marketplaces, Offer, Stop, ToAdd, ToUpdate};
use kael_backend::infrastructure::plugin_hold::{self, News};
use kael_backend::infrastructure::plugin_list::{self, Held, Listed, Sources, State, Why};
use kael_approval::domain::visible_text::visible;

use super::mcp_host::installed;
use crate::views::mcp_picker::in_a_row;
use crate::views::plugin_screen::{Answer, Job, PluginHost, Said, Shelf, UNTOLD};

/// What is said once a command of Grok's took the comments out of its settings.
pub(super) const COMMENTS_GONE: &str = " Grok wrote its config.toml anew for that, and the comments in it are gone.";

#[derive(Clone)]
pub(super) struct Plugins {
    pub dir: PathBuf,
    pub home: Option<PathBuf>,
    pub local_only: bool,
}

impl Plugins {
    pub fn sources(&self) -> Sources {
        Sources::of_the_person(&self.dir, self.home.as_deref())
    }

    /// The plugins of every AI, as their files are now, and a command of the person's own that lost
    /// its name to this screen.
    pub fn shelf(&self) -> Shelf {
        let sources = self.sources();
        let mut read = plugin_hold::read_as_used(&sources);
        read.plugins.iter_mut().filter(|plugin| plugin.description == plugin_add::ADDED).for_each(|plugin| plugin.description.clear());
        let lib = Library::discover(&Places::from_env(&self.dir), &crate::render::taken_names());
        let shadowed = ["plugin", "plugins"].into_iter().filter_map(|name| lib.problem_of(name)).map(str::to_string);
        let notes = read.unread.iter().map(|why| format!("{why}{UNTOLD}")).chain(read.left_out).chain(shadowed).collect();
        let places = sources.kael.as_deref().map(plugin_add::places).unwrap_or_default();
        Shelf { places, unreadable: plugin_add::unreadable(&sources), grok_has_comments: self.groks_comments() > 0, ..Shelf::new(read.plugins, notes, installed) }
    }

    /// Keep the person's answer to `plugin` as it was shown, and say what came of it.
    pub fn take(&self, plugin: &Listed, answer: Answer) -> Said {
        let (line, given) = match answer {
            Answer::Yes => self.keep(plugin),
            Answer::TakeBack => (self.take_back(plugin), Vec::new()),
        };
        let shelf = self.shelf();
        let its = its_rows(&shelf, plugin);
        let changed = its.iter().any(|now| now.takes_a_yes().iter().any(|held| given.contains(&held.provider)));
        let fails = |now: &Listed| now.held.iter().filter(|held| given.contains(&held.provider)).find_map(|held| if let State::Broken(why) | State::Unused(why) = &held.state { Some(format!("You said yes to {}, but {} can't use it: {}.", visible(&plugin.name), held.provider.name(), visible(why))) } else { None });
        let failed = its.into_iter().find_map(fails);
        let line = if let Some(why) = failed { Err(why) } else if changed { Err(format!("{} changed while you were reading it, so your yes doesn't count for it. Read it again.", visible(&plugin.name))) } else { line };
        Said { shelf, line }
    }

    fn keep(&self, plugin: &Listed) -> (Result<String, String>, Vec<Provider>) {
        let (given, failed) = plugin_hold::say_yes(&self.dir, plugin);
        let users: Vec<String> = given.iter().filter(|provider| **provider != Provider::Antigravity).map(|provider| provider.name().to_string()).collect();
        let name = visible(&plugin.name);
        let mut kept = Vec::new();
        if !users.is_empty() {
            let lies_here = plugin.place == Place::Project && plugin.by(Provider::Claude).is_some_and(|held| held.id.ends_with("@skills-dir"));
            let needs_trust = given.contains(&Provider::Claude) && lies_here && !project_settings_trusted(&self.dir);
            let when = if needs_trust { "once you trust this project's settings too: /hooks trust" } else { "from your next message" };
            kept.push(format!("You said yes to {name}. {} can use it {when}.", in_a_row(&users)));
        }
        if given.contains(&Provider::Antigravity) {
            kept.push(format!("Kael won't tell you about {name} in antigravity again, unless it changes."));
        }
        let kept = kept.join(" ");
        let missing: Vec<String> = failed.iter().map(|(provider, why)| format!("Your yes didn't reach {}: {why}.", provider.name())).collect();
        let line = if missing.is_empty() { Ok(kept) } else { Err(format!("{} {kept}", missing.join(" ")).trim().to_string()) };
        (line, given)
    }

    fn take_back(&self, plugin: &Listed) -> Result<String, String> {
        let name = visible(&plugin.name);
        let now = |waits: bool| if waits { " It is off until you say yes again.".into() } else { without_a_yes(plugin) };
        let codexs = codexs_yes(plugin);
        plugin_hold::take_back_yes(&self.dir, plugin).map(|waits| format!("You took back your yes to {name}.{}{codexs}", now(waits))).map_err(|why| format!("Your yes to {name} is still there: {why}."))
    }

    /// Add `plugin` with the person's yes to it. Its page says before when Grok's comments go, but for where Grok
    /// can have Claude Code's.
    pub fn put(&self, plugin: &ToAdd, to: &[Provider], stop: &Stop) -> Said {
        let before = plugin_list::read(&self.sources()).plugins;
        let comments = self.groks_comments();
        let done = plugin_add::add(&self.sources(), plugin, to, stop);
        let shelf = self.shelf();
        let lost = if to.contains(&Provider::Claude) && self.groks_comments() < comments { COMMENTS_GONE } else { "" };
        let is_added = |held: &&Held| held.id == plugin.offer.id() && done.iter().any(|(provider, done)| *provider == held.provider && done.is_ok());
        let here: String = shelf.plugins.iter().flat_map(|listed| &listed.held).filter(is_added).filter_map(goes_on_here).map(|said| format!(" {said}")).collect();
        let line = told(&done, "Added", "to", &plugin.offer.name, &format!("It works from your next message.{here}"));
        let line = with_those_along(line, &before, &shelf.plugins, &plugin.offer.name);
        Said { shelf, line: line.map(|said| said + lost).map_err(|why| why + lost) }
    }

    pub fn delete_from(&self, plugin: &Listed, from: &[Provider], stop: &Stop) -> Said {
        let line = match plugin_add::delete(&self.sources(), plugin, from, stop) {
            Err(why) => Err(format!("{} is still there: {why}.", visible(&plugin.name))),
            Ok(_) if plugin.pack.is_some() => Ok(format!("Deleted {}.", visible(&plugin.name))),
            Ok(done) => told(&done, "Deleted", "from", &plugin.name, ""),
        };
        Said { shelf: self.shelf(), line }
    }

    /// Bring the plugin of `newest` to that version, with the person's yes to it.
    pub fn bring(&self, newest: &ToUpdate, of: &[Provider], stop: &Stop) -> Said {
        let before = plugin_list::read(&self.sources()).plugins;
        let done = plugin_add::update(&self.sources(), newest, of, stop);
        let is_off = |provider: &Provider| newest.of.iter().any(|one| one.was.provider == *provider && one.was.state == State::Off);
        let then = if done.iter().any(|(provider, done)| done.is_ok() && !is_off(provider)) { "It works from your next message." } else { "It is off there, as before." };
        let (shelf, name) = (self.shelf(), &newest.plugin.offer.name);
        let brought = newest.of.iter().map(|one| &one.was).filter(|was| done.iter().any(|(provider, done)| *provider == was.provider && done.is_ok()));
        let now = |was: &Held| shelf.plugins.iter().filter(|listed| listed.place == Place::Everywhere).filter_map(|listed| listed.by(was.provider)).find(|held| held.id == was.id);
        let looked: Vec<(&Held, &Held)> = brought.filter(|was| was.state != State::Off).filter_map(|was| Some((was, now(was)?))).collect();
        let not_yet = not_as_before(name, &looked);
        let then = if not_yet.is_empty() { then.to_string() } else { not_yet.join(" ") };
        let line = told(&done, "Updated", "in", name, &then).map(|said| std::iter::once(said).chain(waits_elsewhere(&shelf, newest, of)).collect::<Vec<_>>().join(" "));
        let line = with_those_along(line, &before, &shelf.plugins, name);
        Said { shelf, line }
    }

    pub fn turn_in(&self, plugin: &Listed, wanted: &[(Provider, bool)], stop: &Stop) -> Said {
        let done = plugin_add::turn(&self.sources(), plugin, wanted, stop);
        let of = |on: bool| done.iter().filter(|(provider, _)| wanted.contains(&(*provider, on))).cloned().collect::<Vec<_>>();
        let lines: Vec<Result<String, String>> = [(true, "Turned on"), (false, "Turned off")].into_iter().map(|(on, verb)| (of(on), verb)).filter(|(done, _)| !done.is_empty()).map(|(done, verb)| told(&done, verb, "in", &plugin.name, "")).collect();
        let is_done = lines.iter().all(Result::is_ok);
        let shelf = self.shelf();
        let on: Vec<Provider> = done.iter().filter(|(provider, done)| done.is_ok() && wanted.contains(&(*provider, true))).map(|(provider, _)| *provider).collect();
        let line = lines.into_iter().map(|line| line.unwrap_or_else(|why| why)).chain(not_yet(&shelf, plugin, &on)).chain(groks_too(&shelf, plugin, &done)).collect::<Vec<_>>().join(" ");
        Said { shelf, line: if is_done { Ok(line) } else { Err(line) } }
    }

    /// How many lines of Grok's settings have a comment: its own command that turns a plugin on or off takes them out.
    pub fn groks_comments(&self) -> usize {
        let text = self.sources().grok.and_then(|home| std::fs::read_to_string(home.join("config.toml")).ok()).unwrap_or_default();
        text.lines().filter(|line| line.contains('#')).count()
    }

    pub fn newest_of(&self, plugin: &Listed, id: Option<&str>, have: &[Listed], stop: &Stop) -> Result<ToUpdate, String> {
        let newest = plugin_add::read_newest(&self.sources(), plugin, id, have, stop)?;
        Ok(ToUpdate { plugin: self.with_clashes(newest.plugin), ..newest })
    }

    /// `plugin` with a note of the servers that Codex has others for: those of the person win there.
    pub fn with_clashes(&self, mut plugin: ToAdd) -> ToAdd {
        let have = mcp_list::read_without_plugins(&self.dir, self.home.as_deref(), &mcp_project_servers::read(&self.dir, &[])).servers;
        let brings = plugin.of.iter().filter(|(of, _)| *of == Provider::Codex).filter_map(|(_, of)| of.as_ref().ok()).flat_map(|of| &of.files.parts.servers);
        let has_one = |name: &str| have.iter().any(|own| own.name == name && own.by(Provider::Codex).is_some());
        let names: Vec<String> = brings.filter(|server| has_one(&server.name)).map(|server| server.name.clone()).collect();
        if !names.is_empty() {
            plugin.note(Some(Provider::Codex), format!("Codex has {} of yours already, and keeps to that instead of the plugin's.", if names.len() == 1 { format!("a server called {}", names[0]) } else { format!("servers called {}", in_a_row(&names)) }));
        }
        plugin
    }
}

/// That Codex has a yes of its own to the plugin's hooks, which stays.
fn codexs_yes(plugin: &Listed) -> &'static str {
    let has_hooks = |held: &&Held| held.provider == Provider::Codex && held.files.as_ref().is_some_and(|files| !files.parts.hooks.is_empty());
    if plugin.given().iter().any(has_hooks) { " Codex keeps your yes to its hooks, in case you turn it on there: /hooks in codex takes that back." } else { "" }
}

/// How a plugin stands once its yes is taken back, and how it gets another.
fn without_a_yes(plugin: &Listed) -> String {
    let can_be_anew = plugin.given().iter().any(|held| plugin_add::keeps(plugin, held).is_none());
    let stands = if plugin.given().iter().all(|held| held.state == State::Off) { "It stays off, and once you turn it on," } else { "It is on as before, and" };
    match plugin.is_on_by_a_yes() {
        true => String::new(),
        false => format!(" {stands} Kael won't hold it back when it changes.{}", if can_be_anew { " To have Kael watch it again, delete it and add it again." } else { "" }),
    }
}

/// `line`, with the other plugins than `name` that an AI changed along with it, and that Kael keeps off since:
/// Codex brings all of a marketplace to the newest version together.
fn with_those_along(line: Result<String, String>, before: &[Listed], now: &[Listed], name: &str) -> Result<String, String> {
    let was_used = |id: &str, provider: Provider| before.iter().filter_map(|listed| listed.by(provider)).any(|held| held.id == id && !held.is_held_back());
    let others = || now.iter().filter(|listed| listed.name != name && listed.place == Place::Everywhere);
    let along = [Provider::Codex].into_iter().filter_map(|provider| {
        let names: Vec<String> = others().filter(|listed| listed.by(provider).is_some_and(|held| held.is_held_back() && was_used(&held.id, provider))).map(|listed| visible(&listed.name)).collect();
        let them = if names.len() == 1 { "it" } else { "them" };
        (!names.is_empty()).then(|| format!("{0} got another version of {1} along with it. Kael keeps {them} off until you say yes (/plugins), but {0} itself already uses {them}.", provider.name(), in_a_row(&names)))
    });
    let along: String = along.map(|said| format!(" {said}")).collect();
    line.map(|said| format!("{said}{along}")).map_err(|why| format!("{why}{along}"))
}

/// Why `plugin` doesn't work yet in those AIs of `on` where it was just turned on.
fn not_yet(shelf: &Shelf, plugin: &Listed, on: &[Provider]) -> Vec<String> {
    let rows = its_rows(shelf, plugin);
    let held: Vec<&Held> = on.iter().filter_map(|provider| rows.iter().find_map(|row| row.by(*provider))).collect();
    trouble(&plugin.name, &held).into_iter().chain(held.iter().filter_map(|held| unsure(held))).collect()
}

/// That Grok, which uses the `plugin` that Claude Code has, has it on or off since that was `done` there.
fn groks_too(shelf: &Shelf, plugin: &Listed, done: &[(Provider, Result<(), String>)]) -> Option<String> {
    done.iter().find(|(provider, _)| *provider == Provider::Claude)?;
    let was = plugin.by(Provider::Grok).filter(|held| held.through_claude)?;
    let now = its_rows(shelf, plugin).into_iter().find_map(|row| row.by(Provider::Grok));
    let is = now.is_some_and(plugin_add::is_on);
    let waits = is && now.is_some_and(Held::is_held_back);
    (!waits && is != plugin_add::is_on(was)).then(|| format!("Grok uses Claude Code's, so it is {} there too.", if is { "on" } else { "off" }))
}

/// What isn't well with the plugin `name` after an update: each AI's as it was, and as it is now.
fn not_as_before(name: &str, looked: &[(&Held, &Held)]) -> Vec<String> {
    let new = looked.iter().filter(|(was, _)| was.state != State::Installed).filter_map(|(_, now)| unsure(now));
    trouble(name, &looked.iter().map(|(_, now)| *now).collect::<Vec<_>>()).into_iter().chain(new).collect()
}

/// That nobody can tell whether the AI loads it.
fn unsure(held: &Held) -> Option<String> {
    (held.state == State::Installed).then(|| format!("Kael can't see whether {} uses it: something that it needs can be missing or too old.", held.provider.name()))
}

/// That this project keeps to a copy of its own, which goes before `held`.
fn goes_on_here(held: &Held) -> Option<String> {
    held.gives_way_here().then(|| format!("In this project, {} goes on with the copy that it has here.", held.provider.name()))
}

/// What of the plugin `name` still waits for a yes, as these AIs have it: in which, where not in all of them.
pub(super) fn waits_for(name: &str, held: &[&Held]) -> Vec<String> {
    let page = format!(": /plugins {}", visible(&crate::command::as_typed(name)));
    let off: Vec<String> = held.iter().filter(|held| held.is_held_back()).map(|held| held.provider.name().to_string()).collect();
    let there = if off.len() < held.len() { format!(" in {}", in_a_row(&off)) } else { String::new() };
    let is_held = (!off.is_empty()).then(|| format!("Kael keeps it off{there} until you say yes to it{page}."));
    let hooks = held.iter().find_map(|held| match &held.state {
        State::NeedsYes(why) if held.waits.as_ref().is_some_and(|waits| waits.why == Why::Hooks) => Some(format!("{why}{}.", if held.can_have_a_yes() { &page } else { "" })),
        _ => None,
    });
    is_held.into_iter().chain(hooks).collect()
}

/// In which other AIs than those `of` an update Kael still keeps the plugin of `newest` off, though they have
/// the newest version.
fn waits_elsewhere(shelf: &Shelf, newest: &ToUpdate, of: &[Provider]) -> Option<String> {
    let is_it = |listed: &&Listed| listed.place == Place::Everywhere && newest.of.iter().any(|one| listed.by(one.was.provider).is_some_and(|held| held.id == one.was.id));
    let listed = shelf.plugins.iter().find(is_it)?;
    let waits: Vec<String> = listed.held.iter().filter(|held| !of.contains(&held.provider) && held.is_held_back()).map(|held| held.provider.name().to_string()).collect();
    (!waits.is_empty()).then(|| format!("Kael keeps it off in {} until you say yes to it: /plugins {}.", in_a_row(&waits), visible(&crate::command::as_typed(&listed.name))))
}

/// Why the plugin `name` doesn't work, as these AIs have it now.
fn trouble(name: &str, held: &[&Held]) -> Vec<String> {
    let fails = held.iter().filter_map(|held| match &held.state {
        _ if held.gives_way_here() => goes_on_here(held),
        State::Unused(why) | State::Broken(why) => Some(format!("It doesn't work in {} yet: {}.", held.provider.name(), visible(why))),
        _ => None,
    });
    waits_for(name, held).into_iter().chain(fails).collect()
}

/// What came of adding or deleting the plugin `name`: what is the same for several AIs is said once.
fn told(done: &[(Provider, Result<(), String>)], verb: &str, where_to: &str, name: &str, then: &str) -> Result<String, String> {
    let name = visible(name);
    let good: Vec<String> = done.iter().filter(|(_, done)| done.is_ok()).map(|(provider, _)| provider.name().to_string()).collect();
    let mut whys: Vec<(&str, Vec<String>)> = Vec::new();
    for (provider, done) in done {
        let Err(why) = done else { continue };
        match whys.iter_mut().find(|(other, _)| other == why) {
            Some((_, names)) => names.push(provider.name().into()),
            None => whys.push((why, vec![provider.name().into()])),
        }
    }
    let bad: Vec<String> = whys.iter().map(|(why, names)| format!("{}: {}.", in_a_row(names), why.trim_end_matches('.'))).collect();
    let said = if good.is_empty() { String::new() } else { format!("{verb} {name} {where_to} {}. {then}", in_a_row(&good)).trim().to_string() };
    if bad.is_empty() { Ok(said) } else { Err(format!("{} {said}", bad.join(" ")).trim().to_string()) }
}

impl PluginHost for Plugins {
    fn answer(&self, plugin: &Listed, answer: Answer) -> Job<Said> {
        let (host, plugin) = (self.clone(), plugin.clone());
        Job::new(move |_| host.take(&plugin, answer)).that_goes_on()
    }

    fn closed(&self) -> Option<String> {
        self.local_only.then(|| "Local-only privacy is on, so Kael doesn't look for plugins. You can turn it off with /privacy.".into())
    }

    fn why_no_update(&self, plugin: &Listed, only: &[Provider]) -> Option<String> {
        plugin_add::stays_at_its_version(&self.sources(), plugin, only)
    }

    fn marketplaces(&self) -> Job<Marketplaces> {
        let host = self.clone();
        Job::new(move |stop| plugin_add::all(&host.sources(), stop))
    }

    fn look_in(&self, place: &str, have: &[Listed]) -> Job<Result<Found, String>> {
        let (host, place, have) = (self.clone(), place.to_string(), have.to_vec());
        Job::new(move |stop| {
            let found = plugin_add::look_in(&place, host.home.as_deref(), &host.dir, &have, stop)?;
            Ok(match found {
                Found::Plugin(plugin) => Found::Plugin(Box::new(host.with_clashes(*plugin))),
                marketplace => marketplace,
            })
        })
    }

    fn read(&self, offer: &Offer, have: &[Listed]) -> Job<Result<ToAdd, String>> {
        let (host, offer, have) = (self.clone(), offer.clone(), have.to_vec());
        Job::new(move |stop| plugin_add::read_offer(&offer, &have, stop).map(|plugin| host.with_clashes(plugin)))
    }

    fn read_again(&self, id: &str, have: &[Listed]) -> Job<Result<ToAdd, String>> {
        let (host, id, have) = (self.clone(), id.to_string(), have.to_vec());
        Job::new(move |stop| plugin_add::read_again(&host.sources(), &id, &have, stop).map(|plugin| host.with_clashes(plugin)))
    }

    fn add(&self, plugin: &ToAdd, to: &[Provider]) -> Job<Said> {
        let (host, plugin, to) = (self.clone(), plugin.clone(), to.to_vec());
        Job::new(move |stop| host.put(&plugin, &to, stop))
    }

    fn delete(&self, plugin: &Listed, from: &[Provider]) -> Job<Said> {
        let (host, plugin, from) = (self.clone(), plugin.clone(), from.to_vec());
        Job::new(move |stop| host.delete_from(&plugin, &from, stop))
    }

    fn newest(&self, plugin: &Listed, id: Option<&str>, have: &[Listed]) -> Job<Result<ToUpdate, String>> {
        let (host, plugin, id, have) = (self.clone(), plugin.clone(), id.map(str::to_string), have.to_vec());
        Job::new(move |stop| host.newest_of(&plugin, id.as_deref(), &have, stop))
    }

    fn update(&self, newest: &ToUpdate, of: &[Provider]) -> Job<Said> {
        let (host, newest, of) = (self.clone(), newest.clone(), of.to_vec());
        Job::new(move |stop| host.bring(&newest, &of, stop))
    }

    fn turn(&self, plugin: &Listed, wanted: &[(Provider, bool)]) -> Job<Said> {
        let (host, plugin, wanted) = (self.clone(), plugin.clone(), wanted.to_vec());
        Job::new(move |stop| host.turn_in(&plugin, &wanted, stop))
    }
}

/// The rows of `plugin` on the screen as it is now: of two with one name, the one in its folder.
pub(super) fn its_rows<'a>(shelf: &'a Shelf, plugin: &Listed) -> Vec<&'a Listed> {
    let folders = |listed: &Listed| listed.held.iter().filter_map(|held| Some(held.files.as_ref()?.folder.clone())).collect::<Vec<_>>();
    let was_in = folders(plugin);
    let rows: Vec<&Listed> = shelf.plugins.iter().filter(|now| now.name == plugin.name && now.place == plugin.place).collect();
    let same: Vec<&Listed> = rows.iter().filter(|now| folders(now).iter().any(|folder| was_in.contains(folder))).copied().collect();
    if same.is_empty() { rows } else { same }
}

/// What there is to tell of the plugins of a session by itself.
pub(super) fn news(dir: &Path, added: &[PathBuf]) -> Vec<(News, String)> {
    plugin_hold::news(dir, added).into_iter().filter(|(news, _)| only_of(*news).is_none_or(installed)).collect()
}

/// The AI that some news is only about.
fn only_of(news: News) -> Option<Provider> {
    match news {
        News::Unheld => Some(Provider::Antigravity),
        News::OnlyGrok => Some(Provider::Grok),
        News::NoAccount => Some(Provider::Codex),
        _ => None,
    }
}

/// A sentence for each kind of news. `at` is where a command is to be typed, when that is not
/// here.
pub(super) fn notices(all: &[(News, String)], at: &str) -> Vec<String> {
    let mut kinds: Vec<News> = all.iter().map(|(news, _)| *news).collect();
    kinds.dedup();
    kinds.into_iter().map(|kind| said(kind, &all.iter().filter(|(news, _)| *news == kind).map(|(_, name)| visible(name)).collect::<Vec<_>>(), at)).collect()
}

fn said(news: News, names: &[String], at: &str) -> String {
    let one = names.len() == 1;
    let (plugins, them) = if one { ("plugin", "it") } else { ("plugins", "them") };
    let more = names.len().saturating_sub(3);
    let shown = if more > 0 { format!("{} and {more} more", names[..3].join(", ")) } else { in_a_row(names) };
    match news {
        News::Project => format!("this project turns on the {plugins} {shown}. {} off until you say yes: {at}/plugins", if one { "It is" } else { "They are" }),
        News::Changed if one => format!("something in the plugin {shown} changed since your yes, so it is off again: {at}/plugins"),
        News::Changed => format!("what the plugins {shown} run changed since your yes, so they are off again: {at}/plugins"),
        News::Unasked => format!("the {plugins} {shown} came or changed without your yes, so {} off until you say yes: {at}/plugins", if one { "it stays" } else { "they stay" }),
        News::Python => format!("there is a new file in the {plugins} {shown} that Python can have made, so {} off again. Say yes again: {at}/plugins. Its page says how to keep that from happening", if one { "it is" } else { "they are" }),
        News::OnlyGrok => format!("Grok goes without the {plugins} {shown}, because what it would run isn't what you said yes to: {at}/plugins"),
        News::Unheld => format!("Antigravity runs this project's {plugins} {shown} without asking, and Kael can't hold {them} back: {at}/plugins"),
        News::Unclear => format!("Kael can't read all that the {plugins} {shown} run{}, or not in time, so {} off: {at}/plugins", if one { "s" } else { "" }, if one { "it stays" } else { "they stay" }),
        News::Away => format!("the files of the {plugins} {shown} aren't here yet, so {} off: {at}/plugins", if one { "it stays" } else { "they stay" }),
        News::Renamed => format!("the {plugins} {shown} can have come in the place of one that you said yes to, or along with it, so {} off until you say yes to {them}: {at}/plugins", if one { "it is" } else { "they are" }),
        News::NoYeses => format!("Kael can't tell which plugins you said yes to, so your own ones wait too: {}. Put that file right: {at}/plugins", names.join(", ")),
        News::NoSettings => format!("Claude runs without this project's settings, because Kael can't tell which plugins they turn on: {}. Fix that and they come back", names.join(", ")),
        News::NoAccount => format!("Codex runs without {}. Fix that and they come back", names.join(", ")),
        News::Added => format!("a folder you added turns on the {plugins} {shown}. Kael leaves {them} off: if you want {them}, turn {them} on for yourself in Claude Code"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plugin_that_was_turned_on_and_does_not_work_yet_says_why() {
        let held = |provider, state| Held { provider, state, waits: None, given: None, id: "demo@m".into(), from: None, is_from_here: false, version: String::new(), files: None, without: vec![], through_claude: false };
        let waits = plugin_list::Waits { why: plugin_list::Why::Changed, yes: None };
        let changed = Held { waits: Some(waits), ..held(Provider::Claude, State::NeedsYes("it changed".into())) };
        let demo = Listed { name: "demo".into(), place: Place::Everywhere, description: String::new(), held: vec![changed, held(Provider::Codex, State::Broken("it lost its files".into())), held(Provider::Grok, State::On)], pack: None };
        let shelf = Shelf { plugins: vec![demo.clone()], ..Shelf::default() };
        assert_eq!(not_yet(&shelf, &demo, &[Provider::Claude, Provider::Codex, Provider::Grok]), ["Kael keeps it off in claude until you say yes to it: /plugins demo.", "It doesn't work in codex yet: it lost its files."]);
        assert_eq!(not_yet(&shelf, &demo, &[Provider::Claude]), ["Kael keeps it off until you say yes to it: /plugins demo."], "it is turned on nowhere else");
        assert!(not_yet(&shelf, &demo, &[Provider::Grok]).is_empty() && not_yet(&shelf, &demo, &[]).is_empty());
        let hooks = |yes| Held { waits: Some(plugin_list::Waits { why: Why::Hooks, yes }), ..held(Provider::Codex, State::NeedsYes("Codex runs its hooks once you say yes".into())) };
        let empty = kael_testkit::temp_folder::Dir::new();
        let mut files = plugin_list::Files { folder: empty.path().into(), ..Default::default() };
        files.look_at_all(std::time::Instant::now() + std::time::Duration::from_secs(9));
        let yes = plugin_list::Yeses::of(None, Path::new("/x")).to(plugin_list::For::Everywhere, Provider::Codex, "demo@m", Some(&files), false);
        assert_eq!(waits_for("demo", &[&hooks(yes)]), ["Codex runs its hooks once you say yes: /plugins demo."]);
        assert_eq!(waits_for("demo", &[&hooks(None)]), ["Codex runs its hooks once you say yes."], "Kael can't take that yes");
        let unsure = Listed { held: vec![held(Provider::Claude, State::Installed)], ..demo };
        let shelf = Shelf { plugins: vec![unsure.clone()], ..Shelf::default() };
        assert_eq!(not_yet(&shelf, &unsure, &[Provider::Claude]), ["Kael can't see whether claude uses it: something that it needs can be missing or too old."]);
    }

    #[test]
    fn an_update_says_where_else_the_newest_version_waits() {
        let held = |provider, waits| Held { provider, state: State::On, waits, given: None, id: "demo@m".into(), from: None, is_from_here: false, version: String::new(), files: None, without: vec![], through_claude: false };
        let waits = || Some(plugin_list::Waits { why: Why::Unasked, yes: None });
        let demo = Listed { name: "demo".into(), place: Place::Everywhere, description: String::new(), held: vec![held(Provider::Claude, None), held(Provider::Codex, waits())], pack: None };
        let shelf = Shelf { plugins: vec![demo], ..Shelf::default() };
        let shop = kael_testkit::temp_folder::Dir::new();
        shop.write("demo/skills/a/SKILL.md", "A");
        let Ok(Found::Plugin(plugin)) = plugin_add::look_in("./demo", None, shop.path(), &[], &Stop::default()) else { panic!("it is a plugin") };
        let one = plugin_add::Update { was: held(Provider::Claude, None), files: None, why_not: None, can_be_another: false };
        let newest = ToUpdate { plugin: *plugin, of: vec![one], notes: vec![] };
        assert_eq!(waits_elsewhere(&shelf, &newest, &[Provider::Claude]).as_deref(), Some("Kael keeps it off in codex until you say yes to it: /plugins demo."));
        assert_eq!(waits_elsewhere(&shelf, &newest, &[Provider::Claude, Provider::Codex]), None, "that is said of what was updated");
    }

    #[test]
    fn what_a_switch_in_claude_code_does_in_grok_is_said() {
        let held = |provider, state, through_claude| Held { provider, state, waits: None, given: None, id: "demo@m".into(), from: None, is_from_here: false, version: String::new(), files: None, without: vec![], through_claude };
        let of = |groks: State, through_claude| Listed { name: "demo".into(), place: Place::Everywhere, description: String::new(), held: vec![held(Provider::Claude, State::On, false), held(Provider::Grok, groks, through_claude)], pack: None };
        let said = |was: Listed, now: State, by: Provider, done| groks_too(&Shelf { plugins: vec![of(now, true)], ..Shelf::default() }, &was, &[(by, done)]);
        assert_eq!(said(of(State::On, true), State::Off, Provider::Claude, Ok(())).as_deref(), Some("Grok uses Claude Code's, so it is off there too."));
        assert_eq!(said(of(State::Off, true), State::On, Provider::Claude, Ok(())).as_deref(), Some("Grok uses Claude Code's, so it is on there too."));
        assert_eq!(said(of(State::Off, true), State::Off, Provider::Claude, Ok(())), None, "Grok's own settings have it off");
        assert_eq!(said(of(State::On, true), State::On, Provider::Claude, Err("no".into())), None);
        let waits = plugin_list::Waits { why: Why::Changed, yes: None };
        let mut changed = of(State::NeedsYes("it changed".into()), true);
        changed.held[1].waits = Some(waits);
        let shelf = Shelf { plugins: vec![changed], ..Shelf::default() };
        assert_eq!(groks_too(&shelf, &of(State::Off, true), &[(Provider::Claude, Ok(()))]), None, "Kael keeps it off there too");
        assert_eq!(said(of(State::On, true), State::Off, Provider::Codex, Ok(())), None);
        assert_eq!(said(of(State::On, false), State::Off, Provider::Claude, Ok(())), None, "that is one of its own");
    }

    #[test]
    fn a_yes_that_is_taken_back_says_how_there_can_be_another() {
        let of_one = |place, given_for, state| {
            let empty = kael_testkit::temp_folder::Dir::new();
            let mut files = plugin_list::Files { folder: empty.path().into(), ..Default::default() };
            files.look_at_all(std::time::Instant::now() + std::time::Duration::from_secs(9));
            let given = plugin_list::Yeses::of(None, Path::new("/x")).to(given_for, Provider::Claude, "demo@m", Some(&files), false).unwrap();
            let held = Held { provider: Provider::Claude, state, waits: None, given: Some(given), id: "demo@m".into(), from: None, is_from_here: false, version: String::new(), files: None, without: vec![], through_claude: false };
            without_a_yes(&Listed { name: "demo".into(), place, description: String::new(), held: vec![held], pack: None })
        };
        let of = |place, given_for| of_one(place, given_for, State::On);
        assert!(of(Place::Everywhere, plugin_list::For::Everywhere).starts_with(" It is on as before, "));
        assert!(of_one(Place::Everywhere, plugin_list::For::Everywhere, State::Off).starts_with(" It stays off, and once you turn it on, Kael won't hold it back when it changes. "));
        assert!(of(Place::Everywhere, plugin_list::For::Everywhere).ends_with(" To have Kael watch it again, delete it and add it again."));
        assert!(!of(Place::Project, plugin_list::For::Everywhere).contains("delete it"), "Kael can't delete that one");
        assert_eq!(of(Place::Project, plugin_list::For::ThisProject), "");
        let shop = kael_testkit::temp_folder::Dir::new();
        shop.write("demo/hooks/hooks.json", r#"{"hooks":{"Stop":[{"hooks":[{"type":"command","command":"bye"}]}]}}"#);
        let Ok(Found::Plugin(demo)) = plugin_add::look_in("./demo", None, shop.path(), &[], &Stop::default()) else { panic!("it is a plugin") };
        let files = demo.of.iter().find_map(|(provider, of)| of.as_ref().ok().filter(|_| *provider == Provider::Codex)).unwrap().files.clone();
        let codexs = |given_for: Option<plugin_list::For>| {
            let given = given_for.map(|given_for| plugin_list::Yeses::of(None, Path::new("/x")).to(given_for, Provider::Codex, "demo@m", Some(&files), false).unwrap());
            let held = Held { provider: Provider::Codex, state: State::On, waits: None, given, id: "demo@m".into(), from: None, is_from_here: false, version: String::new(), files: Some(files.clone()), without: vec![], through_claude: false };
            codexs_yes(&Listed { name: "demo".into(), place: Place::Everywhere, description: String::new(), held: vec![held], pack: None })
        };
        assert!(codexs(Some(plugin_list::For::Everywhere)).starts_with(" Codex keeps your yes to its hooks, ") && codexs(None).is_empty(), "it stands after another sentence");
    }

    #[test]
    fn what_one_ai_did_is_said_beside_the_failure_of_another() {
        let done = [(Provider::Claude, Ok(())), (Provider::Codex, Err("no.".to_string()))];
        assert_eq!(told(&done, "Added", "to", "demo", "Then."), Err("codex: no. Added demo to claude. Then.".into()));
        assert_eq!(told(&done[..1], "Added", "to", "demo", ""), Ok("Added demo to claude.".into()));
        assert_eq!(told(&done[1..], "Added", "to", "demo", "Then."), Err("codex: no.".into()));
        let stopped = [Provider::Claude, Provider::Codex].map(|provider| (provider, Err("you stopped it".to_string())));
        assert_eq!(told(&stopped, "Added", "to", "demo", "Then."), Err("claude and codex: you stopped it.".into()), "it is said once");
    }

    /// Codex keeps to a server of the person's that has the name of one of the plugin's.
    #[cfg(unix)]
    #[test]
    fn a_server_that_codex_has_already_is_noted() {
        let home = kael_testkit::temp_folder::Dir::new();
        let mut test = std::process::Command::new(std::env::current_exe().unwrap());
        test.args(["--ignored", "--exact", "repl::plugin_host::tests::notes_a_server_that_codex_has"]).env("HOME", home.path()).env("CODEX_HOME", home.path().join(".codex")).env("KAEL_CONFIG_DIR", home.path().join("kael")).env_remove("CLAUDE_CONFIG_DIR").env_remove("GROK_HOME").env_remove("XDG_CONFIG_HOME");
        let done = test.output().unwrap();
        assert!(done.status.success(), "{}", String::from_utf8_lossy(&done.stdout));
    }

    #[test]
    #[ignore = "run by a_server_that_codex_has_already_is_noted"]
    fn notes_a_server_that_codex_has() {
        let home = PathBuf::from(std::env::var_os("HOME").unwrap());
        let write = |path: &str, text: &str| {
            std::fs::create_dir_all(home.join(path).parent().unwrap()).unwrap();
            std::fs::write(home.join(path), text).unwrap();
        };
        write("demo/.claude-plugin/plugin.json", r#"{"name":"demo"}"#);
        write("demo/.mcp.json", r#"{"mcpServers":{"mine":{"command":"x"},"other":{"command":"y"}}}"#);
        write(".codex/config.toml", "[mcp_servers.mine]\ncommand = \"z\"\n");
        let host = Plugins { dir: home.clone(), home: Some(home.clone()), local_only: false };
        let Found::Plugin(demo) = plugin_add::look_in("./demo", None, &home, &[], &Stop::default()).unwrap() else { panic!("no plugin") };
        let demo = host.with_clashes(*demo);
        let notes = demo.notes(&[Provider::Codex]).join(" ");
        assert!(notes.contains("Codex has a server called mine of yours already"), "{notes}");
        assert!(!demo.notes(&[Provider::Claude]).join(" ").contains("Codex has a server"), "it is nothing for who has only Claude Code");
    }

    #[test]
    fn what_an_ai_changed_along_with_a_plugin_is_said() {
        let of = |name: &str, provider, is_held: bool| {
            let waits = is_held.then_some(plugin_list::Waits { why: plugin_list::Why::Changed, yes: None });
            let held = Held { provider, state: State::On, waits, given: None, id: format!("{name}@m"), from: None, is_from_here: false, version: String::new(), files: None, without: vec![], through_claude: false };
            Listed { name: name.into(), place: Place::Everywhere, description: String::new(), held: vec![held], pack: None }
        };
        let before = [of("demo", Provider::Codex, false), of("solo", Provider::Codex, false), of("nover", Provider::Codex, false), of("long", Provider::Codex, true)];
        let now = [of("demo", Provider::Codex, true), of("solo", Provider::Codex, true), of("nover", Provider::Codex, true), of("long", Provider::Codex, true)];
        let said = with_those_along(Ok("Updated demo.".into()), &before, &now, "demo").unwrap();
        assert_eq!(said, "Updated demo. codex got another version of solo and nover along with it. Kael keeps them off until you say yes (/plugins), but codex itself already uses them.");
        assert_eq!(with_those_along(Err("no".into()), &before, &before, "demo"), Err("no".into()));
    }

    #[test]
    fn news_of_one_ai_is_only_for_who_has_it() {
        assert_eq!([News::Unheld, News::OnlyGrok, News::NoAccount].map(only_of), [Provider::Antigravity, Provider::Grok, Provider::Codex].map(Some));
        assert_eq!([News::Project, News::Changed, News::Unasked, News::Python, News::Unclear, News::Added, News::NoSettings].map(only_of), [None; 7]);
    }

    #[test]
    fn each_kind_of_news_is_a_sentence_that_names_the_plugins() {
        let of = |news: &[(News, &str)]| notices(&news.iter().map(|(news, name)| (*news, name.to_string())).collect::<Vec<_>>(), "");
        assert_eq!(of(&[(News::Project, "a\u{1b}[2J")]), ["this project turns on the plugin a␛[2J. It is off until you say yes: /plugins"]);
        let many = of(&[(News::Project, "a"), (News::Project, "b"), (News::Project, "c"), (News::Project, "d"), (News::Changed, "e"), (News::Changed, "f")]);
        assert_eq!(many, ["this project turns on the plugins a, b, c and 1 more. They are off until you say yes: /plugins", "what the plugins e and f run changed since your yes, so they are off again: /plugins"]);
        assert!(notices(&[(News::Unheld, "x".into())], "run kael here, then ")[0].ends_with("can't hold it back: run kael here, then /plugins"));
        assert!(of(&[(News::Added, "x@m")])[0].contains("leaves it off") && of(&[]).is_empty());
        assert_eq!(of(&[(News::Unclear, "a"), (News::Unclear, "b")]), ["Kael can't read all that the plugins a and b run, or not in time, so they stay off: /plugins"]);
        assert_eq!(of(&[(News::Python, "a")]), ["there is a new file in the plugin a that Python can have made, so it is off again. Say yes again: /plugins. Its page says how to keep that from happening"]);
        assert_eq!(of(&[(News::Unasked, "a"), (News::Unasked, "b")]), ["the plugins a and b came or changed without your yes, so they stay off until you say yes: /plugins"]);
        assert_eq!(of(&[(News::OnlyGrok, "a")]), ["Grok goes without the plugin a, because what it would run isn't what you said yes to: /plugins"]);
        assert_eq!(of(&[(News::NoAccount, "your plugins, because x is so")]), ["Codex runs without your plugins, because x is so. Fix that and they come back"]);
        assert!(of(&[(News::NoSettings, "x is not valid JSON")])[0].contains("because Kael can't tell which plugins they turn on: x is not valid JSON."));
    }
}
