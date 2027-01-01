//! The form for a new MCP server, `a` in the `/mcp` list or `/mcp add`, and for changing one, `e`
//! or `/mcp edit`: that has no name and no place to choose, and hides a key until it is typed in.
//!
//! ```text
//! ━━ ADD AN MCP SERVER ────────────────────────────── /mcp add
//! › npx -y @linear/mcp-server
//! ────────────────────────────────────────────────────────────
//! ✓ found linear   runs locally (npx)
//!
//! NAME
//! › linear
//! ────────────────────────────────────────────────────────────
//!
//! ENV
//! › KEY=value, space apart (optional)
//! ────────────────────────────────────────────────────────────
//!
//! USE IN
//!   ✓ claude   ✓ codex   ✓ antigravity   ✓ grok
//!
//! SAVE FOR
//!   ● all my projects   ○ this project
//!
//! saved to your own settings of each, not in git
//! [enter] Add   [tab] next field   [space] tick   [esc] cancel
//! ```
//!
//! Tab and Shift-Tab move between the fields, Enter adds the server from any of them, Esc
//! cancels, or skips to the next server when several were pasted. The name fills itself in from what was pasted until typed. A README's JSON or
//! `mcp add` line is read into the fields, to look over before it is added; when it holds
//! several servers, the form comes back for each.

mod draw;
#[cfg(test)]
mod tests;

use kael_shared::domain::kbd::word;
use crossterm::event::{KeyCode, KeyEvent};
use kael_backend::infrastructure::mcp_change::{in_words, Adding, Entry, Refusal, Takers};
use kael_backend::infrastructure::mcp_list::{Place, Provider};
use kael_backend::infrastructure::mcp_new_server::{self, is_url, speaks_sse, Example, Named, NewServer};
use kael_backend::infrastructure::mcp_project_file::{parse_env, quoted, quoted_words, valid_name, write_env, McpSpec};

use crate::input::editor::Editor;
use crate::views::interactive::{field_key, is_cancel, typed, Step};

/// The fields, in Tab order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Field {
    Target,
    Name,
    /// Environment values, or a URL's headers.
    Values,
    /// The providers, with the cursor on the one at this index.
    UseIn(usize),
    SaveFor,
}

/// What was pasted, whole: what the fields do not show of it stays with it until the first one is
/// emptied.
struct Pasted {
    server: NewServer,
    /// The first field and the values as they were filled in.
    target: String,
    values: String,
}

/// An example that was taken out for the person's own value: the first field and the values as they
/// were and as they are without it.
struct Doubted {
    before: (String, String),
    after: (String, String),
    example: Example,
}

/// The server that is changed.
pub struct Was {
    pub name: String,
    pub place: Place,
    /// What each provider that has it has, or why Kael can't read that.
    pub entries: Vec<(Provider, Result<Entry, String>)>,
}

impl Was {
    fn of(&self, provider: Provider) -> Option<&Result<Entry, String>> {
        self.entries.iter().find(|(of, _)| *of == provider).map(|(_, entry)| entry)
    }

    /// Those that have it in another way than the first, whose server the form had at first.
    fn others(&self) -> Vec<Provider> {
        let mut read = self.entries.iter().filter_map(|(provider, entry)| Some((*provider, entry.as_ref().ok()?)));
        let first = read.next().map(|(_, entry)| &entry.server);
        read.filter(move |(_, entry)| first.is_some_and(|first| !entry.is(first))).map(|(provider, _)| provider).collect()
    }
}

pub struct McpAddForm {
    was: Option<Was>,
    /// The fields of a server that is changed whose keys show, because the person changed them.
    open: Vec<Field>,
    target: Editor,
    name: Editor,
    values: Editor,
    pasted: Option<Pasted>,
    /// The name was typed: it no longer follows what was pasted.
    name_typed: bool,
    field: Field,
    takers: Takers,
    /// The providers that the person took the tick off.
    unticked: Vec<Provider>,
    /// Where to save it, once the person chose.
    place: Option<Place>,
    problem: Option<String>,
    doubted: Option<Doubted>,
    /// The other servers of what was pasted, and how many it had.
    waiting: Vec<Named>,
    of: usize,
}

