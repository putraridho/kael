//! The plugins as `/plugins` shows them and takes a yes to one, apart from the conversation: the
//! screen asks for them while it has the terminal.

use std::path::{Path, PathBuf};

use kael_approval::application::extension_hooks::trust::project_settings_trusted;
use kael_approval::application::extension_library::Library;
use kael_approval::application::extensions::Places;
use kael_backend::infrastructure::mcp_list::{self, Place, Provider};
use kael_backend::infrastructure::mcp_project_servers;
use kael_backend::infrastructure::plugin_add::{self, Found, Marketplaces, Offer, Stop, ToAdd};
use kael_backend::infrastructure::plugin_hold::{self, News};
use kael_backend::infrastructure::plugin_list::{self, Held, Listed, Sources, State};
use kael_approval::domain::visible_text::visible;

use super::mcp_host::installed;
use crate::views::mcp_picker::in_a_row;
use crate::views::plugin_screen::{Answer, Job, PluginHost, Said, Shelf};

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
        let read = plugin_list::read(&self.sources());
        let lib = Library::discover(&Places::from_env(&self.dir), &crate::render::taken_names());
        let shadowed = ["plugin", "plugins"].into_iter().filter_map(|name| lib.problem_of(name)).map(str::to_string);
        let notes = read.unread.iter().map(|why| format!("{why}, so Kael can't tell all of what is installed and on")).chain(read.left_out).chain(shadowed).collect();
        Shelf::new(read.plugins, notes, installed)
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
        let fails = |now: &Listed| now.held.iter().filter(|held| given.contains(&held.provider)).find_map(|held| if let State::Broken(why) = &held.state { Some(format!("You said yes to {}, but {} can't use it: {}.", visible(&plugin.name), held.provider.name(), visible(why))) } else { None });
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
        let has_hooks = |held: &&Held| held.provider == Provider::Codex && held.files.as_ref().is_some_and(|files| !files.parts.hooks.is_empty());
        let codexs = if plugin.given().iter().any(has_hooks) { " Codex keeps the one for its hooks, in case you turn it on there: /hooks in codex takes that back." } else { "" };
        let now = |waits: bool| match waits {
            true => " It is off until you say yes again.",
            false if plugin.is_on_by_a_yes() => "",
            false => " It is on as before, and Kael won't hold it back when it changes.",
        };
        plugin_hold::take_back_yes(&self.dir, plugin).map(|waits| format!("You took back your yes to {name}.{}{codexs}", now(waits))).map_err(|why| format!("Your yes to {name} is still there: {why}."))
    }

    /// Add `plugin` with the person's yes to it.
    pub fn put(&self, plugin: &ToAdd, to: &[Provider], stop: &Stop) -> Said {
        let before = plugin_list::read(&self.sources()).plugins;
        let done = plugin_add::add(&self.sources(), plugin, to, stop);
        let line = told(&done, "Added", "to", &plugin.offer.name, "It works from your next message.");
        let shelf = self.shelf();
        let line = with_those_along(line, &before, &shelf.plugins, &plugin.offer.name);
        Said { shelf, line }
    }

    pub fn delete_from(&self, plugin: &Listed, from: &[Provider], stop: &Stop) -> Said {
        let line = match plugin_add::delete(&self.sources(), plugin, from, stop) {
            Err(why) => Err(format!("{} is still there: {why}.", visible(&plugin.name))),
            Ok(_) if plugin.pack.is_some() => Ok(format!("Deleted {}.", visible(&plugin.name))),
            Ok(done) => told(&done, "Deleted", "from", &plugin.name, ""),
        };
        Said { shelf: self.shelf(), line }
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

/// `line`, with the other plugins than `name` that an AI changed along with it, and that Kael keeps off since:
/// Codex brings all of a marketplace to the newest version together.
fn with_those_along(line: Result<String, String>, before: &[Listed], now: &[Listed], name: &str) -> Result<String, String> {
    let was_held = |id: &str, provider: Provider| before.iter().filter_map(|listed| listed.by(provider)).any(|held| held.id == id && held.is_held_back());
    let others = || now.iter().filter(|listed| listed.name != name && listed.place == Place::Everywhere);
    let along = Provider::ALL.into_iter().filter_map(|provider| {
        let names: Vec<String> = others().filter(|listed| listed.by(provider).is_some_and(|held| held.is_held_back() && !was_held(&held.id, provider))).map(|listed| visible(&listed.name)).collect();
        let them = if names.len() == 1 { "it" } else { "them" };
        (!names.is_empty()).then(|| format!("{0} got another version of {1} along with it. Kael keeps {them} off until you say yes (/plugins), but {0} itself already uses {them}.", provider.name(), in_a_row(&names)))
    });
    let along: String = along.map(|said| format!(" {said}")).collect();
    line.map(|said| format!("{said}{along}")).map_err(|why| format!("{why}{along}"))
}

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

/// The rows of `plugin` on the screen as it is now: of two with one name, the one in its folder.
fn its_rows<'a>(shelf: &'a Shelf, plugin: &Listed) -> Vec<&'a Listed> {
    let folders = |listed: &Listed| listed.held.iter().filter_map(|held| Some(held.files.as_ref()?.folder.clone())).collect::<Vec<_>>();
    let was_in = folders(plugin);
    let rows: Vec<&Listed> = shelf.plugins.iter().filter(|now| now.name == plugin.name && now.place == plugin.place).collect();
    let same: Vec<&Listed> = rows.iter().filter(|now| folders(now).iter().any(|folder| was_in.contains(folder))).copied().collect();
    if same.is_empty() { rows } else { same }
}

