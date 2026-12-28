//! `/resume` on the full screen: the sessions list ([`crate::views::session_picker`]) with a
//! preview of the selected session beside it (its title, turns per provider, and the last
//! exchanges), and the marks the session library keeps: pin, tag, archive.
//!
//! ```text
//! ━━ SESSIONS ───────────── 3 of 3 · this folder ┊ Fix flaky watch test
//! › type to search                               ┊ 12 turns · codex 9 · claude 3
//!                                                ┊
//! TODAY                                          ┊ you    why does the watch test
//! ▸ Fix flaky watch test       12 turns · 09:41  ┊        flake on macOS?
//! [↑↓] move [⏎] continue [ctrl p] pin [ctrl t] tag [del] archive [esc] close
//! ```
//!
//! Typing searches; Ctrl-P pins or unpins, Ctrl-T asks for a tag (Enter saves it, Esc drops
//! it), Delete archives the session (it leaves the list; `/sessions archived` finds it). The
//! marks are applied by the command once the view closes, whatever was chosen. A chat that was
//! started in a provider's own app takes none: it is not Kael's.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use crossterm::event::{KeyCode, KeyEvent};
use kael_session::application::session_library::marks::Mark;
use kael_session::domain::saved_session::SessionEntry;
use kael_session::domain::session_meta::clean_tag;
use kael_session::domain::turn_record::TurnRecord;

use crate::input::editor::Editor;
use crate::render::look::{self, gutter, keys, Look};
use crate::render::width::pad_to_width;
use crate::render::{display_width, truncate_to_width};
use crate::views::interactive::{ctrl, field_key, typed, Drawn, Interactive, Step};
use crate::views::session_picker::{app_name, Key, Outcome, Picker};

/// Reads a saved session's turns for the preview.
pub type Previews = Box<dyn Fn(&Path) -> Vec<TurnRecord> + Send>;

/// What the view gives back: the session to continue (if any) and the marks to save.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ResumeOutcome {
    pub chosen: Option<PathBuf>,
    pub marks: Vec<(PathBuf, Mark)>,
}

/// Under this many columns the preview steps aside.
const SIDE_BY_SIDE: usize = 90;
/// The widest the preview is drawn.
const PREVIEW_MAX: usize = 48;
/// The column between the list and the preview.
const DIVIDER: &str = " ┊ ";
/// The exchanges the preview shows, newest last.
const EXCHANGES: usize = 3;

pub struct ResumeView {
    picker: Picker,
    now_ms: u64,
    previews: Previews,
    /// Turns read so far, by session.
    read: RefCell<HashMap<PathBuf, Vec<TurnRecord>>>,
    pinned: HashSet<PathBuf>,
    tags: HashMap<PathBuf, Vec<String>>,
    marks: Vec<(PathBuf, Mark)>,
    /// The tag being typed, while Ctrl-T asks for one.
    tagging: Option<Editor>,
}

impl ResumeView {
    /// `page`: how many sessions show at once ([`crate::views::session_picker::page_for`]).
    pub fn new(entries: Vec<SessionEntry>, now_ms: u64, page: usize, marks: (HashSet<PathBuf>, HashMap<PathBuf, Vec<String>>), previews: Previews) -> Self {
        let (pinned, tags) = marks;
        Self { picker: Picker::new(entries, page), now_ms, previews, read: RefCell::default(), pinned, tags, marks: Vec::new(), tagging: None }
    }

    fn selected(&self) -> Option<&SessionEntry> {
        self.picker.selected().map(|i| &self.picker.entries()[i])
    }

    /// The selected session, when it is Kael's to mark.
    fn to_mark(&self) -> Option<PathBuf> {
        self.selected().filter(|e| e.app.is_none()).map(|e| e.path.clone())
    }

    fn done(&mut self, chosen: Option<PathBuf>) -> Step<ResumeOutcome> {
        Step::Done(ResumeOutcome { chosen, marks: std::mem::take(&mut self.marks) })
    }

