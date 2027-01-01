use kael_shared::domain::kbd::{cap, text};
use super::{Field, McpAddForm, Was};
use crate::render::look::{self, Look};
use crate::render::{display_width, truncate_to_width, wrap_to_width};
use crate::views::interactive::Drawn;
use crate::views::mcp_picker::{in_a_row, in_rows, title};
use kael_approval::domain::visible_text::visible;
use kael_backend::infrastructure::mcp_change::{in_words, Refusal, Refused};
use kael_backend::infrastructure::mcp_list::{Place, Provider};
use kael_backend::infrastructure::mcp_new_server::text_without_keys;

/// The widest the form is drawn.
const FORM_MAX: usize = 72;

/// A row, how soon it gives way on a short screen (0 never, the highest first; of a text over
/// several rows the last goes first), and the column of the text cursor in it.
struct Row(u8, String, Option<usize>);

/// What the cursor is not in, and the rest of a long text.
const MORE: u8 = 10;

/// The providers it goes to, when the cursor is not on them.
const TICKS: u8 = 5;

/// How soon row `at` of a text gives way whose first one does so at `first`.
fn later(first: u8, at: usize) -> u8 {
    first + at.min(9) as u8
}

impl McpAddForm {
    /// The form in at most `most` rows of `width` columns.
    pub fn draw(&self, width: usize, most: usize, lk: &Look) -> Drawn {
        let width = width.min(FORM_MAX);
        let right = if self.of > 1 { format!("{} of {}", self.of - self.waiting.len(), self.of) } else { "/mcp add".into() };
        let top = match &self.was {
            Some(was) => look::menu_top(&format!("edit {}", visible(&was.name)), title(was.place), width, lk),
            None => look::menu_top("add an mcp server", &right, width, lk),
        };
        let mut rows = vec![Row(0, top, None)];
        self.field(Field::Target, width, lk, &mut rows);
        match self.found() {
            Some(found) => {
                let as_it_was = self.was.is_some() && self.pasted_now().is_some();
                let how = if self.pasted_now().is_some() { "✓ read what you pasted:" } else { "✓ found" };
                let about = lk.secondary(&visible(&found.spec.about()));
                rows.push(Row(40, truncate_to_width(&if as_it_was { about } else { format!("{} {}   {about}", lk.added(how), lk.ink(&self.name())) }, width), None));
                if let Some(not_saved) = found.not_saved() {
                    rows.extend(wrap_to_width(&format!("! {}", visible(&not_saved)), width).iter().enumerate().map(|(at, line)| Row(later(MORE, at), lk.decide(line), None)));
                }
            }
            None => rows.push(Row(40, truncate_to_width(&lk.secondary("Paste a URL, a command, or the JSON from a README."), width), None)),
        }
        let fields: &[Field] = if self.was.is_some() { &[Field::Values] } else { &[Field::Name, Field::Values] };
        for &field in fields {
            rows.push(Row(50, String::new(), None));
            self.field(field, width, lk, &mut rows);
        }
        self.use_in(width, lk, &mut rows);
        if self.was.is_none() {
            self.save_for(width, lk, &mut rows);
        }
        rows.push(Row(50, String::new(), None));
        if let Some(problem) = &self.problem {
            let lines = wrap_to_width(&format!("✗ {}", visible(problem)), width);
            rows.extend(lines.iter().enumerate().map(|(at, line)| Row(later(0, at), lk.alert(line), None)));
        }
        rows.extend(wrap_to_width(&self.where_to(), width).iter().enumerate().map(|(at, line)| Row(later(30, at), lk.faint(line), None)));
        let leave = if self.waiting.is_empty() { "cancel" } else { "skip this one" };
        let on_ticks = matches!(self.field, Field::UseIn(_) | Field::SaveFor);
        let mut keys = vec![(cap::ENTER, if self.was.is_some() { "Save" } else { "Add" }), (text!(cap::LEFT_RIGHT, " ", cap::SPACE), "choose"), (cap::TAB, "next field"), (cap::ESC, leave)];
        if !on_ticks {
            keys.remove(1);
        }
        rows.extend(look::key_rows(&keys, width, lk).into_iter().map(|row| Row(MORE, row, None)));
        if let Some(leave) = rows.last_mut() {
            leave.0 = 0;
        }
        while rows.len() > most {
            let Some(at) = (0..rows.len()).rev().filter(|&at| rows[at].0 > 0).max_by_key(|&at| rows[at].0) else { break };
            if rows.remove(at).0 % 10 > 0 {
                let before = &mut rows[at - 1].1;
                *before = truncate_to_width(&format!("{before}…"), width);
            }
        }
        let cursor = rows.iter().enumerate().find_map(|(at, row)| row.2.map(|column| (at, column)));
        Drawn { rows: in_rows(rows.into_iter().map(|row| row.1).collect(), most), cursor }
    }