impl McpAddForm {
    pub fn new(takers: Takers) -> Self {
        Self {
            was: None,
            open: Vec::new(),
            target: Editor::default(),
            name: Editor::default(),
            values: Editor::default(),
            pasted: None,
            name_typed: false,
            field: Field::Target,
            takers,
            unticked: Vec::new(),
            place: None,
            problem: None,
            doubted: None,
            waiting: Vec::new(),
            of: 1,
        }
    }

    /// The form to change a server, filled in with what the first provider that has it has.
    pub fn edit(takers: Takers, was: Was) -> Result<Self, String> {
        let first = was.entries.iter().find_map(|(_, entry)| entry.as_ref().ok()).map(|entry| entry.server.clone());
        let Some(first) = first else { return Err(was.entries.iter().find_map(|(_, entry)| entry.as_ref().err().cloned()).unwrap_or_default()) };
        let same = |provider: &Provider| was.of(*provider).is_some_and(|entry| entry.as_ref().is_ok_and(|entry| entry.is(&first)));
        let unticked = Provider::ALL.into_iter().filter(|provider| !same(provider)).collect();
        let mut form = Self { was: Some(was), unticked, ..Self::new(takers) };
        form.fill(None, &first);
        Ok(form)
    }

    /// The form for the next server of the same paste, with the ticks and the place as they were.
    pub fn next(&mut self, takers: Takers) -> bool {
        if self.waiting.is_empty() {
            return false;
        }
        self.takers = takers;
        let Named { name, server } = self.waiting.remove(0);
        self.fill(name, &server);
        true
    }

    /// Nothing was saved, and why.
    pub fn failed(&mut self, why: String) {
        self.problem = Some(why);
    }

    fn is_url(&self) -> bool {
        let text = self.target.text().trim_start().to_ascii_lowercase();
        text.starts_with("http://") || text.starts_with("https://")
    }

    /// The server the fields describe, or what is wrong with them. One that was pasted and not
    /// changed is saved as it came.
    fn server(&self) -> Result<NewServer, String> {
        let same_values = self.pasted.as_ref().filter(|pasted| pasted.values == self.values.text() && is_url(&pasted.target) == self.is_url());
        if let Some(pasted) = self.pasted_now().filter(|pasted| pasted.values == self.values.text()) {
            return Ok(pasted.server.clone());
        }
        let text = self.target.text();
        let values = match same_values {
            Some(pasted) => pasted.server.values().to_vec(),
            None if self.is_url() => last_of_each(headers(self.values.text())?),
            None => last_of_each(parse_env(self.values.text()).map_err(|e| format!("env: {e}"))?),
        };
        let server = match (self.pasted_now(), &self.pasted) {
            (Some(pasted), _) => pasted.server.with_values(values),
            (None, Some(pasted)) => NewServer::typed_over(&pasted.server, text, values)?,
            (None, None) => mcp_new_server::typed(text, values)?,
        };
        Ok(match &self.pasted {
            Some(Pasted { server: pasted, target, .. }) => NewServer { sse: self.is_url() && if speaks_sse(target) == speaks_sse(text) { pasted.sse } else { server.sse }, place: pasted.place, left_out: pasted.left_out.clone(), ..server },
            None => server,
        })
    }

    /// What was pasted, while its address or command stands as it was filled in.
    fn pasted_now(&self) -> Option<&Pasted> {
        self.pasted.as_ref().filter(|pasted| pasted.target == self.target.text())
    }

    /// What the target alone describes, while the other fields are still being typed.
    fn found(&self) -> Option<NewServer> {
        self.pasted_now().map(|pasted| pasted.server.clone()).or_else(|| mcp_new_server::typed(self.target.text(), Vec::new()).ok())
    }

    /// Where it is saved: as chosen, or as the pasted line has it.
    fn place(&self) -> Place {
        self.was.as_ref().map(|was| was.place).or(self.place).or(self.pasted.as_ref().and_then(|pasted| pasted.server.place)).unwrap_or(Place::Everywhere)
    }

