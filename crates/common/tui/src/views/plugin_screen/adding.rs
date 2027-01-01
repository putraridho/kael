//! Adding a plugin: finding one in the marketplaces, or in a repository or folder that the person
//! names, and reading all that it runs before the yes.
//!
//! ```text
//! ━━ ADD A PLUGIN ──────────────────────────── 316 plugins in 1 marketplace
//! › docs
//! ──────────────────────────────────────────────────────────────────
//! ▸ context7      Up-to-date docs for the libraries you use
//!   mintlify      Build documentation sites
//! ```

use kael_shared::domain::kbd::{cap, text};
use std::cell::Cell;

use crossterm::event::{KeyCode, KeyEvent};
use kael_approval::domain::visible_text::visible;
use kael_backend::infrastructure::mcp_list::{Place, Provider};
use kael_backend::infrastructure::plugin_add::{is_a_place, is_another_link, Found, Marketplaces, Offer, ToAdd, KAELS, WHICH_LINKS};
use kael_backend::infrastructure::plugin_list::{Parts as PluginParts, Program, Unpacked};

use super::draw::{brings, caps_first, unread, Keys, Told, ROOMY};
use super::reader::Reader;
use super::ticks::{Tick, Ticks};
use super::{AtWork, Job, Pause, PluginHost, Shelf, GROKS_COMMENTS, UNREADABLE};
use crate::input::editor::Editor;
use crate::render::look::{dashed, keys, marker, menu_top, section, Look};
use crate::render::text::plural;
use crate::render::width::pad_to_width;
use crate::render::{clean, display_width, truncate_to_width};
use crate::views::interactive::{field_key, ListCursor};
use crate::views::page::{about, field, in_short, wrapped, Parts};

/// The widest a plugin's name is in the list.
const NAME: usize = 28;

/// The page that finds a plugin.
#[derive(Default)]
pub(super) struct Finding {
    pub text: Editor,
    all: Vec<Offer>,
    /// The marketplaces they are from.
    from: usize,
    problems: Vec<String>,
    without_openais: Option<&'static str>,
    /// Those of the one marketplace that the person named.
    only: Option<(String, Vec<Offer>)>,
    asked: Option<Job<Marketplaces>>,
    looking: Option<Job<Result<Found, String>>>,
    /// The place that was looked in last, and what to look for there.
    place: String,
    then: String,
    /// The person didn't ask for that look themselves, so it opens no page.
    is_quiet: bool,
    error: Option<String>,
    cursor: ListCursor,
}

/// What a key or an answer on the page asks for.
pub(super) enum Next {
    Offer(Box<Offer>),
    Plugin(Box<ToAdd>),
}

impl Finding {
    pub fn new(host: &dyn PluginHost, words: &str) -> Self {
        let mut finding = Self { asked: host.closed().is_none().then(|| host.marketplaces()), ..Self::default() };
        finding.text.set(words);
        finding
    }

    /// Look in the place that is typed, and there for `then`.
    pub fn look(&mut self, host: &dyn PluginHost, shelf: &Shelf, then: &str) {
        self.error = None;
        self.then = then.into();
        self.is_quiet = false;
        self.place = self.text.text().trim().into();
        self.looking = Some(host.look_in(&self.place, &shelf.plugins));
    }

    /// Look anew in what was looked in before: a list is as it was then, and what it has now can be
    /// something else.
    pub fn again(&mut self, host: &dyn PluginHost, shelf: &Shelf) {
        if host.closed().is_some() {
            return;
        }
        self.asked = Some(host.marketplaces());
        if self.only.is_some() {
            self.then = self.text.text().into();
            self.is_quiet = true;
            self.looking = Some(host.look_in(&self.place, &shelf.plugins));
        }
    }

    pub fn is_a_place(&self) -> bool {
        is_a_place(self.text.text())
    }

    fn visible(&self) -> Vec<&Offer> {
        matching(self.only.as_ref().map_or(&self.all, |(_, offers)| offers), self.text.text())
    }

    pub fn typed(&mut self, text: &str) {
        self.text.insert_str(text);
        self.changed();
    }

    fn changed(&mut self) {
        self.error = None;
        self.looking = None;
        self.cursor.reset();
    }

