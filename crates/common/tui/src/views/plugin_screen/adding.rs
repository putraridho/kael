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

use crossterm::event::{KeyCode, KeyEvent};
use kael_approval::domain::visible_text::visible;
use kael_backend::infrastructure::mcp_list::{Place, Provider};
use kael_backend::infrastructure::plugin_add::{is_a_place, Found, Marketplaces, Offer, ToAdd};
use kael_backend::infrastructure::plugin_list::{Parts as PluginParts, Program, Unpacked};

use super::draw::{brings, caps_first};
use super::reader::Reader;
use super::ticks::Ticks;
use super::{Job, PluginHost, Shelf};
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
    /// Those of the one marketplace that the person named.
    only: Option<(String, Vec<Offer>)>,
    asked: Option<Job<Marketplaces>>,
    looking: Option<Job<Result<Found, String>>>,
    /// The place that was looked in last, and what to look for there.
    place: String,
    then: String,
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
            let Marketplaces { found, problems } = answer.unwrap_or_default();
            self.problems = problems;
            self.from = found.len();
            self.all = found.into_iter().flat_map(|marketplace| marketplace.offers).collect();
        }
        match Job::take(&mut self.looking)?.unwrap_or_else(|| Err("something went wrong. Try again".into())) {
            Ok(Found::Plugin(plugin)) => return Some(Next::Plugin(plugin)),
            Ok(Found::Marketplace(marketplace)) => {
                self.text.set(&std::mem::take(&mut self.then));
                self.cursor.reset();
                self.only = Some((marketplace.name, marketplace.offers));
            }
            Err(why) => self.error = Some(why),
        }
        None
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
        let (body, enter) = match () {
            () if closed.is_some() => (message(&closed.unwrap_or_default()), None),
            () if self.looking.is_some() => (message(&format!("Looking in {}…", visible(&self.place))), None),
            () if self.is_a_place() => (vec![format!("{}{}", lk.ink(marker(true)), lk.strong(&truncate_to_width(&format!("Look in {typed}"), width.saturating_sub(2))))], Some("look")),
            () if shown.is_empty() && self.asked.is_some() => (message("Looking in the marketplaces…"), None),
            () if shown.is_empty() && self.all.is_empty() && self.only.is_none() => ([message("No marketplace could be read."), problems().collect()].concat(), None),
            () if shown.is_empty() && self.only.is_none() && !self.problems.is_empty() => ([message(&format!("No plugin matches “{typed}”, but not every marketplace could be read.")), problems().collect()].concat(), None),
            () if shown.is_empty() => (message(&format!("No plugin matches “{typed}”. You can also paste a GitHub repo, a link or a folder.")), None),
            () => {
                let at = self.cursor.selected.min(shown.len() - 1);
                foot.splice(0..0, self.glance(shown[at], width, lk));
                foot.extend(problems().take(2));
                let room = height.saturating_sub(head.len() + foot.len() + 2).max(1);
                let page = if shown.len() > room { (room - 1).max(1) } else { room };
                let name = shown.iter().map(|offer| display_width(&offer.name)).max().unwrap_or(0).min(NAME).min(width / 2);
                let has = |offer: &Offer| shelf.plugins.iter().any(|listed| listed.place == Place::Everywhere && listed.held.iter().any(|held| held.id == offer.id()));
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
        let hints: Vec<(&str, &str)> = [(!shown.is_empty() && enter != Some("look")).then_some(("↑↓", "move")), enter.map(|enter| ("⏎", enter)), Some(("esc", esc))].into_iter().flatten().collect();
        Parts { head, body, foot, keys: keys(&hints, width, lk), in_head, ..Parts::default() }
    }

    /// The selected one: what it is for, and where it is from.
    fn glance(&self, offer: &Offer, width: usize, lk: &Look) -> Vec<String> {
        const ROWS: usize = 2;
        let mut text = in_short(&offer.description, ROWS, width, lk);
        text.resize(ROWS, String::new());
        [vec![dashed(width, lk)], text, vec![lk.secondary(&truncate_to_width(&format!("from {}", offer.marketplace), width))]].concat()
    }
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
    pub ticks: Ticks,
    pub reader: Reader,
}

impl Offering {
    pub fn asked(name: &str, asked: Job<Result<ToAdd, String>>) -> Self {
        Self { name: name.into(), asked: Some(asked), plugin: None, error: None, ticks: Ticks::default(), reader: Reader::default() }
    }

    /// `only`: the AIs that are ticked at first, when there are any.
    pub fn of(plugin: Box<ToAdd>, providers: &[Provider], only: &[Provider]) -> Self {
        let ticks = Ticks::new(plugin.of.iter().filter(|(provider, _)| providers.contains(provider)).map(|(provider, of)| (*provider, of.as_ref().err().cloned())), only);
        Self { name: plugin.offer.name.clone(), asked: None, plugin: Some(plugin), error: None, ticks, reader: Reader::default() }
    }

    pub fn waiting(&self) -> bool {
        self.asked.is_some()
    }

    pub fn poll(&mut self, providers: &[Provider], only: &[Provider]) {
        match Job::take(&mut self.asked) {
            None => {}
            Some(Some(Ok(plugin))) => *self = Self::of(Box::new(plugin), providers, only),
            Some(Some(Err(why))) => self.error = Some(why),
            Some(None) => self.error = Some("something went wrong. Try again".into()),
        }
    }

