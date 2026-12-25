//! The plugins as `/plugins` shows them and takes a yes to one, apart from the conversation: the
//! screen asks for them while it has the terminal.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use kael_approval::application::extension_hooks::trust::project_settings_trusted;
use kael_approval::application::extension_library::Library;
use kael_approval::application::extensions::Places;
use kael_backend::infrastructure::mcp_list::{self, Place, Provider};
use kael_backend::infrastructure::mcp_project_servers;
use kael_backend::infrastructure::plugin_add::{self, is_a_place, Found, Marketplaces, Offer, Stop, ToAdd};
use kael_backend::infrastructure::plugin_hold::{self, News};
use kael_backend::infrastructure::plugin_list::{self, Held, Listed, Sources};
use kael_approval::domain::visible_text::visible;

use super::mcp_host::installed;
use crate::views::mcp_picker::in_a_row;
use crate::render::look::Look;
use crate::render::truncate_to_width;
use crate::views::plugin_screen::{offer_text, Answer, Job, PluginHost, Said, Shelf};

#[derive(Clone)]
pub(super) struct Plugins {
    pub dir: PathBuf,
    pub home: Option<PathBuf>,
    pub local_only: bool,
}

impl Plugins {
    fn sources(&self) -> Sources {
        Sources::of_the_person(&self.dir, self.home.as_deref())
    }

    /// The plugins of every AI, as their files are now, and a command of the person's own that lost
    /// its name to this screen.
    pub fn shelf(&self) -> Shelf {
        let read = plugin_list::read(&self.sources());
        let lib = Library::discover(&Places::from_env(&self.dir), &crate::render::taken_names());
        let shadowed = ["plugin", "plugins"].into_iter().filter_map(|name| lib.problem_of(name)).map(str::to_string);
        let notes = read.unread.iter().map(|why| format!("{why}, so Kael can't tell all of what is installed and on")).chain(shadowed).collect();
        Shelf::new(read.plugins, notes, installed)
    }

    /// Keep the person's answer to `plugin` as it was shown, and say what came of it.
    pub fn take(&self, plugin: &Listed, answer: Answer) -> Said {
        let (line, given) = match answer {
            Answer::Yes => self.keep(plugin),
            Answer::TakeBack => (self.take_back(plugin), Vec::new()),
        };
        let shelf = self.shelf();
        let waits_still = |now: &&Listed| now.name == plugin.name && now.place == plugin.place && now.takes_a_yes().iter().any(|held| given.contains(&held.provider));
        let changed = shelf.plugins.iter().any(|now| waits_still(&now));
        let line = if changed { Err(format!("{} changed while you were reading it, so your yes doesn't count for it. Read it again.", visible(&plugin.name))) } else { line };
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
        let has_hooks = |held: &&Held| held.provider == Provider::Codex && held.files.as_ref().is_some_and(|files| !files.parts.hooks.is_empty());
        let codexs = if plugin.given_here().iter().any(has_hooks) { " Codex keeps the one for its hooks, in case you turn it on there: /hooks in codex takes that back." } else { "" };
        plugin_hold::take_back_yes(&self.dir, plugin).map(|()| format!("You took back your yes to {name}.{codexs}")).map_err(|why| format!("Your yes to {name} is still there: {why}."))
    }

    /// Add `plugin` with the person's yes to it.
    pub fn put(&self, plugin: &ToAdd, to: &[Provider], stop: &Stop) -> Said {
        let done = plugin_add::add(&self.sources(), plugin, to, stop, |_| {});
        let line = told(&done, "Added", "to", &plugin.offer.name, "It works from your next message.");
        Said { shelf: self.shelf(), line }
    }

    pub fn delete_from(&self, plugin: &Listed, from: &[Provider], stop: &Stop) -> Said {
        let line = match plugin_add::delete(&self.sources(), plugin, from, stop, |_| {}) {
            Err(why) => Err(format!("{} is still there: {why}.", visible(&plugin.name))),
            Ok(_) if plugin.pack.is_some() => Ok(format!("Deleted {}.", visible(&plugin.name))),
            Ok(done) => told(&done, "Deleted", "from", &plugin.name, ""),
        };
        Said { shelf: self.shelf(), line }
    }