    /// Whether Esc was for something on the page.
    pub fn back(&mut self) -> bool {
        if self.looking.take().is_some() {
            return true;
        }
        let had = !self.text.is_empty() || self.only.is_some();
        if self.text.is_empty() {
            self.only = None;
        }
        self.text.take();
        self.changed();
        had
    }

    pub fn key(&mut self, k: &KeyEvent, host: &dyn PluginHost, shelf: &Shelf) -> Option<Next> {
        let shown = self.visible().len();
        if self.cursor.key(k, shown, 10) {
            return None;
        }
        if k.code == KeyCode::Enter {
            match self.visible().get(self.cursor.selected) {
                _ if self.is_a_place() && host.closed().is_none() => self.look(host, shelf, ""),
                Some(offer) => return Some(Next::Offer(Box::new((*offer).clone()))),
                None => {}
            }
        } else if field_key(&mut self.text, k) {
            self.changed();
        }
        None
    }

    pub fn waiting(&self) -> bool {
        self.asked.is_some() || self.looking.is_some()
    }

    pub fn poll(&mut self) -> Option<Next> {
        if let Some(answer) = Job::take(&mut self.asked) {
            let Marketplaces { found, problems, without_openais } = answer.unwrap_or_default();
            self.problems = problems;
            self.without_openais = without_openais;
            self.from = found.len();
            self.all = found.into_iter().flat_map(|marketplace| marketplace.offers).collect();
        }
        let found = Job::take(&mut self.looking)?.unwrap_or_else(|| Err("something went wrong. Try again".into()));
        match found {
            Ok(Found::Plugin(_)) if self.is_quiet => self.at_the_place(),
            Ok(Found::Plugin(plugin)) => return Some(Next::Plugin(plugin)),
            Ok(Found::Marketplace(marketplace)) => {
                self.text.set(&std::mem::take(&mut self.then));
                self.cursor.reset();
                self.only = Some((marketplace.name, marketplace.offers));
            }
            Err(why) => {
                if self.is_quiet {
                    self.at_the_place();
                }
                self.error = Some(why);
            }
        }
        None
    }

    /// The marketplace that was there is gone: have only the place typed.
    fn at_the_place(&mut self) {
        self.only = None;
        self.text.set(&self.place);
        self.cursor.reset();
    }

