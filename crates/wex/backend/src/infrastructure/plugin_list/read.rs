//! Reading the plugins of all four providers, and Kael's own packs, into one list.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use kael_approval::application::extension_market::listing::{self, State as PackState};
use serde_json::Value;

use super::asked::Sources;
use super::left_out::{hook_key, say_where_grok_gets_nothing, without};
use super::market::{Entry, Markets};
use super::parts::{self, Manifest};
use super::renamed::with_new_names;
use super::whole::{Whole, TOO_SLOW};
use super::yes::{Answer, For, Instead};
use super::{CodexHook, Files, Held, Hook, Listed, Pack, Parts, State, Waits, Why, Yes};
use crate::infrastructure::mcp_list::{shown_file, Place, Provider};
use crate::infrastructure::mcp_project_servers::settings;

mod claude;
mod grok;
pub(in crate::infrastructure) use grok::is_a_name as is_a_name_in_grok;

const NOTHING: &str = "it finds nothing in it that it can use";
const GONE: &str = "its files are missing: install it again";
const NOT_HERE: &str = "this project turns it on, but you haven't installed it. To add it for yourself: /plugins add";
/// How much longer all the files of the plugins that take a yes are read.
const PATIENCE_FOR_ALL: Duration = Duration::from_secs(if cfg!(windows) { 8 } else { 3 });
/// How often what Python made is taken out before Kael gives up: a hook can be running in another
/// session.
const TRIES: usize = 4;
/// The most plugins of one folder that are looked at.
const MOST: usize = 200;
/// How long the files of plugins are read: the screen waits for them, and a repository can bring
/// as many as it likes.
const PATIENCE: Duration = Duration::from_secs(if cfg!(windows) { 5 } else { 1 });

/// What the settings hold.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Read {
    pub plugins: Vec<Listed>,
    /// The settings files that cannot be read, each in a few words.
    pub unread: Vec<String>,
    /// What is not in the list, each in a sentence.
    pub left_out: Vec<String>,
}

pub(in crate::infrastructure) const LATE: &str = "reading all plugins takes too long";

/// Of a plugin that the project turns on: why it doesn't wait for the person, if it doesn't.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Of {
    NotTheirs,
    /// They turned it off themselves.
    TurnedOff,
    /// Its manifest has it start off.
    StartsOff,
}

/// Why a copy of which this is `unread` waits, where it is only that.
pub(super) fn unclear(unread: &[String], can_say_yes: bool) -> String {
    if unread == [TOO_SLOW] { "it is so large that Kael couldn't read all of it in time, so it stays off for now".into() } else { reason(Why::Unclear, can_say_yes, &[]) }
}

/// How a copy stands: see [`Held`].
struct Stands {
    state: State,
    waits: Option<Waits>,
    given: Option<Yes>,
}

impl From<State> for Stands {
    fn from(state: State) -> Self {
        Self { state, waits: None, given: None }
    }
}

/// Of a plugin of Claude Code's in Grok.
const UNCLEAR_IN_CLAUDE: &str = "Kael can't read all of it in Claude Code, so nobody can tell whether it is still what you said yes to. It stays off until you say yes to it here";
const LOST: &str = "Kael can't tell what you said yes to";

/// `new`: the files that are all that changed, where Kael couldn't take them out.
fn reason(why: Why, can_say_yes: bool, new: &[PathBuf]) -> String {
    if let [first, others @ ..] = new {
        let more = if others.is_empty() { String::new() } else { format!(" and {} more", others.len()) };
        return format!("there is a new file in it since your yes, so it is off again: {}{more}. Python makes such files. To keep it on, set PYTHONDONTWRITEBYTECODE=1 for its hook, and say yes again", first.display());
    }
    match why {
        Why::Project => "this project turns it on, so it stays off until you say yes",
        Why::Changed | Why::Python => "something in it changed since your yes, so it is off again",
        Why::Unasked => "it came or changed without your yes, so it stays off until you say yes",
        Why::Unclear => "Kael can't read all of it, so it stays off",
        Why::Away => "its files aren't here, so it stays off",
        Why::Hooks if can_say_yes => "Codex runs its hooks once you say yes",
        Why::Hooks => "Codex runs its hooks once you say yes there: open codex, then /hooks. Kael can't read all of the plugin",
        Why::Renamed => "it came in the place of one that you said yes to",
        Why::Unheld => "Antigravity runs it in this project without asking, and Kael can't hold it back",
    }
    .into()
}