    /// The installed providers, or all of them when none is, and those that have it, each with why
    /// it cannot take this server.
    fn choices(&self) -> Vec<(Provider, Option<Refusal>)> {
        let (name, server, place) = (self.name(), self.server().ok(), self.place());
        let none = self.takers.installed.is_empty() && self.was.is_none();
        let has = |provider: Provider| self.was.as_ref().and_then(|was| was.of(provider));
        let refused = |provider: Provider| match (has(provider), &server) {
            (Some(Err(why)), _) => Some(Refusal::Cannot(why.clone())),
            (Some(Ok(entry)), Some(server)) if !entry.is(server) => entry.refused(&self.takers.dir, &name, server).map(Refusal::Cannot),
            (Some(Ok(_)), _) => None,
            (None, _) => self.takers.refused(provider, &name, server.as_ref(), place),
        };
        let shown = |provider: &Provider| none || has(*provider).is_some() || self.takers.installed.contains(provider);
        Provider::ALL.into_iter().filter(shown).map(|provider| (provider, refused(provider))).collect()
    }

    /// Fill the fields in from a README's JSON or `mcp add` line. Whether `text` was one.
    fn read_in(&mut self, text: &str) -> bool {
        match mcp_new_server::read(text) {
            None => return false,
            Some(Err(why)) => {
                if self.was.is_none() {
                    self.clear();
                }
                self.problem = Some(why);
            }
            Some(Ok(found)) if self.was.is_some() && found.len() > 1 => {
                self.problem = Some(format!("That has {} servers: paste only the one for {}", found.len(), self.name()));
            }
            Some(Ok(found)) => {
                self.clear();
                if found.len() > 1 || self.waiting.is_empty() {
                    self.of = found.len();
                    self.waiting.clear();
                }
                self.waiting.splice(..0, found);
                self.next(self.takers.clone());
            }
        }
        true
    }

    /// Nothing of what stood here belongs to what was pasted now, but the ticks and the place do,
    /// and the others of an earlier paste still wait.
    fn clear(&mut self) {
        let (unticked, waiting) = (std::mem::take(&mut self.unticked), std::mem::take(&mut self.waiting));
        let was = self.was.take();
        *self = Self { was, unticked, waiting, open: std::mem::take(&mut self.open), of: self.of, place: self.place, ..Self::new(std::mem::take(&mut self.takers)) };
    }

    fn fill(&mut self, name: Option<String>, server: &NewServer) {
        let target = server.target();
        let values = values_text(server, server.values());
        self.target.set(&target);
        self.values.set(&values);
        self.name_typed = name.is_some();
        self.name.set(&name.unwrap_or_default());
        if self.was.is_none() {
            self.target.home();
        }
        self.pasted = Some(Pasted { server: server.clone(), target, values });
        self.field = Field::Target;
        self.problem = None;
    }

    /// The name: typed, or made from what was pasted.
    fn name(&self) -> String {
        if let Some(was) = &self.was {
            was.name.clone()
        } else if self.name_typed {
            self.name.text().trim().to_string()
        } else {
            self.found().map(|s| s.spec.suggested_name()).unwrap_or_default()
        }
    }

    fn step_field(&mut self, forward: bool) {
        let fields: &[Field] = if self.was.is_some() { &[Field::Target, Field::Values, Field::UseIn(0)] } else { &[Field::Target, Field::Name, Field::Values, Field::UseIn(0), Field::SaveFor] };
        let same = |field: &Field| std::mem::discriminant(field) == std::mem::discriminant(&self.field);
        let at = fields.iter().position(same).unwrap_or(0);
        let n = fields.len();
        self.field = fields[if forward { (at + 1) % n } else { (at + n - 1) % n }];
        if self.field == Field::Name && !self.name_typed {
            self.name.set(&self.name());
        }
    }

    fn editor(&mut self) -> Option<&mut Editor> {
        match self.field {
            Field::Target => Some(&mut self.target),
            Field::Name => Some(&mut self.name),
            Field::Values => Some(&mut self.values),
            Field::UseIn(_) | Field::SaveFor => None,
        }
    }