/// What there is to tell of the plugins of a session by itself.
pub(super) fn news(dir: &Path, added: &[PathBuf]) -> Vec<(News, String)> {
    let counts = |news: &News| match news {
        News::Unheld => installed(Provider::Antigravity),
        News::OnlyGrok => installed(Provider::Grok),
        _ => true,
    };
    plugin_hold::news(dir, added).into_iter().filter(|(news, _)| counts(news)).collect()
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
        News::Python => format!("there is a new file in the {plugins} {shown} that Python can have made, so {} off again. Say yes again: {at}/plugins. Its page says how to keep that from happening", if one { "it is" } else { "they are" }),
        News::OnlyGrok => format!("Grok goes without the {plugins} {shown}, because what it would run isn't what you said yes to: {at}/plugins"),
        News::Unheld => format!("Antigravity runs this project's {plugins} {shown} without asking, and Kael can't hold {them} back: {at}/plugins"),
        News::Unclear => format!("Kael can't read all that the {plugins} {shown} run{}, so {} off: {at}/plugins", if one { "s" } else { "" }, if one { "it stays" } else { "they stay" }),
        News::Renamed => format!("the {plugins} {shown} can be there in the place of one that you said yes to, so {} off until you say yes to {them}: {at}/plugins", if one { "it is" } else { "they are" }),
        News::NoYeses => format!("Kael can't tell which plugins you said yes to, so your own ones wait too: {}. Put that file right: {at}/plugins", names.join(", ")),
        News::NoSettings => format!("Claude runs without this project's settings, because Kael can't tell which plugins they turn on: {}. Fix that and they come back", names.join(", ")),
        News::Added => format!("a folder you added turns on the {plugins} {shown}. Kael leaves {them} off: if you want {them}, turn {them} on for yourself in Claude Code"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_an_ai_changed_along_with_a_plugin_is_said() {
        let of = |name: &str, provider, is_held: bool| {
            let waits = is_held.then(|| plugin_list::Waits { why: plugin_list::Why::Changed, yes: None, hooks: vec![] });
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
    fn each_kind_of_news_is_a_sentence_that_names_the_plugins() {
        let of = |news: &[(News, &str)]| notices(&news.iter().map(|(news, name)| (*news, name.to_string())).collect::<Vec<_>>(), "");
        assert_eq!(of(&[(News::Project, "a\u{1b}[2J")]), ["this project turns on the plugin a␛[2J. It is off until you say yes: /plugins"]);
        let many = of(&[(News::Project, "a"), (News::Project, "b"), (News::Project, "c"), (News::Project, "d"), (News::Changed, "e"), (News::Changed, "f")]);
        assert_eq!(many, ["this project turns on the plugins a, b, c and 1 more. They are off until you say yes: /plugins", "what the plugins e and f run changed since your yes, so they are off again: /plugins"]);
        assert!(notices(&[(News::Unheld, "x".into())], "run kael here, then ")[0].ends_with("can't hold it back: run kael here, then /plugins"));
        assert!(of(&[(News::Added, "x@m")])[0].contains("leaves it off") && of(&[]).is_empty());
        assert_eq!(of(&[(News::Unclear, "a"), (News::Unclear, "b")]), ["Kael can't read all that the plugins a and b run, so they stay off: /plugins"]);
        assert_eq!(of(&[(News::Python, "a")]), ["there is a new file in the plugin a that Python can have made, so it is off again. Say yes again: /plugins. Its page says how to keep that from happening"]);
        assert_eq!(of(&[(News::OnlyGrok, "a")]), ["Grok goes without the plugin a, because what it would run isn't what you said yes to: /plugins"]);
        assert!(of(&[(News::NoSettings, "x is not valid JSON")])[0].contains("because Kael can't tell which plugins they turn on: x is not valid JSON."));
    }
}