/// Why a plugin waits that came in the place of another one.
fn came_for(instead: &Instead) -> String {
    match instead {
        Instead::Of(old) => format!("its marketplace put it in the place of {}, which you said yes to. It stays off until you say yes to this one", named(old).0),
        Instead::With(old) => format!("{}, which you said yes to, brought it along. It stays off until you say yes to this one", named(old).0),
        Instead::ByItself => "Claude Code installed it by itself for another plugin, and nothing that you have now needs it. It stays off until you say yes to it".into(),
        Instead::MaybeOf(old) => format!("{}, which you said yes to, wasn't on any more when this one came, so this one can be there in its place. It stays off until you say yes to it", named(old).0),
    }
}

impl Sources {
    /// How the project's own copy of a plugin that the person has too stands: a yes to these files for
    /// either counts.
    fn of_two(&self, provider: Provider, id: &str, mut files: Option<&mut Files>, end: Instant) -> Stands {
        if self.yeses.was_given(For::Everywhere, provider, id) {
            let stands = self.stands(provider, id, None, files.as_deref_mut(), State::On, end);
            if stands.given.is_some() {
                return stands;
            }
        }
        self.stands(provider, id, Some(Of::NotTheirs), files, State::On, end)
    }

    /// How a copy stands that the person has off for all projects, with their yes where they gave one to it
    /// as it is.
    fn off(&self, provider: Provider, id: &str, files: Option<&mut Files>, end: Instant) -> Stands {
        let is_asked = !self.asks_for_none && self.yeses.was_given(For::Everywhere, provider, id);
        let answer = files.filter(|_| is_asked).map(|files| {
            let mut files = files.clone();
            files.look_at_all(end);
            self.yeses.answer(For::Everywhere, provider, id, Some(&files), false)
        });
        Stands { given: if let Some(Answer::Yes(yes)) = answer { Some(yes) } else { None }, ..State::Off.into() }
    }

    /// How a copy stands that is `on` once the person has said the yes that it takes, if it takes
    /// one: one that a project turns on always does, and another once there was a yes to
    /// something else.
    /// The files of one that takes a yes are looked at whole, until `end`.
    fn stands(&self, provider: Provider, id: &str, of_project: Option<Of>, files: Option<&mut Files>, on: State, end: Instant) -> Stands {
        let Some(files) = files else { return State::Broken(if of_project.is_some() { format!("{NOT_HERE} {}", named(id).0) } else { GONE.into() }).into() };
        let given_for = if of_project.is_some() { For::ThisProject } else { For::Everywhere };
        let was_given = self.yeses.was_given(given_for, provider, id);
        if of_project.is_none() && !was_given {
            return on.into();
        }
        if !self.asks_for_none {
            files.look_at_all(end);
        } else if was_given {
            files.look_at_all_for_a_turn(end);
        }
        let can_be_read = files.parts.unread.is_empty();
        let is_off = of_project == Some(Of::TurnedOff);
        let mut answer = self.yeses.answer(given_for, provider, id, Some(files), is_off);
        for _ in 0..TRIES {
            let Answer::Changed(new) = &answer else { break };
            if new.is_empty() || !self.is_an_ais_copy(&files.folder) {
                break;
            }
            files.without_pythons(new, end);
            answer = self.yeses.answer(given_for, provider, id, Some(files), is_off);
        }
        let is_off_unasked = !matches!(answer, Answer::Changed(_) | Answer::Unasked) && matches!(of_project, Some(Of::TurnedOff | Of::StartsOff));
        let new = if let Answer::Changed(new) = &answer { new.clone() } else { Vec::new() };
        let instead = if let Answer::Instead(instead) = &answer { Some(instead.clone()) } else { None };
        let why = match answer {
            Answer::Yes(yes) => return Stands { state: on, waits: None, given: Some(yes) },
            Answer::Never if of_project.is_none() => return on.into(),
            _ if !can_be_read => Why::Unclear,
            Answer::Changed(new) => if new.is_empty() { Why::Changed } else { Why::Python },
            Answer::Unasked => Why::Unasked,
            Answer::Never => Why::Project,
            Answer::Instead(_) => Why::Renamed,
        };
        let yes = self.yeses.to(given_for, provider, id, Some(files), is_off);
        let is_lost = why == Why::Changed && self.yeses.unread().is_some();
        let state = match why {
            _ if is_off_unasked => State::Off,
            Why::Unclear => State::NeedsYes(unclear(&files.parts.unread, yes.is_some())),
            why => State::NeedsYes(if let Some(instead) = instead.filter(|_| why == Why::Renamed) { came_for(&instead) } else if is_lost { format!("{LOST}, so it stays off until you say it again") } else { reason(why, yes.is_some(), &new) }),
        };
        Stands { state, waits: Some(Waits { why, yes }), given: None }
    }