    /// Enter: what to add to which providers, nothing when all of them have it like this, or why
    /// it cannot be added yet.
    fn save(&mut self) -> Result<Option<Adding>, String> {
        if let Some(Doubted { before, .. }) = self.doubted.as_ref().filter(|doubted| doubted.after == self.typed()) {
            self.target.set(&before.0);
            self.values.set(&before.1);
        }
        let server = self.server()?;
        let name = self.name();
        if self.was.is_none() && !valid_name(&name) {
            return Err(format!("name: `{name}` is not usable (letters, digits, - and _)"));
        }
        let now = self.typed();
        if let Some(Doubted { after, example, .. }) = self.doubted.take_if(|doubted| doubted.before != now) {
            let no_value = |(_, value): &(String, String)| value.is_empty() || value.ends_with("Bearer") || value.ends_with("Basic");
            let missing = if example.of_a_value { server.values().iter().any(|value| value.0 == example.of && no_value(value)) } else { after.0 == now.0 };
            if missing {
                let what = if example.of_a_value { format!("{} has no value yet", example.of) } else { format!("nothing stands in place of {} yet", example.of) };
                return Err(format!("{what}: put your own there, or press {enter} again to add it without one", enter = word::ENTER));
            }
        }
        let had_it = |example: &Example| self.was.iter().flat_map(|was| &was.entries).any(|(_, entry)| entry.as_ref().is_ok_and(|entry| entry.server.example().as_ref() == Some(example)));
        if let Some(example) = server.example().filter(|example| self.doubted.is_none() && !had_it(example)) {
            self.take_out(&example, &server);
            let asks = format!("{example}, or press {enter} again to keep it as it was", enter = word::ENTER);
            self.doubted = Some(Doubted { before: now, after: self.typed(), example });
            return Err(asks);
        }
        let (mut can, mut cannot) = (Vec::new(), Vec::new());
        for (provider, why) in self.choices().into_iter().filter(|(provider, _)| !self.unticked.contains(provider)) {
            match why {
                None => can.push(provider),
                Some(why) => cannot.push((provider, why)),
            }
        }
        if can.is_empty() {
            return Err(if cannot.is_empty() { "tick a provider to use it in".into() } else { self.advice(&cannot) });
        }
        let was: Vec<Entry> = self.was.iter().flat_map(|was| &was.entries).filter_map(|(_, entry)| entry.clone().ok()).collect();
        can.retain(|provider| !was.iter().any(|entry| entry.held.provider == *provider && entry.is(&server)));
        Ok((!can.is_empty()).then(|| Adding { name, server, place: self.place(), providers: can, was }))
    }

    /// Why they can't have it. The name of one that is changed stays.
    fn advice(&self, refused: &[(Provider, Refusal)]) -> String {
        if self.was.is_some() { in_words(refused).join(", ") } else { Takers::advice(refused) }
    }

    fn typed(&self) -> (String, String) {
        (self.target.text().to_string(), self.values.text().to_string())
    }

    /// Puts the cursor where the person's own value goes, in place of the example. What stands
    /// before a header's key, like `Bearer`, stays.
    fn take_out(&mut self, example: &Example, server: &NewServer) {
        let (editor, text, at) = if example.of_a_value {
            self.field = Field::Values;
            let mut values = server.values().to_vec();
            let Some(which) = values.iter().position(|(name, _)| *name == example.of) else { return };
            let kept = values[which].1.rsplit_once(' ').filter(|_| self.is_url()).map(|(scheme, _)| format!("{scheme} "));
            values[which].1 = kept.unwrap_or_default();
            (&mut self.values, values_text(server, &values), values_text(server, &values[..=which]).len())
        } else {
            self.field = Field::Target;
            let value = &example.of[example.of.rfind('=').map_or(0, |at| at + 1)..];
            let Some(at) = self.target.text().find(&example.of).map(|at| at + example.of.len() - value.len()) else { return };
            let text = format!("{}{}", &self.target.text()[..at], &self.target.text()[at + value.len()..]);
            (&mut self.target, text, at)
        };
        editor.set(&text);
        while editor.cursor() > at {
            editor.left();
        }
    }