    pub fn draw(&self, shelf: &Shelf, closed: Option<String>, width: usize, height: usize, lk: &Look) -> Parts {
        let shown = self.visible();
        let right = match &self.only {
            Some((name, offers)) => format!("{} in {}", plural(offers.len(), "plugin", "plugins"), visible(name)),
            None if self.asked.is_some() => "looking…".into(),
            None => format!("{} in {}", plural(self.all.len(), "plugin", "plugins"), plural(self.from, "marketplace", "marketplaces")),
        };
        let mut head = vec![menu_top("add a plugin", &right, width, lk)];
        let (line, col) = field(&self.text, "search, or paste a GitHub repo, a link or a folder", true, width, lk);
        let in_head = Some((head.len(), col));
        head.extend(line);
        let esc = if self.text.is_empty() && self.only.is_none() { "back" } else { "clear" };
        let message = |text: &str| wrapped(text, width.saturating_sub(2), |l| format!("  {}", lk.faint(l)));
        let typed = clean(self.text.text().trim()).into_owned();
        let mut foot: Vec<String> = Vec::new();
        if let Some(why) = &self.error {
            foot.extend(wrapped(&visible(&format!("✗ {}", caps_first(why))), width, |l| lk.alert(l)));
        }
        let problems = || self.problems.iter().flat_map(|why| wrapped(&visible(why), width, |l| lk.decide(l)));
        let openais = || self.without_openais.map(message).unwrap_or_default();
        let (body, enter) = match () {
            () if closed.is_some() => (message(&closed.unwrap_or_default()), None),
            () if self.looking.is_some() => (message(&format!("Looking in {}…", visible(&self.place))), None),
            () if self.is_a_place() => (vec![format!("{}{}", lk.ink(marker(true)), lk.strong(&truncate_to_width(&format!("Look in {typed}"), width.saturating_sub(2))))], Some("look")),
            () if shown.is_empty() && is_another_link(self.text.text()) => (message(&format!("{WHICH_LINKS}.")), None),
            () if shown.is_empty() && self.asked.is_some() => (message("Looking in the marketplaces…"), None),
            () if shown.is_empty() && self.all.is_empty() && self.only.is_none() => ([message("No marketplace could be read."), problems().collect()].concat(), None),
            () if shown.is_empty() && self.only.is_none() && !self.problems.is_empty() => ([message(&format!("No plugin matches “{typed}”, but not every marketplace could be read.")), problems().collect(), openais()].concat(), None),
            () if shown.is_empty() => {
                let said = message(&format!("No plugin matches “{typed}”. You can also paste a GitHub repo, a link or a folder."));
                (if self.only.is_none() { [said, openais()].concat() } else { said }, None)
            }
            () => {
                let at = self.cursor.selected.min(shown.len() - 1);
                let has = |offer: &Offer| shelf.plugins.iter().any(|listed| listed.place == Place::Everywhere && listed.held.iter().any(|held| held.id == offer.id() || !held.through_claude && held.id == offer.name && self.all.iter().filter(|other| other.name == offer.name).count() == 1));
                if height >= ROOMY {
                    foot.splice(0..0, self.glance(shown[at], has(shown[at]), width, lk));
                }
                foot.extend(problems().take(2));
                let room = height.saturating_sub(head.len() + foot.len() + 2).max(1);
                let page = if shown.len() > room { (room - 1).max(1) } else { room };
                let name = shown.iter().map(|offer| display_width(&offer.name)).max().unwrap_or(0).min(NAME).min(width / 2);
                let mut body: Vec<String> = ListCursor::at(at).window(shown.len(), page).map(|row| {
                    let (offer, selected) = (shown[row], row == at);
                    let called = pad_to_width(&truncate_to_width(&offer.name, name), name);
                    let mark = if has(offer) { "● " } else { "" };
                    let text = truncate_to_width(&format!("{mark}{}", visible(&offer.description)), width.saturating_sub(name + 5));
                    format!("{}{}   {}", lk.ink(marker(selected)), if selected { lk.strong(&called) } else { lk.secondary(&called) }, lk.faint(&text))
                }).collect();
                if shown.len() > page {
                    body.push(lk.faint(&format!("  {} of {}", at + 1, shown.len())));
                }
                (body, Some("read it"))
            }
        };
        let hints: Vec<(&str, &str)> = [(!shown.is_empty() && enter != Some("look")).then_some((cap::UP_DOWN, "move")), enter.map(|enter| (cap::ENTER, enter)), Some((cap::ESC, esc))].into_iter().flatten().collect();
        Parts { head, body, foot, keys: vec![keys(&hints, width, lk)], in_head, ..Parts::default() }
    }

    /// The selected one: what it is for, and where it is from, or what its mark says when the person `has` it.
    fn glance(&self, offer: &Offer, has: bool, width: usize, lk: &Look) -> Vec<String> {
        const ROWS: usize = 2;
        let mut text = in_short(&offer.description, ROWS, width, lk);
        text.resize(ROWS, String::new());
        let place = format!("{}{}", if has { "● you have it · " } else { "" }, from(offer));
        [vec![dashed(width, lk)], text, vec![lk.secondary(&truncate_to_width(&place, width))]].concat()
    }
}

/// Where a plugin is from. A marketplace can call itself anything, so its address stands beside it;
/// one that Kael keeps for the person has only the plugin's.
pub(super) fn from(offer: &Offer) -> String {
    visible(&match offer.place() {
        Some(place) if offer.marketplace == KAELS => format!("from {place}"),
        Some(place) => format!("from {} · {place}", offer.marketplace),
        None => format!("from {}", offer.marketplace),
    })
}

pub const NO_AI: &str = "None of the AIs that Kael adds plugins to is installed here: Claude Code, Codex, Antigravity and Grok.";

/// Which of `only` are not among `providers`, in a sentence.
pub fn not_installed(only: &[Provider], providers: &[Provider]) -> Option<String> {
    let names: Vec<&str> = only.iter().filter(|provider| !providers.contains(provider)).map(|provider| provider.name()).collect();
    (!names.is_empty()).then(|| format!("{} {} installed here", in_words(&names), if names.len() == 1 { "isn't" } else { "aren't" }))
}

/// Why nothing can be added to `only` these AIs, where none of them is one of `providers`.
pub fn cannot_add_to(only: &[Provider], providers: &[Provider]) -> Option<String> {
    not_installed(only, providers).filter(|_| !only.iter().any(|provider| providers.contains(provider)))
}