    /// How a copy stands that changed since the person's yes to it for another provider, or of which nobody
    /// can tell that. `is_unclear`: Kael can't read all of the one of that provider.
    fn waits_again(&self, provider: Provider, id: &str, mut files: Option<&mut Files>, is_unclear: bool, end: Instant) -> Stands {
        if let Some(files) = files.as_mut().filter(|_| !self.asks_for_none) {
            files.look_at_all(end);
        }
        let yes = self.yeses.to(For::Everywhere, provider, id, files.as_deref(), false);
        let unread = files.map(|files| files.parts.unread.as_slice());
        let instead = self.yeses.came_for(Provider::Claude, id);
        let why = match unread {
            Some([]) if instead.is_some() => Why::Renamed,
            Some([]) if self.yeses.only_waits(Provider::Claude, id) => Why::Unasked,
            Some([]) if !is_unclear => Why::Changed,
            _ => Why::Unclear,
        };
        let state = State::NeedsYes(if why == Why::Unclear && unread.is_some_and(<[String]>::is_empty) { UNCLEAR_IN_CLAUDE.into() } else if let Some(instead) = instead.filter(|_| why == Why::Renamed) { came_for(&instead) } else if why != Why::Unclear { reason(why, yes.is_some(), &[]) } else { unclear(unread.unwrap_or_default(), yes.is_some()) });
        Stands { state, waits: Some(Waits { why, yes }), given: None }
    }
}

/// The list while it is put together.
struct Reading<'a> {
    from: &'a Sources,
    read: Read,
    end: Instant,
    /// Until when the files of plugins are looked at whole.
    end_of_all: Instant,
    markets: Markets,
    /// The marketplaces that settings of Claude Code's name: it gets one that it doesn't know yet.
    named_markets: Vec<String>,
    /// The plugins that each one of Claude Code's needs, and whether of some version.
    needs: Vec<(String, Vec<(String, bool)>)>,
}

/// Every plugin of the person and of the project. Those that the project brings come last, so that
/// they take no time from the person's own.
pub fn read(from: &Sources) -> Read {
    read_until(from, Instant::now() + PATIENCE)
}

/// [`read`] with more time than a screen has.
pub(in crate::infrastructure) fn read_in(from: &Sources, patience: Duration) -> Read {
    read_until(from, Instant::now() + patience)
}

pub(super) fn read_until(from: &Sources, end: Instant) -> Read {
    let mut markets = from.plugins_of_claude().map(|plugins| Markets::of(&plugins)).unwrap_or_default();
    let claudes = from.claudes(&[]);
    let with_new_names = with_new_names(from, &mut markets, &claudes);
    let from = with_new_names.as_ref().unwrap_or(from);
    let mut reading = Reading { from, read: Read::default(), end, end_of_all: end + PATIENCE_FOR_ALL, markets, named_markets: claudes.named_markets.clone(), needs: Vec::new() };
    reading.claudes(&claudes);
    reading.codexs();
    reading.kaels();
    let groks = reading.groks();
    reading.antigravitys();
    reading.claudes_of_the_project(&claudes);
    reading.leave_out_the_needy();
    reading.leave_out_where_new();
    if let Some(groks) = groks {
        reading.groks_of_the_project(&groks);
    }
    let mut read = reading.read;
    read.left_out.extend(from.yeses.unread().map(|why| format!("{LOST}: {why}. Put that file right. If you delete it, your own plugins are on again whatever is in them")));
    for listed in &mut read.plugins {
        listed.held.sort_by_key(|held| held.provider);
        say_where_grok_gets_nothing(listed);
    }
    let has_hooks = |held: &Held| held.provider == Provider::Claude && matches!(held.state, State::On | State::Installed) && held.files.as_ref().is_some_and(|files| !files.parts.hooks.is_empty());
    read.left_out.extend(claudes.no_hooks.filter(|_| read.plugins.iter().flat_map(|listed| &listed.held).any(has_hooks)).map(str::to_string));
    read.plugins.sort_by(|a, b| (a.place, &a.name).cmp(&(b.place, &b.name)));
    read
}