    fn tag_key(&mut self, k: &KeyEvent) -> Step<ResumeOutcome> {
        let Some(editor) = self.tagging.as_mut() else { return Step::Stay };
        match k.code {
            KeyCode::Esc => self.tagging = None,
            KeyCode::Char('c') if ctrl(k) => self.tagging = None,
            KeyCode::Enter => {
                let tag = clean_tag(editor.text());
                self.tagging = None;
                if let (Some(tag), Some(path)) = (tag, self.selected().map(|e| e.path.clone())) {
                    let tags = self.tags.entry(path.clone()).or_default();
                    if !tags.contains(&tag) {
                        tags.push(tag.clone());
                        self.marks.push((path, Mark::Tag(tag)));
                    }
                }
            }
            _ => {
                field_key(editor, k);
            }
        }
        Step::Stay
    }

    /// Words before a session's facts: `pinned`, `#tag`.
    fn mark_words(&self, e: &SessionEntry) -> String {
        let mut words: Vec<String> = Vec::new();
        if self.pinned.contains(&e.path) {
            words.push("pinned".into());
        }
        words.extend(self.tags.get(&e.path).into_iter().flatten().map(|t| format!("#{t}")));
        words.join(" ")
    }

    fn list(&self, width: usize, lk: &Look) -> Vec<String> {
        let mut picker_rows = self.picker.list_rows(self.now_ms, width, lk, &|e| self.mark_words(e));
        if let Some(editor) = &self.tagging {
            picker_rows[2] = truncate_to_width(&format!("{} {}", lk.decide("tag ›"), crate::render::clean(editor.text())), width);
            picker_rows[3] = lk.decide(&look::rule(width));
        } else if let Some(snippet) = self.snippet(width, lk) {
            if let Some(at) = picker_rows.iter().position(|r| crate::render::strip_ansi(r).starts_with(look::marker(true))) {
                picker_rows.insert(at + 1, snippet);
            }
        }
        picker_rows
    }

    /// `    …the first watch event can land after…`: the selected session's first message or
    /// answer holding every searched word, around the first of them, the words in amber.
    /// Only the selected session's conversation is read; `None` with no search or no hit.
    fn snippet(&self, width: usize, lk: &Look) -> Option<String> {
        let words: Vec<String> = self.picker.filter().split_whitespace().map(str::to_lowercase).collect();
        let e = self.selected()?;
        let first = words.first()?;
        let mut read = self.read.borrow_mut();
        let turns = read.entry(e.path.clone()).or_insert_with(|| (self.previews)(&e.path));
        let text = turns.iter().flat_map(|t| [one_line(&t.prompt), one_line(t.written().unwrap_or(&t.reply))]).find(|t| {
            let lower = t.to_lowercase();
            lower.len() == t.len() && words.iter().all(|w| lower.contains(w.as_str()))
        })?;
        let text = crate::render::clean(&text);
        let at = text.to_lowercase().find(first.as_str())?;
        let mut start = text[..at].char_indices().rev().filter(|(_, c)| *c == ' ').nth(3).map_or(0, |(i, _)| i + 1);
        while !text.is_char_boundary(start) {
            start -= 1;
        }
        let lead = if start > 0 { "…" } else { "" };
        let room = width.saturating_sub(SNIPPET_INDENT + 1);
        let shown = format!("{lead}{}", &text[start..]);
        let cut = truncate_to_width(&shown, room);
        let cut = if cut != shown && !cut.ends_with('…') { format!("{cut}…") } else { cut };
        let marked = crate::views::session_hits::mark_hits(&cut, &words, lk, look::Role::Secondary);
        Some(truncate_to_width(&format!("{}{marked}", " ".repeat(SNIPPET_INDENT)), width))
    }