    pub fn can_be_added(&self) -> bool {
        self.plugin.is_some() && !self.ticks.ticked().is_empty()
    }

    /// `said`: what came of adding it, which `is_under_way` when it is still being added.
    pub fn draw(&self, shelf: &Shelf, said: Vec<String>, is_under_way: bool, (width, height): (usize, usize), lk: &Look) -> Parts {
        let from = self.plugin.as_ref().map(|plugin| format!("from {}", plugin.offer.marketplace)).unwrap_or_default();
        let mut head = vec![menu_top(&visible(&self.name), &from, width, lk)];
        let Some(plugin) = &self.plugin else {
            let body = match &self.error {
                Some(why) => wrapped(&visible(&format!("✗ {}", caps_first(why))), width, |l| lk.alert(l)),
                None => vec![lk.faint("Getting it, to show you what it runs. Nothing is added yet…")],
            };
            return Parts { head, body, keys: keys(&[("esc", "back")], width, lk), ..Parts::default() };
        };
        head.extend(about(&plugin.offer.description, width, lk));
        head.push(String::new());
        head.push(section("add it to", "", width, lk));
        if self.ticks.is_empty() {
            head.extend(wrapped("Kael adds plugins to Claude Code and Codex, and neither is installed here.", width.saturating_sub(2), |l| format!("  {}", lk.decide(l))));
        }
        head.extend(self.ticks.rows(width, lk));
        if self.ticks.ticked().contains(&Provider::Claude) && shelf.providers.contains(&Provider::Grok) {
            head.extend(wrapped("grok uses Claude's, so it has it too", width.saturating_sub(2), |l| format!("  {}", lk.faint(l))));
        }
        head.push(String::new());
        let room = height.saturating_sub(head.len() + 3 + said.len());
        let shown = self.reader.shown(|| page(plugin, width, lk), width, room, self.can_be_added().then_some("add it"), lk);
        let yes = self.ticks.yes("add it", "to", width);
        let can = self.can_be_added() && !is_under_way;
        let mut hints = vec![("esc", "back")];
        hints.extend((can && self.reader.is_read()).then_some(("y", yes.as_str())));
        hints.extend((self.ticks.has_a_choice() && !is_under_way).then_some(("←→ space", "choose")));
        hints.extend(shown.is_cut.then_some(("↑↓", "scroll")));
        Parts { head, body: shown.body, foot: std::iter::once(shown.under).chain(said).collect(), keys: keys(&hints, width, lk), ..Parts::default() }
    }
}

/// `a, b and c`.
fn in_words(parts: &[&str]) -> String {
    match parts {
        [before @ .., last] if !before.is_empty() => format!("{} and {last}", before.join(", ")),
        parts => parts.concat(),
    }
}

/// All that there is to read of a plugin before it is added.
pub(super) fn page(plugin: &ToAdd, width: usize, lk: &Look) -> Vec<String> {
    let mut copies: Vec<(Vec<&str>, &Unpacked)> = Vec::new();
    for (provider, of) in &plugin.of {
        let Ok(of) = of else { continue };
        match copies.iter_mut().find(|(_, other)| other.files.parts == of.files.parts) {
            Some((names, _)) => names.push(provider.name()),
            None => copies.push((vec![provider.name()], of)),
        }
    }
    let mut rows = Vec::new();
    for (names, of) in &copies {
        rows.push(section("what it brings", &if copies.len() > 1 { names.join(", ") } else { String::new() }, width, lk));
        rows.extend(brings(&of.files.parts, !plugin.is_from_here(), width, lk));
        rows.push(String::new());
    }
    let left = plugin.of.iter().filter_map(|(provider, of)| Some((provider, of.as_ref().ok()?))).filter(|(_, of)| !of.without.is_empty());
    let left = left.map(|(provider, of)| format!("{} leaves out: {}", caps_first(provider.name()), of.without.join(", ")));
    let parts = || copies.iter().map(|(_, of)| &of.files.parts);
    let starts = |parts: &PluginParts| !parts.hooks.is_empty() || parts.programs.iter().any(|program| !program.is_leave()) || parts.servers.iter().any(|server| server.entry["command"].is_string());
    let runs = parts().any(starts).then_some("run the commands above on your computer");
    let connects = parts().any(|parts| parts.servers.iter().any(|server| !server.entry["command"].is_string())).then_some("connect to the servers above");
    let allows = parts().any(|parts| parts.programs.iter().any(Program::is_leave)).then_some("have the AI use the tools above without asking you");
    let does: Vec<&str> = runs.into_iter().chain(connects).chain(allows).collect();
    let says = if does.is_empty() { "It starts nothing by itself. Its texts tell the AI what to do, under your rules for commands.".to_string() } else { format!("Once added, it can {} by itself. Your yes covers that as it is now: when it changes, the plugin stays off until you have seen it.", in_words(&does)) };
    let notes: Vec<String> = left.chain(plugin.notes.iter().cloned()).chain((!copies.is_empty()).then_some(says)).collect();
    rows.extend(notes.iter().flat_map(|note| wrapped(&visible(note), width, |l| lk.secondary(l))));
    rows
}