/// A provider's plugin before what it holds is known.
#[derive(Debug, Clone)]
struct Found {
    provider: Provider,
    place: Place,
    id: String,
    folder: Option<PathBuf>,
    version: String,
    from: Option<String>,
    /// Its manifest where that had to be read to name it.
    manifest: Option<Manifest>,
    /// Nobody can look into its folder.
    is_closed: bool,
    is_from_here: bool,
}

impl Found {
    /// One that is only a folder.
    fn at(provider: Provider, place: Place, id: String, folder: PathBuf, manifest: Manifest) -> Self {
        Self { provider, place, id, folder: Some(folder), version: String::new(), from: None, manifest: Some(manifest), is_closed: false, is_from_here: false }
    }
}

/// What Claude Code makes of a plugin, by its marketplace.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fate {
    Loads,
    /// Nobody can tell from its files.
    Unsure,
    /// It loads nothing of it, for this reason.
    LoadsNothing(&'static str),
}

/// `name@marketplace` in two.
fn named(id: &str) -> (&str, Option<&str>) {
    id.rsplit_once('@').filter(|(name, _)| !name.is_empty()).map_or((id, None), |(name, market)| (name, Some(market)))
}

fn market(id: &str) -> Option<String> {
    named(id).1.map(str::to_string)
}

fn file_name(path: &Path) -> String {
    path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default()
}

/// The numbers of a version, whether it is no early one, what makes it an early one, and the build.
type Version<'a> = ([u64; 3], bool, Vec<(bool, u64, &'a str)>, &'a str);

/// `1.2.0-beta.3+7`, by the rules of <https://semver.org>.
fn semver(text: &str) -> Option<Version<'_>> {
    let number = |text: &str| (text == "0" || !text.starts_with('0')).then(|| text.parse::<u64>().ok()).flatten();
    let (text, build) = text.split_once('+').unwrap_or((text, ""));
    let (numbers, early) = text.split_once('-').map_or((text, None), |(numbers, early)| (numbers, Some(early)));
    let numbers: Vec<u64> = numbers.split('.').map(number).collect::<Option<_>>()?;
    let word = |part| number(part).map_or((true, 0, part), |number| (false, number, ""));
    Some((numbers.try_into().ok()?, early.is_none(), early.into_iter().flat_map(|early| early.split('.')).map(word).collect(), build))
}

/// Which of two copies Codex takes, the greater one: `local`, then the higher version, and what is
/// no version by its letters.
/// FOUND with codex 0.180.0 (2026-12-25).
fn by_codex(a: &str, b: &str) -> std::cmp::Ordering {
    const LOCAL: &str = "local";
    match (semver(a), semver(b)) {
        _ if a == LOCAL || b == LOCAL => (a == LOCAL).cmp(&(b == LOCAL)),
        (Some(a), Some(b)) => a.cmp(&b),
        _ => a.cmp(b),
    }
}

fn if_on(on: bool) -> State {
    if on { State::On } else { State::Off }
}

