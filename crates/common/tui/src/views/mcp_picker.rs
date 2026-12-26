//! The `/mcp` list: every MCP server once for each place it is set up in, with a column for each
//! provider that fills in as the providers answer. Arrow keys move, Enter or → opens a server's
//! card (where it points, the file each provider has it in, how it stands there and how to sign
//! in), `a` adds one, `e` changes one, `d` deletes one after a question, `/` finds one by name, and ← or Esc goes
//! back.
//!
//! ```text
//! ━━ MCP SERVERS ─────────────────────── 1 connected · 1 needs you
//!
//!               claude  codex  antigravity  grok
//! ALL MY PROJECTS
//! ▸ files        ●       ○         –        ○    connected
//!   tracker       ◌       ◌         –        –    needs login
//! ┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄
//! npx files-mcp
//! claude connected · codex, grok set up
//!
//! [↑↓] move   [⏎] open   [a] add   [e] edit   [d] delete   [/] find   [esc] close
//! ```
//!
//! The state, the key decoding and the drawing are plain functions of their input so they
//! are tested; only [`session::run`] touches the terminal.

mod delete_view;
mod detail_view;
mod input;
mod keys;
mod list_view;
pub mod session;
pub use detail_view::title;
#[cfg(test)]
mod tests;

use std::path::PathBuf;

use crate::input::list_cursor::FilteredCursor;
use crate::render::look::{in_view, Role};
use crate::render::{display_width, strip_ansi, truncate_to_width, Style};
use kael_approval::domain::visible_text::visible;
use kael_backend::infrastructure::mcp_change::{by_hand, Adding, Entry, Takers};
use kael_backend::infrastructure::mcp_new_server::{is_url, read};
use kael_backend::infrastructure::mcp_list::{self, shown_file, take_in, Answer, Held, Listed, Place, Provider};
use kael_backend::infrastructure::mcp_server::McpHealth;
use crate::views::interactive::{Drawn, Step};
use crate::views::mcp_add_form::{McpAddForm, Was};
use crate::views::raw_events::Event;

/// A key the list and the cards understand.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Up,
    Down,
    Left,
    Right,
    PageUp,
    PageDown,
    Enter,
    /// Esc alone, or Ctrl-D.
    Cancel,
    /// Ctrl-C.
    Interrupt,
    Backspace,
    Char(char),
}

/// What a key did.
#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    Continue,
    /// Sign in to this server with this provider's CLI.
    Login { server: String, place: Place, provider: Provider },
    /// Show the plugin of this name, which brings the server: that is where it is changed.
    Plugin(String),
    /// Do this, and show the list as it is then.
    Change(Change),
    Cancelled,
}

/// What the person asked to have changed.
#[derive(Debug, Clone, PartialEq)]
pub enum Change {
    Add(Adding),
    /// Take the server of this name out of each of these files. Kael can't change those it is
    /// `left` in.
    Remove { name: String, from: Vec<(Place, Held)>, left: Vec<Held>, and: AndThen },
}

/// What a provider can still have of a server's name for the same place once one is gone: Claude
/// has two files for a project.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AndThen {
    /// Say so.
    Tell,
    TakeThatToo,
}

/// What came of a change, for one line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Said {
    pub done: bool,
    /// It was not done as asked, but a file was changed.
    pub half: bool,
    pub text: String,
}

/// What a server's card offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Action {
    Login(Provider),
    Edit,
    Delete,
    Plugin,
    Back,
}

/// The plugin that brings `server`.
fn of_a_plugin(server: &Listed) -> Option<&str> {
    mcp_list::of_a_plugin(&server.name).filter(|_| server.place == Place::Plugin).map(|(plugin, _)| plugin)
}

/// Which screen is up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Screen {
    List,
    /// The card of the server at this index of the list, with the action under the cursor.
    Detail { server: usize, action: usize },
    /// Whether to delete what is in `doomed`, with the cursor on this one of them.
    Delete(usize),
    Add,
}

/// A provider's entry that the question to delete is about, and whether it stays.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Doomed {
    server: usize,
    provider: Provider,
    spared: bool,
}