    /// Space or an arrow on the ticks. Whether the key was theirs.
    fn choose(&mut self, k: &KeyEvent) -> bool {
        let space = typed(k) == Some(' ');
        match self.field {
            Field::UseIn(at) => {
                let choices = self.choices();
                match k.code {
                    KeyCode::Left => self.field = Field::UseIn(at.saturating_sub(1)),
                    KeyCode::Right => self.field = Field::UseIn((at + 1).min(choices.len().saturating_sub(1))),
                    _ if space => match choices.get(at) {
                        Some((provider, Some(why))) => self.problem = Some(self.advice(&[(*provider, why.clone())])),
                        Some((provider, None)) if self.unticked.contains(provider) => self.unticked.retain(|unticked| unticked != provider),
                        Some((provider, None)) => self.unticked.push(*provider),
                        None => {}
                    },
                    _ => return false,
                }
            }
            Field::SaveFor => match k.code {
                KeyCode::Left => self.place = Some(Place::Everywhere),
                KeyCode::Right => self.place = Some(Place::Project),
                _ if space => self.place = Some(if self.place() == Place::Project { Place::Everywhere } else { Place::Project }),
                _ => return false,
            },
            _ => return false,
        }
        true
    }

    /// A key; [`Step::Done`] with what to add, or with nothing when the person left.
    pub fn key(&mut self, k: &KeyEvent) -> Step<Option<Adding>> {
        match k.code {
            KeyCode::Esc if self.next(self.takers.clone()) => return Step::Stay,
            _ if is_cancel(k) => return Step::Done(None),
            KeyCode::Enter => {
                let text = self.target.text().to_string();
                if text.is_empty() && self.problem.is_some() && self.doubted.is_none() {
                    return Step::Stay;
                }
                let is_whole = self.pasted_now().is_some() || self.was.is_some() && text.contains('\n');
                if is_whole || !self.read_in(&text) {
                    match self.save() {
                        Ok(add) => return Step::Done(add),
                        Err(e) => self.problem = Some(e),
                    }
                }
                return Step::Stay;
            }
            KeyCode::Tab | KeyCode::Down => self.step_field(true),
            KeyCode::BackTab | KeyCode::Up => self.step_field(false),
            _ => {
                self.problem = None;
                let before = self.typed();
                if !self.choose(k) && self.editor().is_some_and(|editor| field_key(editor, k)) {
                    if before != self.typed() {
                        self.open.push(self.field);
                    }
                    self.edited();
                }
            }
        }
        Step::Stay
    }

    fn edited(&mut self) {
        if self.field == Field::Name {
            self.name_typed = true;
        }
        if self.was.is_some() {
            self.drop_the_other_kinds_values();
        } else if self.target.text().trim().is_empty() && self.pasted.is_some() {
            self.clear();
        }
    }

    /// A command's environment values are no headers, nor the other way round: they go once the
    /// server that is changed is the other kind.
    fn drop_the_other_kinds_values(&mut self) {
        let other_kind = self.pasted.as_ref().is_some_and(|pasted| pasted.values == self.values.text() && is_url(&pasted.target) != self.is_url());
        if other_kind && mcp_new_server::typed(self.target.text(), Vec::new()).is_ok() {
            self.values.set("");
        }
    }

    /// Letters that came together, as if each was typed.
    pub fn text(&mut self, text: &str) {
        for c in text.chars() {
            self.key(&crate::views::interactive::plain(KeyCode::Char(c)));
        }
    }

    pub fn paste(&mut self, text: &str) {
        self.problem = None;
        let a_server = self.field == Field::Target || matches!(mcp_new_server::read(text), Some(Ok(_)));
        if a_server && self.read_in(text) {
            return;
        }
        let replaces = if self.was.is_some() { !self.open.contains(&Field::Target) && !text.starts_with(|c: char| c.is_whitespace() || c == '-') } else { self.target.cursor() == 0 };
        if self.field == Field::Target && replaces && self.pasted_now().is_some() {
            if self.was.is_some() { self.target.set("") } else { self.clear() }
        }
        let text = &if self.field == Field::Values && text.trim().contains('\n') { settings_of(text) } else { text.to_string() };
        let mut one_line = text.replace("\\\n", " ").split_whitespace().collect::<Vec<_>>().join(" ");
        let untouched = self.was.is_some() && !self.open.contains(&self.field);
        let text_there = self.editor().map(|editor| editor.text().to_string()).unwrap_or_default();
        let hidden = untouched && self.without_keys(self.field, &text_there) != text_there;
        let of_a_name = !self.is_url() && ends_without_its_value(&text_there) && !is_a_setting(&one_line);
        let apart = if self.field == Field::Values { untouched && !of_a_name } else { hidden };
        self.open.push(self.field);
        if let Some(editor) = self.editor() {
            if hidden {
                editor.set(&text_there);
            }
            if (text.starts_with(char::is_whitespace) || apart) && !editor.before_cursor().is_empty() && !editor.before_cursor().ends_with(char::is_whitespace) {
                one_line.insert(0, ' ');
            }
            editor.insert_str(&one_line);
            self.edited();
        }
    }
}