impl Reading<'_> {
    fn note_file(&mut self, file: &Path, what: &str) {
        let shown = shown_file(file, &self.from.dir, self.from.home.as_deref());
        self.read.unread.push(what.replacen(&file.display().to_string(), &shown, 1));
    }

    /// The folders in `folder`, by name, with hidden ones: Codex and Grok take a plugin there too.
    /// FOUND with codex 0.180.0 and grok 1.0.116 (2026-12-25). `None` when there is no time
    /// to look, or it can't be read, which is noted.
    fn folders(&mut self, folder: &Path) -> Option<Vec<PathBuf>> {
        if !self.has_time() {
            return None;
        }
        let entries = match std::fs::read_dir(folder) {
            Ok(entries) => entries,
            Err(why) if parts::is_missing(&why) => return Some(Vec::new()),
            Err(_) => {
                self.note_file(folder, &format!("{} can't be read", folder.display()));
                return None;
            }
        };
        let mut found: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).filter(|path| path.is_dir()).collect();
        found.sort();
        if found.len() > MOST {
            self.note_file(folder, &format!("{} holds more than {MOST} plugins", folder.display()));
            found.truncate(MOST);
        }
        Some(found)
    }

    /// What a settings file holds; `None` when it cannot be read, which is noted.
    fn readable(&mut self, file: &Path, own: bool) -> Option<Value> {
        let read = settings(file, own).map_err(|why| self.note_file(file, &why));
        read.ok().map(Option::unwrap_or_default)
    }

    fn settings(&mut self, file: &Path, own: bool) -> Value {
        self.readable(file, own).unwrap_or_default()
    }

    /// Whether there is time to read more; the first time there is none is noted.
    fn has_time(&mut self) -> bool {
        let has = Instant::now() < self.end;
        if !has && !self.read.unread.iter().any(|why| why == LATE) {
            self.read.unread.push(LATE.into());
        }
        has
    }

    /// The manifest in `folder`, while there is time.
    fn manifest(&mut self, folder: &Path, provider: Provider) -> Option<Manifest> {
        self.has_time().then(|| Manifest::of(folder, provider))
    }

    /// Put `found` in its row: that of the other providers' plugin with its name, from the same
    /// marketplace where there are two. `stands` is how it stands, given what it holds, unless its
    /// files are gone.
    fn add(&mut self, found: Found, through_claude: bool, stands: impl FnOnce(Option<&mut Files>) -> Stands) {
        let had_a_folder = found.folder.is_some();
        let folder = found.folder.filter(|folder| found.is_closed || folder.is_dir());
        let known = found.manifest.or_else(|| self.manifest(folder.as_deref().filter(|_| !found.is_closed)?, found.provider));
        let refused = known.as_ref().filter(|_| folder.is_some()).and_then(|manifest| manifest.refused_by(found.provider));
        let is_in_time = self.has_time();
        let is_read = known.is_some() && is_in_time;
        let manifest = known.unwrap_or_default();
        let notes_of = |folder: &Path| Some(found.provider).filter(|provider| self.from.is_installed_by(*provider, folder));
        let mut files = folder.map(|folder| {
            let parts = if is_read && self.from.only_servers {
                parts::only_servers(&folder, &manifest, found.provider)
            } else if is_read {
                Parts { prefix: manifest.name_of(&found.id, found.from.is_some(), &folder), ..parts::of(&folder, &manifest, found.provider) }
            } else {
                Parts { unread: vec!["its files".into()], hides_servers: is_in_time, ..Parts::default() }
            };
            Files { parts, whole: Whole::of(manifest.says(), notes_of(&folder)), folder }
        });
        let before = Instant::now();
        let stands = stands(files.as_mut());
        self.end = (self.end + before.elapsed()).min(self.end_of_all);
        let stands = match stands {
            Stands { state: State::On | State::Installed, .. } if files.is_none() => State::Broken(GONE.into()).into(),
            Stands { state: State::Broken(_), .. } if files.is_none() && had_a_folder => State::Broken(GONE.into()).into(),
            Stands { state: State::On, waits, given } if manifest.is_unsure => Stands { state: State::Installed, waits, given },
            Stands { state: State::On | State::Installed | State::NeedsYes(_), .. } if refused.is_some() => State::Broken(refused.unwrap_or_default().into()).into(),
            stands => stands,
        };
        let without = files.as_ref().filter(|_| !self.from.only_servers).map(|files| without(found.provider, files, &manifest, self.end));
        let (without, is_empty_handed) = without.map(|left| (left.parts, left.is_all)).unwrap_or_default();
        let stands = match stands {
            Stands { state: State::On | State::Installed, .. } if is_empty_handed => Stands { state: State::Unused(NOTHING.into()), ..stands },
            stands => stands,
        };
        let held = Held {
            provider: found.provider,
            state: stands.state,
            waits: stands.waits,
            given: stands.given,
            version: if matches!(found.version.as_str(), "" | "unknown" | "local") { manifest.version.clone() } else { found.version },
            without,
            id: found.id,
            from: found.from,
            files,
            through_claude,
            is_from_here: found.is_from_here,
        };
        if held.provider == Provider::Claude && !manifest.needs().is_empty() {
            self.needs.push((held.id.clone(), manifest.needs()));
        }
        let name = named(&held.id).0.to_string();
        let same = |listed: &&mut Listed| listed.name == name && listed.place == found.place && listed.by(held.provider).is_none();
        let near = |listed: &&mut Listed| listed.held.iter().any(|other| other.from == held.from);
        let row = match self.read.plugins.iter_mut().filter(same).max_by_key(near) {
            Some(row) => row,
            None => {
                self.read.plugins.push(Listed { name, place: found.place, description: String::new(), held: Vec::new(), pack: None });
                let Some(row) = self.read.plugins.last_mut() else { return };
                row
            }
        };
        if row.description.is_empty() {
            row.description = manifest.description;
        }
        row.held.push(held);
    }

    /// Codex names its plugins in its config and keeps a copy of each version it installed.
    /// FOUND with codex 0.180.0 (2026-12-25): it asks nothing about a hook that is switched off.
    fn codexs(&mut self) {
        let Some(home) = self.from.codex.clone() else { return };
        let config = self.settings(&home.join("config.toml"), true);
        let is_settled = |hook: &CodexHook, old: &Value| config["hooks"]["state"][hook.key.as_str()]["enabled"] == false || yes_in_codex(&config, &hook.key).is_some_and(|yes| old[hook.key.as_str()] != yes);
        let no_hooks = has_no_hooks(&config);
        let (from, codexs) = (self.from, self.from.codexs());
        for id in codexs.own.keys().chain(codexs.asked.iter().filter(|id| !codexs.own.contains_key(*id))) {
            let of_project = codexs.asked.contains(id).then(|| if codexs.own.contains_key(id) { Of::TurnedOff } else { Of::NotTheirs });
            let market = market(id);
            let copies = market.as_ref().map(|market| home.join("plugins/cache").join(market).join(named(id).0));
            let versions = copies.as_ref().map_or(Some(Vec::new()), |copies| self.folders(copies));
            let is_closed = versions.is_none();
            let newest = versions.unwrap_or_default().into_iter().max_by(|a, b| by_codex(&file_name(a), &file_name(b)));
            let version = newest.as_deref().map(file_name).unwrap_or_default();
            let folder = newest.or(copies.filter(|_| is_closed));
            let place = if codexs.own.contains_key(id) || folder.is_some() { Place::Everywhere } else { Place::Project };
            let is_from_here = market.as_ref().map(|market| &config["marketplaces"][market.as_str()]).is_some_and(|market| market["source_type"] == "local" && of_project.is_none() && !from.is_in_the_project(market["source"].as_str().unwrap_or_default().as_ref()));
            let found = Found { provider: Provider::Codex, place, id: id.clone(), version, folder, from: market, manifest: None, is_closed, is_from_here };
            let end = self.end_of_all;
            self.add(found, false, |mut files| {
                if of_project.is_none() && codexs.own.get(id) != Some(&true) || codexs.off_here.contains(id) {
                    return if of_project.is_none() { from.off(Provider::Codex, id, files, end) } else { State::Off.into() };
                }
                if config["features"]["plugins"] == false {
                    return State::Unused("your Codex settings turn off all plugins".into()).into();
                }
                let hooks = files.as_deref().filter(|_| !no_hooks).map(|files| hooks_for_codex(id, files)).unwrap_or_default();
                let old = from.yeses.old_in_codex(id);
                let on = if files.as_ref().is_some_and(|files| files.parts.unread.is_empty()) { State::On } else { State::Installed };
                let stands = from.stands(Provider::Codex, id, of_project, files.as_deref_mut(), on, end);
                match stands {
                    Stands { waits: Some(_), .. } => stands,
                    Stands { state: State::On | State::Installed, .. } if hooks.iter().any(|hook| !is_settled(hook, &old)) => {
                        let given_for = if of_project.is_some() { For::ThisProject } else { For::Everywhere };
                        if let Some(files) = files.as_mut().filter(|_| !from.asks_for_none) {
                            files.look_at_all(end);
                        }
                        let yes = from.yeses.to(given_for, Provider::Codex, id, files.as_deref(), of_project == Some(Of::TurnedOff));
                        Stands { state: State::NeedsYes(reason(Why::Hooks, yes.is_some(), &[])), waits: Some(Waits { why: Why::Hooks, yes }), given: stands.given }
                    }
                    stands => stands,
                }
            });
        }
    }

    /// Antigravity's docs name the folders and the `disabled` of a manifest, but not where the
    /// person's own on and off is kept. A plugin is called what its manifest says, and its folder can
    /// have another name.
    fn antigravitys(&mut self) {
        let theirs = self.from.home.as_ref().map(|home| (home.join(".gemini/config/plugins"), Place::Everywhere));
        let projects = (self.from.dir.join(".agents/plugins"), Place::Project);
        for (at, place) in theirs.into_iter().chain([projects]) {
            for folder in self.folders(&at).unwrap_or_default().into_iter().filter(|folder| ["plugin.json", ".antigravity-plugin/plugin.json"].iter().any(|file| folder.join(file).is_file())) {
                let Some(manifest) = self.manifest(&folder, Provider::Antigravity) else { break };
                let (id, starts_off, from, end) = (manifest.name_in(&folder), manifest.starts_off, self.from, self.end_of_all);
                self.add(Found::at(Provider::Antigravity, place, id.clone(), folder, manifest), false, |files| match place {
                    _ if starts_off => State::Off.into(),
                    Place::Project => {
                        let stands = from.stands(Provider::Antigravity, &id, Some(Of::NotTheirs), files, State::Installed, end);
                        Stands { state: State::Installed, waits: stands.waits.map(|waits| Waits { why: Why::Unheld, ..waits }), given: stands.given }
                    }
                    _ => State::Installed.into(),
                });
            }
        }
    }

    /// Kael's own packs: folders that Kael itself reads, so they work with every provider.
    fn kaels(&mut self) {
        let Some(user) = self.from.kael.clone() else { return };
        for pack in listing::list(&user) {
            let folder = user.join("extensions").join(&pack.name);
            let changed = match pack.state {
                PackState::Verified => Vec::new(),
                PackState::Changed(files) => files,
            };
            let (parts, description) = parts::of_pack(&folder);
            let pack = (pack.name, Pack { version: pack.version, files: Files { folder, parts, whole: Whole::default() }, changed });
            self.read.plugins.push(Listed { name: pack.0, place: Place::Kael, description, held: Vec::new(), pack: Some(pack.1) });
        }
    }
}