    /// `plugin` with a note of the servers that Codex has others for: those of the person win there.
    fn with_clashes(&self, mut plugin: ToAdd) -> ToAdd {
        let have = mcp_list::read_without_plugins(&self.dir, self.home.as_deref(), &mcp_project_servers::read(&self.dir, &[])).servers;
        let brings = plugin.of.iter().filter(|(of, _)| *of == Provider::Codex).filter_map(|(_, of)| of.as_ref().ok()).flat_map(|of| &of.files.parts.servers);
        let has_one = |name: &str| have.iter().any(|own| own.name == name && own.by(Provider::Codex).is_some());
        let names: Vec<String> = brings.filter(|server| has_one(&server.name)).map(|server| server.name.clone()).collect();
        if !names.is_empty() {
            plugin.notes.push(format!("Codex has {} of yours already, and keeps to that instead of the plugin's.", if names.len() == 1 { format!("a server called {}", names[0]) } else { format!("servers called {}", in_a_row(&names)) }));
        }
        plugin
    }
}

/// What came of a line that adds or deletes a plugin.
pub(super) enum Typed {
    Done(String),
    /// To read first; with the `version` of what is shown, where the same line adds it then.
    ToRead { page: String, version: Option<String> },
}

/// Such a line: what the plugin is called or where it is, and `only` these AIs when it names some.
pub(super) struct Line {
    pub what: String,
    pub only: Vec<Provider>,
    /// The versions that the person has read.
    pub shown: BTreeSet<String>,
    pub width: usize,
}

impl Plugins {
    /// Add the plugin of `line`, or show it first.
    pub fn typed_add(&self, shelf: &Shelf, line: &Line, lk: &Look) -> Result<Typed, String> {
        let what = line.what.as_str();
        if let Some(why) = self.closed() {
            return Err(why);
        }
        let stop = Stop::default();
        let (place, named) = what.split_once(' ').filter(|(place, _)| is_a_place(place)).unwrap_or((what, ""));
        let (offers, words) = if is_a_place(place) {
            match plugin_add::look_in(place, self.home.as_deref(), &self.dir, &shelf.plugins, &stop)? {
                Found::Plugin(plugin) => return self.put_or_show(shelf, *plugin, line, lk),
                Found::Marketplace(marketplace) => (marketplace.offers, named),
            }
        } else {
            (plugin_add::all(&self.sources(), &stop).found.into_iter().flat_map(|marketplace| marketplace.offers).collect(), what)
        };
        let named: Vec<&Offer> = offers.iter().filter(|offer| offer.name == words || offer.id() == words).collect();
        match named.as_slice() {
            [offer] => self.put_or_show(shelf, plugin_add::read_offer(offer, &shelf.plugins, &stop)?, line, lk),
            [] => {
                let has = |offer: &&Offer| words.to_lowercase().split_whitespace().all(|word| format!("{} {}", offer.name, offer.description).to_lowercase().contains(word));
                let found: Vec<String> = offers.iter().filter(has).take(MOST_NAMED).map(|offer| truncate_to_width(&format!("{}  {}", offer.name, visible(&offer.description)), line.width)).collect();
                if found.is_empty() {
                    return Err(format!("no plugin matches “{}”", visible(words)));
                }
                let end = if is_a_place(place) { format!("/plugins add {place} <name> shows one before it is added") } else { "/plugins add <name> shows one before it is added".into() };
                Ok(Typed::ToRead { page: format!("{}\n{}", found.join("\n"), lk.faint(&end)), version: None })
            }
            several => Err(format!("more than one marketplace has {}. Name one: {}", visible(words), several.iter().map(|offer| offer.id()).collect::<Vec<_>>().join(", "))),
        }
    }

    fn put_or_show(&self, shelf: &Shelf, plugin: ToAdd, Line { what, only, shown, width }: &Line, lk: &Look) -> Result<Typed, String> {
        let plugin = self.with_clashes(plugin);
        let to: Vec<Provider> = plugin.takers().filter(|provider| shelf.providers.contains(provider) && (only.is_empty() || only.contains(provider))).collect();
        let version = plugin.version();
        if !to.is_empty() && shown.contains(&version) {
            return self.put(&plugin, &to, &Stop::default()).line.map(Typed::Done);
        }
        let mut page = offer_text(&plugin, *width, lk);
        let names: Vec<String> = to.iter().map(|provider| provider.name().to_string()).collect();
        page.push_str(&if to.is_empty() { format!("\n{}", lk.decide("No AI that you have can take it.")) } else { format!("\n{}", lk.faint(&format!("That is what you would say yes to. If you trust it, enter the same line again to add it to {}: /plugins add {}", in_a_row(&names), visible(what)))) });
        Ok(Typed::ToRead { page, version: (!to.is_empty()).then_some(version) })
    }