    /// The selected session: title, turns per provider, then the last exchanges.
    fn preview(&self, width: usize, height: usize, lk: &Look) -> Vec<String> {
        let Some(e) = self.selected() else { return Vec::new() };
        let mut read = self.read.borrow_mut();
        let turns = read.entry(e.path.clone()).or_insert_with(|| (self.previews)(&e.path));
        let mut per: Vec<(String, usize)> = Vec::new();
        for t in turns.iter() {
            let p = t.provider.to_string();
            match per.iter_mut().find(|(name, _)| *name == p) {
                Some((_, n)) => *n += 1,
                None => per.push((p, 1)),
            }
        }
        let fit = |s: String| truncate_to_width(&s, width);
        let mut rows = vec![fit(lk.strong(&crate::render::clean(&e.title)))];
        let mut facts = vec![crate::render::text::plural(e.info.turns, "turn", "turns")];
        facts.extend(per.iter().map(|(p, n)| format!("{p} {n}")));
        let facts = e.app.map_or_else(|| facts.join(" · "), |app| format!("started in {}", app_name(app)));
        rows.push(fit(lk.faint(&facts)));
        let marks = self.mark_words(e);
        if !marks.is_empty() {
            rows.push(fit(lk.secondary(&marks)));
        }
        let body = width.saturating_sub(look::GUTTER).max(8);
        for t in turns.iter().rev().take(EXCHANGES).collect::<Vec<_>>().into_iter().rev() {
            rows.push(String::new());
            let asked: Vec<String> = crate::render::wrap_to_width(&one_line(t.asked()), body).into_iter().take(2).map(|l| lk.ink(&l)).collect();
            rows.extend(gutter(if t.is_call_back() { "" } else { "you" }, &asked, width, lk));
            let reply = t.written().unwrap_or(t.reply.trim());
            if !reply.is_empty() {
                rows.push(String::new());
                let said: Vec<String> = crate::render::wrap_to_width(&one_line(reply), body).into_iter().take(3).map(|l| lk.secondary(&l)).collect();
                rows.extend(gutter(&t.provider.to_string(), &said, width, lk));
            }
        }
        rows.truncate(height);
        rows
    }

    fn keys_row(&self, width: usize, lk: &Look) -> String {
        if self.tagging.is_some() {
            return keys(&[("⏎", "save tag"), ("esc", "never mind")], width, lk);
        }
        if self.selected().is_some_and(|e| e.app.is_some()) {
            return keys(&[("↑↓", "move"), ("⏎", "read"), ("esc", "close")], width, lk);
        }
        keys(&[("↑↓", "move"), ("⏎", "continue"), ("ctrl p", "pin"), ("ctrl t", "tag"), ("del", "archive"), ("esc", "close")], width, lk)
    }
}

/// How far a search snippet sits in under its session's title.
const SNIPPET_INDENT: usize = 4;

/// A message as one line, `…` where it was cut.
fn one_line(text: &str) -> String {
    let flat = crate::render::text::one_line(text);
    let words: Vec<&str> = flat.split_whitespace().collect();
    words.join(" ")
}

impl Interactive for ResumeView {
    type Out = ResumeOutcome;

    fn key(&mut self, k: &KeyEvent) -> Step<ResumeOutcome> {
        if self.tagging.is_some() {
            return self.tag_key(k);
        }
        let path = self.to_mark();
        let key = match k.code {
            KeyCode::Char('p') if ctrl(k) => {
                if let Some(path) = path {
                    let on = !self.pinned.remove(&path);
                    if on {
                        self.pinned.insert(path.clone());
                    }
                    self.marks.push((path, Mark::Pin(on)));
                }
                return Step::Stay;
            }
            KeyCode::Char('t') if ctrl(k) => {
                if path.is_some() {
                    self.tagging = Some(Editor::default());
                }
                return Step::Stay;
            }
            KeyCode::Delete => {
                if let (Some(path), Some(i)) = (path, self.picker.selected()) {
                    self.picker.remove(i);
                    self.marks.push((path, Mark::Archive(true)));
                }
                return Step::Stay;
            }
            KeyCode::Char('c') if ctrl(k) => Key::Interrupt,
            KeyCode::Up => Key::Up,
            KeyCode::Down => Key::Down,
            KeyCode::PageUp => Key::PageUp,
            KeyCode::PageDown => Key::PageDown,
            KeyCode::Enter => Key::Enter,
            KeyCode::Esc => Key::Cancel,
            KeyCode::Backspace => Key::Backspace,
            _ => match typed(k) {
                Some(c) => Key::Char(c),
                None => return Step::Stay,
            },
        };
        match self.picker.press(key) {
            Outcome::Continue => Step::Stay,
            Outcome::Chosen(i) => {
                let chosen = self.picker.entries().get(i).map(|e| e.path.clone());
                self.done(chosen)
            }
            Outcome::Cancelled => self.done(None),
        }
    }