/// The `offers` that have every word of `typed`: the ones whose name starts with what is typed go
/// first, and then the ones that have it in their name.
pub fn matching<'a>(offers: &'a [Offer], typed: &str) -> Vec<&'a Offer> {
    let typed = typed.trim().to_lowercase();
    let words: Vec<&str> = typed.split_whitespace().collect();
    let mut found: Vec<(usize, &Offer)> = offers.iter().filter_map(|offer| {
        let name = offer.name.to_lowercase();
        let hay = format!("{name} {} {}", offer.marketplace, offer.description).to_lowercase();
        let rank = if name == typed { 0 } else if name.starts_with(&typed) { 1 } else if words.iter().all(|word| name.contains(word)) { 2 } else { 3 };
        words.iter().all(|word| hay.contains(word)).then_some((rank, offer))
    }).collect();
    found.sort_by_key(|(rank, _)| *rank);
    found.into_iter().map(|(_, offer)| offer).collect()
}

/// The page of a plugin that is to be added.
pub(super) struct Offering {
    name: String,
    asked: Option<Job<Result<ToAdd, String>>>,
    pub plugin: Option<Box<ToAdd>>,
    error: Option<String>,
    /// Which of the AIs that the person named aren't there.
    not_there: Option<String>,
    pub ticks: Ticks,
    pub reader: Reader,
    /// Whether what the plugin is for was in the text to read, for want of room over it.
    is_low: Cell<bool>,
    /// Since the plugin came: nobody can have read it at once.
    pub pause: Pause,
    /// Its files are others now than the ones on the page, so a yes to that adds nothing.
    pub is_old: bool,
}

impl Offering {
    pub fn asked(name: &str, asked: Job<Result<ToAdd, String>>) -> Self {
        Self { name: name.into(), asked: Some(asked), plugin: None, error: None, not_there: None, ticks: Ticks::default(), reader: Reader::default(), is_low: Cell::default(), pause: Pause::default(), is_old: false }
    }

    /// `only`: the AIs that are ticked at first, where there are any.
    pub fn of(plugin: Box<ToAdd>, shelf: &Shelf, only: &[Provider]) -> Self {
        let here = plugin.of.iter().filter(|(provider, _)| shelf.providers.contains(provider));
        let unreadable = |provider: &Provider| shelf.unreadable.contains(provider).then(|| UNREADABLE.to_string());
        let ticks = Ticks::new(here.map(|(provider, of)| Tick { provider: *provider, from: None, is_on: only.is_empty() || only.contains(provider), why_not: of.as_ref().err().cloned().or_else(|| unreadable(provider)) }));
        Self { name: plugin.offer.name.clone(), asked: None, plugin: Some(plugin), error: None, not_there: not_installed(only, &shelf.providers), ticks, reader: Reader::default(), is_low: Cell::default(), pause: Pause::default(), is_old: false }
    }

    pub fn waiting(&self) -> bool {
        self.asked.is_some()
    }

    pub fn poll(&mut self, shelf: &Shelf, only: &[Provider]) {
        match Job::take(&mut self.asked) {
            None => {}
            Some(Some(Ok(plugin))) => *self = Self::of(Box::new(plugin), shelf, only),
            Some(Some(Err(why))) => self.error = Some(why),
            Some(None) => self.error = Some("something went wrong. Try again".into()),
        }
    }

    pub fn can_be_added(&self) -> bool {
        self.plugin.is_some() && !self.is_old && !self.ticks.ticked().is_empty()
    }