/// Whether the Codex whose settings are in `home` has files of the plugin `id`; yes where nobody can tell.
pub(in crate::infrastructure) fn is_in_codex(home: &Path, id: &str) -> bool {
    let (name, Some(market)) = named(id) else { return false };
    match std::fs::read_dir(home.join("plugins/cache").join(market).join(name)) {
        Ok(mut versions) => versions.next().is_some(),
        Err(why) => why.kind() != std::io::ErrorKind::NotFound,
    }
}

/// Whether the person's `config` for Codex turns all hooks off.
pub(in crate::infrastructure) fn has_no_hooks(config: &Value) -> bool {
    ["hooks", "codex_hooks"].iter().any(|feature| config["features"][*feature] == false)
}

/// Codex's own yes to `hook`, as its `config` has it: another one for each version that it is for.
pub(in crate::infrastructure) fn yes_in_codex(config: &Value, hook: &str) -> Option<Value> {
    let state = &config["hooks"]["state"][hook];
    state["trusted_hash"].is_string().then(|| Value::from(vec![state["trusted_hash"].clone(), state["trusted_content_hash"].clone()]))
}

/// The hooks that Codex runs of the plugin `id` with these files.
pub(in crate::infrastructure) fn hooks_for_codex(id: &str, files: &Files) -> Vec<CodexHook> {
    let named = |hook: &Hook| Some(CodexHook { key: format!("{id}{}", hook_key(hook)?), command: hook.entry["command"].as_str()?.into() });
    files.parts.hooks.iter().filter_map(named).collect()
}