    fn paste(&mut self, text: &str) {
        for c in text.chars().filter(|c| !c.is_control()) {
            let _ = self.key(&crate::views::interactive::plain(KeyCode::Char(c)));
        }
    }

    fn draw(&self, width: usize, height: usize, lk: &Look) -> Drawn {
        let mut rows;
        if width < SIDE_BY_SIDE {
            rows = self.list(width, lk);
            rows.push(look::dashed(width, lk));
            rows.extend(self.preview(width, 6, lk));
            rows.truncate(height.saturating_sub(2));
            rows.push(String::new());
            rows.push(self.keys_row(width, lk));
            return Drawn::rows(rows);
        }
        let pw = (width * 2 / 5).min(PREVIEW_MAX);
        let lw = width - pw - display_width(DIVIDER);
        let mut left = self.list(lw, lk);
        left.resize(height.saturating_sub(2).max(left.len()), String::new());
        left.truncate(height.saturating_sub(2));
        let right = self.preview(pw, height.saturating_sub(2), lk);
        rows = left
            .iter()
            .enumerate()
            .map(|(i, l)| truncate_to_width(format!("{}{}{}", pad_to_width(l, lw), lk.rule_ink(DIVIDER), right.get(i).cloned().unwrap_or_default()).trim_end(), width))
            .collect();
        rows.push(String::new());
        rows.push(self.keys_row(width, lk));
        Drawn::rows(rows)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::Style;
    use crate::views::interactive::{plain, press_all};
    use crossterm::event::KeyModifiers;
    use kael_backend::ProviderId;
    use kael_session::domain::saved_session::SessionInfo;

    const NOW: u64 = 10 * 86_400_000;

    fn lk() -> Look {
        Look::with(Style::off(), crate::render::ColorDepth::TrueColor, crate::render::look::DARK)
    }

    fn entry(title: &str, turns: usize) -> SessionEntry {
        SessionEntry { path: PathBuf::from(format!("{title}.db")), info: SessionInfo { turns, last_used_ms: NOW - 60_000, providers: vec![ProviderId::Codex], current: None }, title: title.into(), app: None }
    }

    fn turn(prompt: &str, reply: &str) -> TurnRecord {
        TurnRecord { prompt: prompt.into(), provider: ProviderId::Codex, model: "gpt".into(), reply: reply.into(), tools: vec![], ok: true, shown: Default::default() }
    }

    fn view() -> ResumeView {
        let previews: Previews = Box::new(|p: &Path| if p == Path::new("watch test.db") { vec![turn("why does the watch test flake?", "FSEvents batches changes."), turn("yes, do 1", "waits with a timeout now")] } else { vec![] });
        ResumeView::new(vec![entry("watch test", 2), entry("debounce", 7)], NOW, 10, (HashSet::new(), HashMap::new()), previews)
    }

    fn ctrl_key(c: char) -> KeyEvent {
        KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL)
    }

    #[test]
    fn the_list_has_a_preview_of_the_selected_session() {
        let rows = view().draw(110, 24, &lk()).rows;
        assert_eq!(rows.len(), 24);
        assert!(rows[0].starts_with("━━ SESSIONS ─") && rows[0].ends_with("┊ watch test"), "{rows:#?}");
        assert!(rows[1].ends_with("┊ 2 turns · codex 2"), "{rows:#?}");
        assert!(rows.iter().any(|r| r.ends_with("┊ you    why does the watch test flake?")), "{rows:#?}");
        assert!(rows.iter().any(|r| r.ends_with("┊ codex  waits with a timeout now")), "{rows:#?}");
        assert!(rows[23].starts_with("[↑↓] move   [⏎] continue   [ctrl p] pin   [ctrl t] tag   [del] archive   [esc] close"), "{rows:#?}");
        assert!(rows.iter().all(|r| display_width(r) <= 110));
        let narrow = view().draw(70, 30, &lk()).rows;
        assert!(narrow.iter().any(|r| r.starts_with("┄┄┄")) && narrow.iter().all(|r| display_width(r) <= 70), "{narrow:#?}");
    }