    /// `said`: what came of adding it.
    pub fn draw(&self, shelf: &Shelf, said: Told, at_work: Option<AtWork>, (width, height): (usize, usize), lk: &Look) -> Parts {
        let mut head = vec![menu_top(&visible(&self.name), "", width, lk)];
        let Some(plugin) = &self.plugin else {
            let body = match &self.error {
                Some(why) => wrapped(&visible(&format!("✗ {}", caps_first(why))), width, |l| lk.alert(l)),
                None => wrapped("Getting it, to show you what it runs. Nothing is added yet…", width, |l| lk.faint(l)),
            };
            return Parts { head, body, keys: vec![keys(&[(cap::ESC, "back")], width, lk)], ..Parts::default() };
        };
        let is_low = height < ROOMY;
        if self.is_low.replace(is_low) != is_low {
            self.reader.turned();
        }
        if !is_low {
            head.extend(what(plugin, width, lk));
            head.push(String::new());
            head.push(section("add it to", "", width, lk));
        }
        if self.ticks.is_empty() {
            head.extend(wrapped(NO_AI, width.saturating_sub(2), |l| format!("  {}", lk.decide(l))));
        }
        head.extend(self.ticks.rows(width, lk));
        head.extend(self.not_there.iter().flat_map(|why| wrapped(&format!("{why}."), width.saturating_sub(2), |l| format!("  {}", lk.decide(l)))));
        if shelf.loses_groks_comments(&self.ticks.ticked()) {
            head.extend(wrapped(GROKS_COMMENTS, width.saturating_sub(2), |l| format!("  {}", lk.faint(l))));
        }
        let mut groks = Vec::new();
        if self.ticks.ticked().contains(&Provider::Claude) && shelf.providers.contains(&Provider::Grok) {
            let is_refused = self.plugin.as_ref().is_some_and(|plugin| plugin.takers().all(|provider| provider != Provider::Grok));
            groks.extend(wrapped(if is_refused { ITS_CLAUDES_ALL_THE_SAME } else { "Grok uses Claude Code's, unless its settings say otherwise" }, width.saturating_sub(2), |l| format!("  {}", lk.faint(l))));
        }
        if !is_low {
            head.append(&mut groks);
            head.push(String::new());
        }
        let yes = self.ticks.yes("add it", "to", width);
        let hints = [self.can_be_added().then_some(("y", yes.as_str())), (!self.is_old && self.ticks.has_a_choice()).then_some((text!(cap::LEFT_RIGHT, " ", cap::SPACE), "choose")), Some((cap::UP_DOWN, "scroll")), Some((cap::ESC, "back"))];
        let keys = Keys::new(hints, width, lk);
        let (room, said) = said.beside(height.saturating_sub(head.len() + 2 + keys.rows), &self.reader);
        let text = || [unread(shelf, width, lk), page(plugin, &shelf.providers, "Once added", width, lk)].concat();
        let shown = self.reader.shown(|| if is_low { [what(plugin, width, lk), groks, vec![String::new()], text()].concat() } else { text() }, width, room, self.can_be_added().then_some("add it"), lk);
        let keys = keys.shown(at_work, self.reader.is_read(), shown.is_cut, width, lk);
        Parts { head, body: shown.body, foot: std::iter::once(shown.under).chain(said).collect(), keys, ..Parts::default() }
    }
}

/// What a plugin that is to be added is for, and where it is from.
pub(super) fn what(plugin: &ToAdd, width: usize, lk: &Look) -> Vec<String> {
    let for_what = Some(&plugin.offer.description).filter(|text| !text.trim().is_empty()).map(|text| about(text, width, lk));
    let files_from = plugin.offer.files_from().map(|place| wrapped(&visible(&format!("its files come from {place}")), width, |l| lk.decide(l)));
    for_what.into_iter().flatten().chain(wrapped(&from(&plugin.offer), width, |l| lk.secondary(l))).chain(files_from.into_iter().flatten()).collect()
}

/// `a, b and c`.
pub(super) fn in_words(parts: &[&str]) -> String {
    match parts {
        [before @ .., last] if !before.is_empty() => format!("{} and {last}", before.join(", ")),
        parts => parts.concat(),
    }
}

/// What one of `providers` would have of the plugin; every AI's when none of them is one that Kael
/// adds to.
fn here<'a>(plugin: &'a ToAdd, providers: &'a [Provider]) -> impl Iterator<Item = (Provider, &'a Result<Unpacked, String>)> {
    let is_any = plugin.of.iter().any(|(provider, _)| providers.contains(provider));
    plugin.of.iter().filter(move |(provider, _)| !is_any || providers.contains(provider)).map(|(provider, of)| (*provider, of))
}

const ITS_CLAUDES_ALL_THE_SAME: &str = "Grok uses Claude Code's all the same, unless its settings say otherwise";