/// What the list is about, besides the servers.
#[derive(Debug, Clone, Default)]
pub struct Around {
    /// The providers with a column: those installed, and those that have a server.
    pub providers: Vec<Provider>,
    pub installed: Vec<Provider>,
    /// What there is to say of the whole list: servers that wait for a yes, a file that cannot
    /// be read.
    pub notes: Vec<String>,
    pub dir: PathBuf,
    pub home: Option<PathBuf>,
    /// The rows of the screen, where they are known.
    pub rows: Option<usize>,
}

/// The servers, the search, the cursor and the screen.
pub struct McpPicker {
    list: Vec<Listed>,
    around: Around,
    /// The search and the cursor, as a position among the servers the search lets through.
    cursor: FilteredCursor,
    /// Letters go to the search.
    finding: bool,
    screen: Screen,
    doomed: Vec<Doomed>,
    form: Option<McpAddForm>,
    /// What came of the changes, and how many of them are of earlier ones than the last.
    said: Vec<Said>,
    earlier: usize,
}

impl McpPicker {
    pub fn new(list: Vec<Listed>, around: Around) -> Self {
        Self { list, around, cursor: FilteredCursor::default(), finding: false, screen: Screen::List, doomed: Vec::new(), form: None, said: Vec::new(), earlier: 0 }
    }

    /// Indexes into the list of those that match the search, in its order.
    fn visible(&self) -> Vec<usize> {
        (0..self.list.len()).filter(|&i| matches(&self.list[i], &self.cursor.filter)).collect()
    }

    fn selected(&self) -> Option<&Listed> {
        self.visible().get(self.cursor.selected()).map(|&i| &self.list[i])
    }

    fn actions(&self, server: &Listed) -> Vec<Action> {
        let changes: &[Action] = match () {
            () if of_a_plugin(server).is_some() => &[Action::Plugin],
            () if self.removable(server).next().is_some() => &[Action::Edit, Action::Delete],
            () => &[],
        };
        server.logins().into_iter().map(Action::Login).chain(changes.iter().copied()).chain([Action::Back]).collect()
    }

    /// What Kael can take out of the files that `server` is in.
    fn removable<'a>(&'a self, server: &'a Listed) -> impl Iterator<Item = &'a Held> {
        server.held.iter().filter(|held| server.can_remove(held, &self.around.dir))
    }

    /// Where `server` stays when it is deleted: the files that Kael can't change.
    fn stays<'a>(&'a self, server: &'a Listed) -> impl Iterator<Item = &'a Held> {
        server.held.iter().filter(|held| held.file.is_some() && !server.can_remove(held, &self.around.dir))
    }

    /// Ask whether to delete the server of this name, wherever it is.
    pub fn ask_to_delete(&mut self, name: &str) {
        self.delete((0..self.list.len()).filter(|&at| self.list[at].name == name).collect());
    }

    fn delete(&mut self, servers: Vec<usize>) {
        let of = |server: usize| self.removable(&self.list[server]).map(move |held| Doomed { server, provider: held.provider, spared: false }).collect::<Vec<_>>();
        self.doomed = servers.into_iter().flat_map(of).collect();
        if !self.doomed.is_empty() {
            self.screen = Screen::Delete(0);
            self.earlier = self.said.len();
        }
    }

    pub fn ask_to_add(&mut self) {
        self.form = Some(McpAddForm::new(self.takers()));
        self.screen = Screen::Add;
        self.earlier = self.said.len();
    }

    /// Fill the form in with the server of this name in `place`.
    pub fn ask_to_edit(&mut self, name: &str, place: Place) {
        if let Some(at) = self.list.iter().position(|server| server.name == name && server.place == place) {
            self.edit(at);
        }
    }