    #[test]
    fn a_stopped_answer_is_shown_without_the_note_for_the_models() {
        let reply = format!("Half of it\n{}", kael_session::domain::turn_record::INTERRUPTED_NOTE);
        let previews: Previews = Box::new(move |_: &Path| vec![TurnRecord { ok: false, ..turn("go", &reply) }]);
        let mut v = ResumeView::new(vec![entry("half", 1)], NOW, 10, (HashSet::new(), HashMap::new()), previews);
        for typed in ["", "half"] {
            press_all(&mut v, &typed.chars().map(|c| plain(KeyCode::Char(c))).collect::<Vec<_>>());
            let rows = v.draw(200, 30, &lk()).rows.join("\n");
            assert!(rows.contains("Half of it") && !rows.contains("interrupted"), "{rows}");
        }
    }

    #[test]
    fn a_search_shows_where_the_selected_sessions_conversation_says_it() {
        let typed = |words: &str| {
            let mut v = view();
            let keys: Vec<KeyEvent> = words.chars().map(|c| plain(KeyCode::Char(c))).collect();
            press_all(&mut v, &keys);
            v.draw(120, 30, &lk()).rows
        };
        let rows = typed("watch");
        let at = rows.iter().position(|r| r.starts_with("▸ watch test")).expect("the selected session");
        assert!(rows[at + 1].starts_with("    why does the watch test flake?"), "{rows:#?}");
        let rows = typed("debounce");
        let at = rows.iter().position(|r| r.starts_with("▸ debounce")).expect("the selected session");
        assert!(rows[at + 1].split('┊').next().unwrap_or_default().trim().is_empty(), "nothing in its conversation says it: {rows:#?}");
    }

    #[test]
    fn enter_continues_the_selected_session_and_esc_keeps_this_one() {
        let mut v = view();
        assert_eq!(press_all(&mut v, &[plain(KeyCode::Down), plain(KeyCode::Enter)]), Some(ResumeOutcome { chosen: Some("debounce.db".into()), marks: vec![] }));
        assert_eq!(press_all(&mut view(), &[plain(KeyCode::Esc)]), Some(ResumeOutcome::default()));
    }

    #[test]
    fn pin_tag_and_archive_are_shown_at_once_and_given_back() {
        let mut v = view();
        v.key(&ctrl_key('p'));
        assert!(v.draw(110, 24, &lk()).rows.iter().any(|r| r.contains("pinned · 2 turns")));
        v.key(&ctrl_key('t'));
        assert!(v.draw(110, 24, &lk()).rows[23].starts_with("[⏎] save tag"));
        for c in "#Flaky".chars() {
            v.key(&plain(KeyCode::Char(c)));
        }
        assert!(v.draw(110, 24, &lk()).rows[2].starts_with("tag › #Flaky"));
        v.key(&plain(KeyCode::Enter));
        v.key(&plain(KeyCode::Down));
        v.key(&plain(KeyCode::Delete));
        assert!(!v.draw(110, 24, &lk()).rows.iter().any(|r| r.contains("debounce")), "archived sessions leave the list");
        let out = press_all(&mut v, &[plain(KeyCode::Esc)]).unwrap();
        assert_eq!(out.chosen, None);
        assert_eq!(
            out.marks,
            vec![("watch test.db".into(), Mark::Pin(true)), ("watch test.db".into(), Mark::Tag("flaky".into())), ("debounce.db".into(), Mark::Archive(true))]
        );
    }
    #[test]
    fn a_chat_from_an_app_is_offered_to_read_and_takes_no_marks() {
        let theirs = SessionEntry { app: Some(ProviderId::Codex), ..entry("typed in codex", 0) };
        let mut v = ResumeView::new(vec![theirs, entry("debounce", 7)], NOW, 10, (HashSet::new(), HashMap::new()), Box::new(|_: &Path| vec![turn("typed in codex", "done")]));
        let rows = v.draw(110, 24, &lk()).rows;
        assert!(rows[1].ends_with("┊ started in Codex"), "{rows:#?}");
        assert!(rows[23].starts_with("[↑↓] move   [⏎] read   [esc] close"), "{rows:#?}");
        v.key(&ctrl_key('p'));
        v.key(&ctrl_key('t'));
        v.key(&plain(KeyCode::Delete));
        assert_eq!(press_all(&mut v, &[plain(KeyCode::Enter)]), Some(ResumeOutcome { chosen: Some("typed in codex.db".into()), marks: vec![] }));
    }
}