/// Whether `text` ends in `NAME=`, so that what is pasted next is the value.
fn ends_without_its_value(text: &str) -> bool {
    let last = text.rsplit(char::is_whitespace).next().unwrap_or_default();
    last.len() > 1 && last.find('=') == Some(last.len() - 1)
}

/// Whether `text` starts with `NAME=value`, and is no key that ends in `=`.
fn is_a_setting(text: &str) -> bool {
    text.split_once('=').is_some_and(|(name, value)| !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') && !value.trim_start_matches('=').is_empty())
}

/// The values as a file can hold them: of a name that is there twice, the last one counts.
fn last_of_each(values: Vec<(String, String)>) -> Vec<(String, String)> {
    let is_last = |at: usize| !values[at + 1..].iter().any(|later| later.0 == values[at].0);
    (0..values.len()).filter(|&at| is_last(at)).map(|at| values[at].clone()).collect()
}

/// `values` as the field for `server`'s holds them.
fn values_text(server: &NewServer, values: &[(String, String)]) -> String {
    match &server.spec {
        McpSpec::Http { .. } => {
            let as_read = |name: &str, value: &str| headers(&format!("{name}: {value}")).is_ok_and(|read| read == [(name.to_string(), value.to_string())]);
            values.iter().map(|(name, value)| format!("{name}: {}", if as_read(name, value) { value.clone() } else { quoted(value) })).collect::<Vec<_>>().join("  ")
        }
        McpSpec::Stdio { .. } => write_env(values),
    }
}

/// The settings of a pasted `.env` file, without its comments.
fn settings_of(text: &str) -> String {
    text.lines().filter(|line| !line.trim_start().starts_with('#')).map(|line| line.trim_start().strip_prefix("export ").unwrap_or(line)).collect::<Vec<_>>().join("\n")
}

/// The headers in `Name: value` text, several after each other: a word that ends in `:` starts
/// the next one. A value in quotes stays as it is.
fn headers(text: &str) -> Result<Vec<(String, String)>, String> {
    let mut found: Vec<(String, String)> = Vec::new();
    let mut rest = text.trim_start();
    while !rest.is_empty() {
        let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
        let word = &rest[..end];
        let whole = found.last().is_some_and(|(_, value)| value.is_empty() && rest.starts_with(['"', '\''])).then(|| first_quoted(rest)).flatten();
        rest = whole.as_ref().map_or(&rest[end..], |(_, after)| after).trim_start();
        match (word.strip_suffix(':'), found.last_mut(), whole) {
            (_, Some((_, value)), Some((quoted, _))) => *value = quoted,
            (Some(name), _, _) if !name.is_empty() => found.push((name.to_string(), String::new())),
            (_, Some((_, value)), _) => *value = format!("{value} {word}").trim_start().to_string(),
            _ => match word.split_once(':') {
                Some((name, value)) if !name.is_empty() => found.push((name.to_string(), value.to_string())),
                _ => return Err("headers: write each one as Name: value".into()),
            },
        }
    }
    Ok(found)
}

/// The word in quotes that `text` starts with, and what stands after it; nothing when the quotes
/// do not close.
fn first_quoted(text: &str) -> Option<(String, &str)> {
    let mut quote = None;
    let end = text.char_indices().find_map(|(at, c)| match quote {
        Some(open) => {
            quote = (c != open).then_some(open);
            None
        }
        None if c.is_whitespace() => Some(at),
        None => {
            quote = ['"', '\''].contains(&c).then_some(c);
            None
        }
    });
    let end = end.unwrap_or(text.len());
    let word = quoted_words(&text[..end]).ok().filter(|_| quote.is_none())?.concat();
    Some((word, &text[end..]))
}