    /// Its card when nothing of it can be changed here.
    fn edit(&mut self, at: usize) {
        let server = &self.list[at];
        let entries = self.removable(server).map(|held| (held.provider, Entry::read(&self.around.dir, &server.name, held, server.place))).chain(self.stays(server).map(|held| (held.provider, Err(can_t_change(held, &self.around, server.place))))).collect::<Vec<_>>();
        self.screen = Screen::Detail { server: at, action: 0 };
        if self.removable(server).next().is_none() {
            return;
        }
        self.earlier = self.said.len();
        match McpAddForm::edit(self.takers(), Was { name: server.name.clone(), place: server.place, entries }) {
            Ok(form) => (self.form, self.screen) = (Some(form), Screen::Add),
            Err(why) => {
                let said = Said { done: false, half: false, text: format!("{} {why}", server.name) };
                self.said.push(said);
                self.screen = Screen::List;
            }
        }
    }

    fn takers(&self) -> Takers {
        Takers { dir: self.around.dir.clone(), installed: self.around.installed.clone(), list: self.list.clone() }
    }

    /// After a change: what came of it, and the list as it is now. Whether there is more to ask:
    /// the next server of a paste, or the same one again when it was saved nowhere.
    pub fn changed(&mut self, change: &Change, said: Vec<Said>, list: Vec<Listed>, around: Around) -> bool {
        (self.list, self.around) = (list, around);
        let takers = self.takers();
        let failed = !said.iter().any(|said| said.done || said.half);
        let form = self.form.as_mut().filter(|_| matches!(change, Change::Add(_)));
        let again = form.is_some_and(|form| {
            if failed {
                form.failed(said.iter().map(|said| said.text.as_str()).collect::<Vec<_>>().join(". "));
            }
            let more = !failed && form.next(takers);
            if more && said.iter().any(|said| !said.done) {
                form.failed(format!("The last one: {}", said.iter().filter(|said| !said.done).map(|said| said.text.as_str()).collect::<Vec<_>>().join(". ")));
            }
            failed || more
        });
        if !(again && failed) {
            self.said.extend(said);
        }
        if !again {
            (self.form, self.screen, self.finding) = (None, Screen::List, false);
            self.cursor.clear();
            let name = match change {
                Change::Add(add) => &add.name,
                Change::Remove { name, .. } => name,
            };
            let at = self.list.iter().position(|server| server.name == *name).unwrap_or(self.cursor.selected());
            self.cursor.cursor.selected = at.min(self.list.len().saturating_sub(1));
        }
        again
    }

    /// What came of the changes, to be told once the list is closed.
    pub fn take_said(&mut self) -> Vec<Said> {
        self.earlier = 0;
        std::mem::take(&mut self.said)
    }

    /// A provider answered.
    pub fn take_in(&mut self, answer: &Answer) {
        if let Answer::None { provider, why } = answer {
            let some = self.list.iter().filter_map(|s| s.by(*provider)).any(|held| matches!(held.health, McpHealth::Connected | McpHealth::NeedsLogin | McpHealth::Failed(_)));
            self.around.notes.insert(0, format!("{} couldn't check {}its servers: {why}", provider.name(), if some { "all " } else { "" }));
        }
        take_in(&mut self.list, answer);
    }

    fn checking(&self) -> bool {
        self.list.iter().any(|s| s.held.iter().any(|held| held.health == McpHealth::Checking && held.hidden.is_none()))
    }

    fn file(&self, held: &Held) -> String {
        held.file.as_deref().map(|file| clean(&shown_file(file, &self.around.dir, self.around.home.as_deref()))).unwrap_or_default()
    }

    pub fn press(&mut self, key: Key) -> Outcome {
        match self.screen {
            Screen::List => self.press_list(key),
            Screen::Detail { server, action } => self.press_detail(key, server, action),
            Screen::Delete(at) => self.press_delete(key, at),
            Screen::Add => Outcome::Continue,
        }
    }