    /// A field: its label (faint capitals, none for the first), the `›` line and its underline.
    /// What looks like a key is hidden once the cursor has left it.
    fn field(&self, field: Field, width: usize, lk: &Look, rows: &mut Vec<Row>) {
        let (label, editor, placeholder) = match field {
            Field::Name => ("name", &self.name, "made from what you pasted"),
            Field::Values if self.is_url() => ("headers", &self.values, "Authorization: Bearer … (optional)"),
            Field::Values => ("env", &self.values, "KEY=value, space apart (optional)"),
            _ => ("", &self.target, "paste a URL, a command, or JSON from a README"),
        };
        if !label.is_empty() {
            rows.push(Row(30, lk.faint(&look::caps(label)), None));
        }
        let focused = self.field == field;
        let hidden = self.without_keys(field, editor.text());
        let whole = focused && (self.was.is_none() || self.open.contains(&field) || hidden == editor.text());
        let shown = if whole { editor.text().to_string() } else { hidden };
        let before = if whole { visible(&editor.text()[..editor.cursor()]) } else if focused { visible(&shown) } else { String::new() };
        let (text, column) = look::in_view(&visible(&shown), &before, width);
        let [line, under] = look::input_line("›", &text, placeholder, width, focused, lk);
        rows.push(Row(if focused { 0 } else { MORE }, line, focused.then_some(column)));
        rows.push(Row(if focused { 0 } else { 60 }, under, None));
    }

    /// `field`, which holds `text`, as it is shown while the cursor is elsewhere.
    pub(super) fn without_keys(&self, field: Field, text: &str) -> String {
        match field {
            Field::Name => self.name(),
            Field::Values if text.trim().is_empty() => String::new(),
            Field::Values => self.server().map_or_else(|_| "••••".into(), |server| server.values_without_keys()),
            _ => text_without_keys(text),
        }
    }

    /// `✓ claude   ○ codex`, and why one can't be ticked.
    fn use_in(&self, width: usize, lk: &Look, rows: &mut Vec<Row>) {
        let known = self.found().is_some();
        let mut why = Vec::new();
        let shown = |(at, (provider, refused)): (usize, &(Provider, Option<Refusal>))| {
            let on = refused.is_none() && !self.unticked.contains(provider);
            let text = format!("{} {}", if on { "✓" } else { "○" }, provider.name());
            let here = self.field == Field::UseIn(at);
            format!("{}{}", look::marker(here), if here { lk.strong(&text) } else if on { lk.secondary(&text) } else { lk.faint(&text) })
        };
        let choices = self.choices();
        let ticks: Vec<String> = choices.iter().enumerate().map(shown).collect();
        let ticked = self.ticked();
        let refused: Refused = choices.into_iter().filter_map(|(provider, why)| Some((provider, why?))).filter(|(_, why)| known || *why == Refusal::NotInstalled).collect();
        let mut reasons = in_words(&refused);
        if self.unticked.contains(&Provider::Grok) && ticked.contains(&Provider::Claude) && self.was.as_ref().is_none_or(|was| was.of(Provider::Grok).is_none()) {
            reasons.push("grok also reads what claude has".into());
        }
        let other: Vec<String> = self.was.iter().flat_map(|was| was.others()).filter(|provider| self.unticked.contains(provider) && !refused.iter().any(|(of, _)| of == provider)).map(|provider| provider.name().to_string()).collect();
        if !other.is_empty() {
            reasons.push(format!("{} {} it in another way: tick {} to make it the same", in_a_row(&other), if other.len() > 1 { "have" } else { "has" }, if other.len() > 1 { "them" } else { "it" }));
        }
        for reason in reasons {
            why.extend(wrap_to_width(&visible(&reason), width.saturating_sub(2)).into_iter().enumerate());
        }
        rows.push(Row(50, String::new(), None));
        rows.push(Row(30, lk.faint(&look::caps("use in")), None));
        let mut lines = vec![String::new()];
        for tick in &ticks {
            let line = lines.last_mut().map(std::mem::take).unwrap_or_default();
            let both = if line.is_empty() { tick.clone() } else { format!("{line} {tick}") };
            lines.pop();
            lines.extend(if display_width(&both) <= width { vec![both] } else { vec![line, tick.clone()] });
        }
        rows.extend(lines.iter().map(|line| Row(if matches!(self.field, Field::UseIn(_)) { 0 } else { TICKS }, truncate_to_width(line, width), None)));
        rows.extend(why.iter().map(|(at, line)| Row(later(20, *at), format!("  {}", lk.faint(line)), None)));
    }