    pub fn typed_delete(&self, shelf: &Shelf, Line { what: name, only, .. }: &Line) -> Result<Typed, String> {
        let named: Vec<&Listed> = shelf.plugins.iter().filter(|plugin| plugin.name.eq_ignore_ascii_case(name)).collect();
        let can = |plugin: &Listed| -> Vec<Provider> { plugin.held.iter().filter(|held| plugin_add::keeps(plugin, held).is_none() && (only.is_empty() || only.contains(&held.provider))).map(|held| held.provider).collect() };
        let Some(plugin) = named.iter().find(|plugin| plugin.pack.is_some() || !can(plugin).is_empty()) else {
            let why = named.iter().flat_map(|plugin| &plugin.held).find_map(|held| Some(format!("{}: {}", held.provider.name(), plugin_add::keeps(named.iter().find(|plugin| plugin.held.contains(held))?, held)?)));
            return Err(why.unwrap_or_else(|| format!("there is no plugin called {}", visible(name))));
        };
        self.delete_from(plugin, &can(plugin), &Stop::default()).line.map(Typed::Done)
    }
}

/// The most plugins that are named where words match more than one.
const MOST_NAMED: usize = 20;

/// What came of adding or deleting the plugin `name`, an AI at a time.
fn told(done: &[(Provider, Result<(), String>)], verb: &str, where_to: &str, name: &str, then: &str) -> Result<String, String> {
    let name = visible(name);
    let good: Vec<String> = done.iter().filter(|(_, done)| done.is_ok()).map(|(provider, _)| provider.name().to_string()).collect();
    let bad: Vec<String> = done.iter().filter_map(|(provider, done)| Some(format!("{}: {}.", provider.name(), done.as_ref().err()?.trim_end_matches('.')))).collect();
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
}

/// What there is to tell of the plugins of a session by itself.
pub(super) fn news(dir: &Path, added: &[PathBuf]) -> Vec<(News, String)> {
    plugin_hold::news(dir, added).into_iter().filter(|(news, _)| *news != News::Unheld || installed(Provider::Antigravity)).collect()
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
        News::Changed if one => format!("what the plugin {shown} runs changed since your yes, so it is off again: {at}/plugins"),
        News::Changed => format!("what the plugins {shown} run changed since your yes, so they are off again: {at}/plugins"),
        News::Unheld => format!("Antigravity runs this project's {plugins} {shown} without asking, and Kael can't hold {them} back: {at}/plugins"),
        News::Unclear => format!("Kael can't read all that the {plugins} {shown} run{}, so {} off: {at}/plugins", if one { "s" } else { "" }, if one { "it stays" } else { "they stay" }),
        News::NoSettings => format!("Claude runs without this project's settings, because Kael can't tell which plugins they turn on: {}. Fix that and they come back", names.join(", ")),
        News::Added => format!("a folder you added turns on the {plugins} {shown}. Kael leaves {them} off: if you want {them}, turn {them} on for yourself in Claude Code"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_kind_of_news_is_a_sentence_that_names_the_plugins() {
        let of = |news: &[(News, &str)]| notices(&news.iter().map(|(news, name)| (*news, name.to_string())).collect::<Vec<_>>(), "");
        assert_eq!(of(&[(News::Project, "a\u{1b}[2J")]), ["this project turns on the plugin a␛[2J. It is off until you say yes: /plugins"]);
        let many = of(&[(News::Project, "a"), (News::Project, "b"), (News::Project, "c"), (News::Project, "d"), (News::Changed, "e"), (News::Changed, "f")]);
        assert_eq!(many, ["this project turns on the plugins a, b, c and 1 more. They are off until you say yes: /plugins", "what the plugins e and f run changed since your yes, so they are off again: /plugins"]);
        assert!(notices(&[(News::Unheld, "x".into())], "run kael here, then ")[0].ends_with("can't hold it back: run kael here, then /plugins"));
        assert!(of(&[(News::Added, "x@m")])[0].contains("leaves it off") && of(&[]).is_empty());
        assert_eq!(of(&[(News::Unclear, "a"), (News::Unclear, "b")]), ["Kael can't read all that the plugins a and b run, so they stay off: /plugins"]);
        assert!(of(&[(News::NoSettings, "x is not valid JSON")])[0].contains("because Kael can't tell which plugins they turn on: x is not valid JSON."));
    }
}