    /// One key or paste. A setup pasted into the list opens the form with it.
    pub fn take(&mut self, event: Event) -> Outcome {
        if let (Screen::Add, Some(form)) = (self.screen, &mut self.form) {
            let step = match event {
                Event::Key(key) => form.key(&key),
                Event::Text(text) => {
                    form.text(&text);
                    Step::Stay
                }
                Event::TooLong => {
                    form.failed("That is far too long to be a server's setup. Paste only the part about the server".into());
                    Step::Stay
                }
                Event::Paste(text) => {
                    form.paste(&text);
                    Step::Stay
                }
            };
            return match step {
                Step::Stay => Outcome::Continue,
                Step::Done(Some(add)) => Outcome::Change(Change::Add(add)),
                Step::Done(None) => {
                    (self.form, self.screen) = (None, Screen::List);
                    Outcome::Continue
                }
            };
        }
        match event {
            Event::Key(key) => Key::of(&key).map_or(Outcome::Continue, |key| self.press(key)),
            Event::Paste(text) if self.finding => self.find(&text.split_whitespace().collect::<Vec<_>>().join(" ")),
            Event::Text(text) if self.finding || self.screen == Screen::List && text.starts_with('/') => self.find(&text),
            Event::Text(_) | Event::TooLong => Outcome::Continue,
            Event::Paste(text) => {
                if self.screen == Screen::List && (is_url(text.trim()) || matches!(read(&text), Some(Ok(_)))) {
                    self.ask_to_add();
                    return self.take(Event::Paste(text));
                }
                Outcome::Continue
            }
        }
    }

    /// The letters of a search, from the `/` on when none is open.
    fn find(&mut self, letters: &str) -> Outcome {
        for c in letters.chars() {
            self.press(Key::Char(c));
        }
        Outcome::Continue
    }

    /// Whether the form is up.
    pub fn is_adding(&self) -> bool {
        self.screen == Screen::Add
    }

    /// Whether the list or a card is up, and no question.
    pub fn is_browsing(&self) -> bool {
        matches!(self.screen, Screen::List | Screen::Detail { .. })
    }

    /// The lines to draw for the screen that is up, laid out for at least 24 columns, each cut
    /// to `width`, and no more of them than the screen has. Its first row stays free too: where
    /// a screen is erased from there, tmux keeps a copy of it.
    pub fn draw(&self, width: usize, style: Style) -> Drawn {
        let last = width.max(1) - 1;
        if let (Screen::Add, Some(form)) = (self.screen, &self.form) {
            let drawn = form.draw(width.max(24), self.most(), &crate::render::look::Look::new(style));
            let rows = drawn.rows.into_iter().map(|row| truncate_to_width(&row, last + 1)).collect();
            return Drawn { rows, cursor: drawn.cursor.map(|(row, column)| (row, column.min(last))) };
        }
        let rows = self.render(width, style);
        let typed = in_view(&visible(&self.cursor.filter), &visible(&self.cursor.filter), width.max(24)).1;
        let search = rows.iter().position(|row| strip_ansi(row).starts_with("/ ")).filter(|_| self.finding && self.screen == Screen::List);
        Drawn { rows, cursor: search.map(|row| (row, typed.min(last))) }
    }

    fn most(&self) -> usize {
        self.around.rows.map_or(usize::MAX, |rows| rows.saturating_sub(2))
    }

    fn render(&self, width: usize, style: Style) -> Vec<String> {
        let (room, most) = (width.max(24), self.most());
        let lines = match self.screen {
            Screen::List => self.render_list(room, most, style),
            Screen::Detail { server, action } => self.render_detail(server, action, room, most, style),
            Screen::Delete(at) => self.render_delete(at, room, most, style),
            Screen::Add => Vec::new(),
        };
        lines.into_iter().map(|l| truncate_to_width(&l, width.max(1))).collect()
    }
}

/// Why Kael can't change the file that `held` is in.
fn can_t_change(held: &Held, around: &Around, place: Place) -> String {
    let file = held.file.as_deref().map(|file| shown_file(file, &around.dir, around.home.as_deref())).unwrap_or_default();
    let shared = place == Place::Project && held.file.as_deref().is_some_and(|file| file.ends_with(held.provider.project_file()));
    let why = held.file.as_deref().and_then(|whole| Some(by_hand(held.provider, whole, !shared)?.replacen(&whole.display().to_string(), &file, 1)));
    why.unwrap_or_else(|| format!("{file} is not this project's: change it by hand"))
}