    fn save_for(&self, width: usize, lk: &Look, rows: &mut Vec<Row>) {
        let shown = |(place, text): (Place, &str)| {
            let on = self.place() == place;
            let here = on && self.field == Field::SaveFor;
            let text = format!("{} {text}", if on { "●" } else { "○" });
            format!("{}{}", look::marker(here), if here { lk.strong(&text) } else if on { lk.secondary(&text) } else { lk.faint(&text) })
        };
        rows.push(Row(50, String::new(), None));
        rows.push(Row(30, lk.faint(&look::caps("save for")), None));
        rows.push(Row(if self.field == Field::SaveFor { 0 } else { MORE }, truncate_to_width(&[(Place::Everywhere, "all my projects"), (Place::Project, "this project")].map(shown).join(" "), width), None));
    }

    fn ticked(&self) -> Vec<Provider> {
        self.choices().into_iter().filter(|(provider, why)| why.is_none() && !self.unticked.contains(provider)).map(|(provider, _)| provider).collect()
    }

    /// `changes claude and codex · adds it to grok`
    fn what_changes(&self, was: &Was) -> String {
        let names = |providers: &[Provider]| in_a_row(&providers.iter().map(|provider| provider.name().to_string()).collect::<Vec<_>>());
        let has = |provider: &Provider| was.of(*provider).and_then(|entry| entry.as_ref().ok());
        let stays: Vec<Provider> = was.entries.iter().map(|(provider, _)| *provider).filter(|provider| self.unticked.contains(provider)).collect();
        let mut said = Vec::new();
        if let Ok(server) = self.server() {
            let (there, new): (Vec<Provider>, Vec<Provider>) = self.ticked().into_iter().partition(|provider| has(provider).is_some());
            let other: Vec<Provider> = there.into_iter().filter(|provider| has(provider).is_some_and(|entry| !entry.is(&server))).collect();
            let old = other.iter().filter_map(has).flat_map(|entry| entry.server.values()).map(|(name, _)| visible(name)).collect::<std::collections::BTreeSet<_>>();
            let mut gone: Vec<String> = old.into_iter().filter(|name| !server.values().iter().any(|(kept, _)| visible(kept) == *name)).collect();
            gone.extend(other.iter().filter_map(has).flat_map(|entry| entry.loses(&server)).map(|name| visible(&name)).collect::<std::collections::BTreeSet<_>>());
            if !other.is_empty() {
                said.push(format!("changes {}{}", names(&other), if gone.is_empty() { String::new() } else { format!(" and takes out {}", in_a_row(&gone)) }));
            }
            if !new.is_empty() {
                let left: Vec<String> = was.entries.iter().find_map(|(_, entry)| entry.as_ref().ok()).map(|first| first.others.clone()).unwrap_or_default();
                said.push(format!("adds it to {}{}", names(&new), if left.is_empty() { String::new() } else { format!(" without its {}", in_a_row(&left)) }));
            }
        }
        if said.is_empty() {
            said.push("nothing is changed yet".into());
        }
        if !stays.is_empty() {
            said.push(format!("{} {} it as it is", names(&stays), if stays.len() > 1 { "keep" } else { "keeps" }));
        }
        said.join(" · ")
    }

    /// Where it ends up, in words.
    fn where_to(&self) -> String {
        if let Some(was) = &self.was {
            return self.what_changes(was);
        }
        let keyed = self.server().map_or(!self.values.text().trim().is_empty(), |server| server.private());
        let ticked = self.ticked();
        let files: Vec<String> = ticked.iter().map(|provider| provider.project_file().to_string()).collect();
        match self.place() {
            Place::Project if keyed && ticked.contains(&Provider::Claude) => "has keys: saved to your own Claude settings, for this project only".into(),
            Place::Project if !files.is_empty() => format!("saved to {} in this project, shared in git", in_a_row(&files)),
            Place::Project => String::new(),
            _ => "saved to your own settings, not in this project".into(),
        }
    }
}