/// Why some of `providers` can't take the plugin. `said`: what is typed, as it is typed there.
pub(super) fn refused(plugin: &ToAdd, providers: &[Provider], said: impl Fn(&str) -> String, width: usize, lk: &Look) -> Vec<String> {
    let all_the_same = providers.contains(&Provider::Grok) && providers.contains(&Provider::Claude) && plugin.takers().any(|provider| provider == Provider::Claude) && plugin.takers().all(|provider| provider != Provider::Grok);
    let all_the_same = all_the_same.then(|| wrapped(ITS_CLAUDES_ALL_THE_SAME, width, |l| lk.faint(l)));
    here(plugin, providers).filter_map(|(provider, of)| Some(wrapped(&visible(&said(&format!("{}: {}", provider.name(), of.as_ref().err()?))), width, |l| lk.decide(l)))).chain(all_the_same).flatten().collect()
}

/// All that there is to read of a plugin before it is added, for those of `providers` that it can
/// go to. `once`: what the yes does. Nothing is hidden, also not what looks like a key: a command can stand there.
pub(super) fn page(plugin: &ToAdd, providers: &[Provider], once: &str, width: usize, lk: &Look) -> Vec<String> {
    let mut copies: Vec<(Vec<&str>, &Unpacked)> = Vec::new();
    for (provider, of) in here(plugin, providers) {
        let Ok(of) = of else { continue };
        match copies.iter_mut().find(|(_, other)| other.files.parts.is_but_for_marks(&of.files.parts)) {
            Some((names, _)) => names.push(provider.name()),
            None => copies.push((vec![provider.name()], of)),
        }
    }
    let has = |wanted: Provider| here(plugin, providers).any(|(provider, of)| provider == wanted && of.is_ok());
    copies.extend(plugin.groks.as_ref().filter(|_| has(Provider::Claude) && !has(Provider::Grok)).map(|groks| (vec!["grok, from Claude Code's"], groks)));
    let mut rows = Vec::new();
    for (names, of) in &copies {
        rows.push(section("what it brings", &if copies.len() > 1 { names.join(", ") } else { String::new() }, width, lk));
        rows.extend(brings(&of.files.parts, true, width, lk));
        rows.push(String::new());
    }
    let left = here(plugin, providers).filter_map(|(provider, of)| Some((provider, of.as_ref().ok()?))).filter(|(_, of)| !of.without.is_empty());
    let left = left.map(|(provider, of)| format!("{} leaves out: {}", caps_first(provider.name()), of.without.join(", ")));
    let parts = || copies.iter().map(|(_, of)| &of.files.parts);
    let starts = |parts: &PluginParts| !parts.hooks.is_empty() || parts.programs.iter().any(|program| !program.is_leave() && !program.is_unknown() && !program.names_others()) || parts.servers.iter().any(|server| ["command", "headersHelper", "headers_helper"].iter().any(|key| server.entry[*key].is_string()));
    let is_unknown = |parts: &PluginParts| parts.programs.iter().any(Program::is_unknown);
    let runs = parts().any(starts).then_some("run the commands above on your computer");
    let connects = parts().any(|parts| parts.servers.iter().any(|server| !server.entry["command"].is_string())).then_some("connect to the servers above");
    let allows = parts().any(|parts| parts.programs.iter().any(Program::is_leave)).then_some("have the AI use the tools above without asking you");
    let does: Vec<&str> = runs.into_iter().chain(connects).chain(allows).collect();
    let only_antigravity = !Provider::ALL.into_iter().any(|provider| provider != Provider::Antigravity && has(provider));
    let when = match has(Provider::Antigravity) {
        true if only_antigravity => ".",
        true => " as it is now: when it changes, the plugin stays off until you have seen it, but not in Antigravity.",
        false => " as it is now: when it changes, the plugin stays off until you have seen it.",
    };
    let says = if does.is_empty() && parts().any(is_unknown) {
        "It starts nothing by itself that Kael knows of, but it says something that Kael doesn't know. Your yes covers that as it is now.".to_string()
    } else if does.is_empty() { "It starts nothing by itself. Its texts tell the AI what to do, under your rules for commands.".to_string() } else { format!("{once}, it can {} by itself. Your yes covers that{when}", in_words(&does)) };
    let its_own = has(Provider::Antigravity).then(|| "Kael can't keep a plugin off in Antigravity, also not when it changes later.".to_string());
    let those: Vec<Provider> = here(plugin, providers).map(|(provider, _)| provider).collect();
    let notes: Vec<String> = left.chain(its_own).chain(plugin.notes(&those)).chain((!copies.is_empty()).then_some(says)).collect();
    rows.extend(notes.iter().flat_map(|note| wrapped(&visible(note), width, |l| lk.secondary(l))));
    rows
}