/// Part of a screen, and how soon it gives way on a short one: 0 never, the highest first.
struct Part(u8, Vec<String>);

/// The parts under each other in `most` lines.
fn fit(mut parts: Vec<Part>, most: usize) -> Vec<String> {
    loop {
        let over = parts.iter().map(|part| part.1.len()).sum::<usize>().saturating_sub(most);
        let last = parts.iter_mut().filter(|part| part.0 > 0 && !part.1.is_empty()).max_by_key(|part| part.0);
        let Some(Part(_, lines)) = last.filter(|_| over > 0) else { break };
        let left = lines.len().saturating_sub(over + 1);
        lines.truncate(if left > 1 { left } else { 0 });
        if left > 1 {
            lines.push("…".into());
        }
    }
    in_rows(parts.into_iter().flat_map(|part| part.1).collect(), most)
}

/// `a, b and c`.
pub fn in_a_row(items: &[String]) -> String {
    match items {
        [others @ .., last] if !others.is_empty() => format!("{} and {last}", others.join(", ")),
        _ => items.concat(),
    }
}

/// `rows` cut to `most` above the last one, which says how to get out: one row too many would
/// push a copy into the scrollback with each key.
pub(super) fn in_rows(mut rows: Vec<String>, most: usize) -> Vec<String> {
    if let Some(end) = rows.pop() {
        rows.truncate(most.max(1) - 1);
        rows.push(end);
    }
    rows
}

/// A state's mark: `●` connected, `◌` needs a login or a yes, `✗` failed, `○` set up, off or not
/// used, `·` checking. Never colour alone: the state word sits beside it in lists and cards.
fn mark(held: &Held) -> &'static str {
    match &held.health {
        _ if held.hidden.is_some() => "○",
        McpHealth::Connected => "●",
        McpHealth::NeedsLogin | McpHealth::NeedsApproval => "◌",
        McpHealth::Failed(_) => "✗",
        McpHealth::Checking => "·",
        McpHealth::Disabled | McpHealth::Unknown => "○",
    }
}

/// A state's word as the list and card show it.
fn word(health: &McpHealth) -> &'static str {
    match health {
        McpHealth::Disabled => "off",
        McpHealth::NeedsApproval => "needs your yes",
        McpHealth::Unknown => "set up",
        h => h.label(),
    }
}

/// The word for a server as a whole.
fn state(server: &Listed) -> &'static str {
    match server.place {
        Place::Kael => "built in",
        _ if server.held.iter().all(|held| held.hidden.is_some()) => "not used",
        _ => word(server.health()),
    }
}

/// The colour a state is painted in: amber when the person must act, rust when it failed, faint
/// while off or unknown, and ink (selected) or secondary for the rest.
fn tone(health: &McpHealth, selected: bool) -> Role {
    match health {
        McpHealth::NeedsLogin | McpHealth::NeedsApproval => Role::Decide,
        McpHealth::Failed(_) => Role::Alert,
        McpHealth::Checking | McpHealth::Disabled | McpHealth::Unknown => Role::Faint,
        McpHealth::Connected if selected => Role::Ink,
        McpHealth::Connected => Role::Secondary,
    }
}

/// `text` cut to `width` columns and padded out to it.
fn cell(text: &str, width: usize) -> String {
    let t = truncate_to_width(text, width);
    let pad = width.saturating_sub(display_width(&t));
    format!("{t}{}", " ".repeat(pad))
}

/// `text` with nothing in it that could move the cursor or read as something else.
fn clean(text: &str) -> String {
    if text.is_empty() { "(no name)".into() } else { visible(text) }
}

/// Whether every word of the search, in any case, is in the server's name, address or providers.
fn matches(s: &Listed, search: &str) -> bool {
    let providers: Vec<&str> = s.held.iter().map(|held| held.provider.name()).collect();
    let hay = format!("{} {} {}", s.name, s.target(), providers.join(" ")).to_lowercase();
    search.split_whitespace().all(|w| hay.contains(&w.to_lowercase()))
}
