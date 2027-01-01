//! The `/resume` list, like Claude Code's: the saved sessions of the folder, newest first,
//! each with what was first asked and when it was last used. Arrow keys move, Enter takes
//! the one under the cursor, Esc leaves, and typing narrows the list.
//!
//! The state, the key decoding and the drawing are plain functions of their input so they
//! are tested; only [`run`] touches the terminal.

use kael_shared::domain::kbd::cap;
use kael_session::domain::saved_session::SessionEntry;
use kael_session::infrastructure::session_import::Source;
use kael_shared::ProviderId;
use crate::input::list_cursor::FilteredCursor;
use crate::render::look::{caps, input_line, keys, marker, menu_top, Look, Role};
use crate::render::{display_width, truncate_to_width, Style};
use crate::views::session_hits::mark_hits;
use crate::views::status_facts::startup::human_ago;

/// A key the list understands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Up,
    Down,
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

/// What a key did to the list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Outcome {
    Continue,
    /// The session at this index of the entries was chosen.
    Chosen(usize),
    Cancelled,
}

/// The keys in one read from the terminal: an escape sequence arrives whole, typed or
/// pasted text arrives as many characters.
pub fn decode(bytes: &[u8]) -> Vec<Key> {
    match bytes {
        [] => vec![],
        [0x1b] => vec![Key::Cancel],
        [0x1b, b'[' | b'O', b'A'] => vec![Key::Up],
        [0x1b, b'[' | b'O', b'B'] => vec![Key::Down],
        [0x1b, b'[', b'5', b'~'] => vec![Key::PageUp],
        [0x1b, b'[', b'6', b'~'] => vec![Key::PageDown],
        [0x1b, ..] => vec![],
        _ => String::from_utf8_lossy(bytes).chars().filter_map(key_for_char).collect(),
    }
}

fn key_for_char(c: char) -> Option<Key> {
    match c {
        '\r' | '\n' => Some(Key::Enter),
        '\u{7f}' | '\u{8}' => Some(Key::Backspace),
        '\u{3}' => Some(Key::Interrupt),
        '\u{4}' => Some(Key::Cancel),
        '\u{10}' => Some(Key::Up),
        '\u{e}' => Some(Key::Down),
        c if c.is_control() => None,
        c => Some(Key::Char(c)),
    }
}

/// The list and where the cursor is.
pub struct Picker {
    entries: Vec<SessionEntry>,
    /// The search and the cursor, as a position among the entries the filter lets through.
    list: FilteredCursor,
    page: usize,
}

impl Picker {
    /// `page`: how many sessions are shown at once.
    pub fn new(entries: Vec<SessionEntry>, page: usize) -> Self {
        Self { entries, list: FilteredCursor::default(), page: page.max(1) }
    }

    pub fn filter(&self) -> &str {
        &self.list.filter
    }

    pub fn entries(&self) -> &[SessionEntry] {
        &self.entries
    }

    /// How many sessions show at once (the full screen sets it from the room it has).
    pub fn set_page(&mut self, page: usize) {
        self.page = page.max(1);
    }

    /// The index into the entries of the session under the cursor.
    pub fn selected(&self) -> Option<usize> {
        self.visible().get(self.list.selected()).copied()
    }

    /// Take a session out of the list (archived); the cursor stays where it was.
    pub fn remove(&mut self, index: usize) {
        if index < self.entries.len() {
            self.entries.remove(index);
            let len = self.visible().len();
            self.list.cursor.keep(len, self.page);
        }
    }

    /// Indexes into the entries of those that match what was typed, in list order.
    pub fn visible(&self) -> Vec<usize> {
        (0..self.entries.len()).filter(|&i| matches(&self.entries[i], &self.list.filter)).collect()
    }

    pub fn press(&mut self, key: Key) -> Outcome {
        let shown = self.visible();
        let (len, page) = (shown.len(), self.page as isize);
        match key {
            Key::Up => self.list.cursor.step(-1, len),
            Key::Down => self.list.cursor.step(1, len),
            Key::PageUp => self.list.cursor.step(-page, len),
            Key::PageDown => self.list.cursor.step(page, len),
            Key::Enter => {
                if let Some(&i) = shown.get(self.list.selected()) {
                    return Outcome::Chosen(i);
                }
            }
            Key::Cancel | Key::Interrupt => return Outcome::Cancelled,
            Key::Backspace => {
                self.list.pop();
            }
            Key::Char(c) => self.list.push(c),
        }
        let len = self.visible().len();
        self.list.cursor.keep(len, self.page);
        Outcome::Continue
    }

    /// The lines to draw: the bright top rule with the count, the `›` search line, the page
    /// of sessions under faint date groups (one row each), and the keycaps.
    pub fn render(&self, now_ms: u64, width: usize, style: Style) -> Vec<String> {
        let mut out = self.list_rows(now_ms, width, &Look::new(style), &|_| String::new());
        out.push(String::new());
        let theirs = self.selected().is_some_and(|i| self.entries()[i].app.is_some());
        out.push(keys(&[(cap::UP_DOWN, "move"), (cap::ENTER, if theirs { "read" } else { "continue" }), (cap::ESC, "close")], width.max(20), &Look::new(style)));
        out
    }

    /// The list without its keys: the rule, the search line and the page of sessions;
    /// `mark` puts a word before a session's facts (`pinned`).
    pub fn list_rows(&self, now_ms: u64, width: usize, lk: &Look, mark: &dyn Fn(&SessionEntry) -> String) -> Vec<String> {
        let lk = *lk;
        let width = width.max(20);
        let shown = self.visible();
        let words: Vec<String> = self.list.filter.split_whitespace().map(str::to_string).collect();
        let count = format!("{} of {} · this folder", shown.len(), self.entries.len());
        let mut out = vec![menu_top("sessions", &count, width, &lk), String::new()];
        out.extend(input_line("›", &clean(&self.list.filter), "type to search", width, true, &lk));
        out.push(String::new());
        if shown.is_empty() {
            out.push(lk.faint("No session matches."));
        }
        let mut group = None;
        let page = self.list.cursor.window(shown.len(), self.page);
        for (pos, &i) in shown.iter().enumerate().skip(page.start).take(page.len()) {
            let e = &self.entries[i];
            let ago = now_ms.saturating_sub(e.info.last_used_ms);
            let g = date_group(ago);
            if group != Some(g) {
                if group.is_some() {
                    out.push(String::new());
                }
                out.push(lk.faint(&caps(g)));
                group = Some(g);
            }
            let last = e.info.current.as_ref().map_or(String::new(), |(p, m)| format!(" · {p} {m}"));
            let pin = mark(e);
            let pin = if pin.is_empty() { pin } else { format!("{pin} · ") };
            let facts = format!("{pin}{}{last} · {}", size_or_app(e), human_ago(ago));
            out.push(session_row(pos == self.list.selected(), &clean(&e.title), &facts, &words, width, &lk));
        }
        if shown.len() > self.page {
            out.push(lk.faint(&format!("  {}-{} of {}", page.start + 1, page.end, shown.len())));
        }
        out
    }
}

/// The app that `provider`'s own chats are started in.
pub(super) fn app_name(provider: ProviderId) -> &'static str {
    Source::of(provider).map_or("its own app", Source::label)
}

/// `12 turns`, or `from Codex` for a chat that was started there and is only read.
fn size_or_app(e: &SessionEntry) -> String {
    e.app.map_or_else(|| crate::render::text::plural(e.info.turns, "turn", "turns"), |app| format!("from {}", app_name(app)))
}

/// The date group a session last used `ago_ms` ago falls in, by whole days.
fn date_group(ago_ms: u64) -> &'static str {
    match ago_ms / 86_400_000 {
        0 => "today",
        1 => "yesterday",
        2..=7 => "previous 7 days",
        8..=30 => "previous 30 days",
        _ => "older",
    }
}

/// One session: `▸ title` (ink when selected, secondary otherwise, what was typed in amber)
/// and its faint facts flush right; the facts are left off when the row is too narrow.
fn session_row(selected: bool, title: &str, facts: &str, words: &[String], width: usize, lk: &Look) -> String {
    let body = width.saturating_sub(2);
    let room = body.saturating_sub(display_width(facts) + 2);
    let (title, facts) = if room < 12 { (truncate_to_width(title, body), "") } else { (truncate_to_width(title, room), facts) };
    let pad = body.saturating_sub(display_width(&title) + display_width(facts));
    let (mark, base) = if selected { (lk.ink(marker(true)), Role::Ink) } else { (marker(false).to_string(), Role::Secondary) };
    let facts = if facts.is_empty() { String::new() } else { format!("{}{}", " ".repeat(pad), lk.faint(facts)) };
    truncate_to_width(&format!("{mark}{}{facts}", mark_hits(&title, words, lk, base)), width)
}

/// A line of text with nothing in it that could move the cursor.
fn clean(s: &str) -> String {
    s.chars().filter(|c| !c.is_control()).collect()
}

/// Does the session match what was typed: every word of it, in any case, is somewhere in
/// the first message, the providers and models it ran on or the app it was started in.
pub fn matches(e: &SessionEntry, filter: &str) -> bool {
    let mut hay = e.title.to_lowercase();
    if let Some(app) = e.app {
        hay.push_str(&format!(" from {}", app_name(app)).to_lowercase());
    }
    for p in &e.info.providers {
        hay.push(' ');
        hay.push_str(&p.to_string().to_lowercase());
    }
    if let Some((p, m)) = &e.info.current {
        hay.push_str(&format!(" {p} {m}").to_lowercase());
    }
    filter.split_whitespace().all(|w| hay.contains(&w.to_lowercase()))
}

/// How many sessions fit at once on a screen of `rows` rows (one row each, eight for the
/// title, search, counter and keys, and nine for up to five date groups), at most ten.
pub fn page_for(rows: Option<usize>) -> usize {
    rows.map_or(8, |r| r.saturating_sub(17).clamp(1, 10))
}

/// Show the list and wait for a choice: the index of the chosen entry, or `None` when the
/// person left. Without a terminal to read keys from there is nobody to choose: `None`.
pub fn run(entries: Vec<SessionEntry>, now_ms: u64, style: Style, rows: Option<usize>, width: usize) -> Option<usize> {
    use super::raw_keys::{Block, RawKeys, Read};

    let keys = RawKeys::enter()?;
    let mut picker = Picker::new(entries, page_for(rows));
    let mut block = Block::default();
    block.draw(&picker.render(now_ms, width, style));
    let chosen = 'keys: loop {
        let bytes = match keys.read(None) {
            Read::Bytes(bytes) => bytes,
            Read::Timeout => continue,
            Read::Closed => break None,
        };
        for key in decode(&bytes) {
            match picker.press(key) {
                Outcome::Continue => {}
                Outcome::Chosen(i) => break 'keys Some(i),
                Outcome::Cancelled => break 'keys None,
            }
        }
        block.draw(&picker.render(now_ms, width, style));
    };
    block.clear();
    chosen
}

/// The list as plain lines, numbered, for a terminal that cannot take keys: `/resume 2`
/// then picks one, by its number in the whole list. A faint number, the title, and its faint facts flush right.
pub fn numbered<'a>(entries: impl Iterator<Item = (usize, &'a SessionEntry)>, now_ms: u64, width: usize, style: Style) -> Vec<String> {
    let lk = Look::new(style);
    entries
        .map(|(n, e)| {
            let facts = format!("{} · {}", size_or_app(e), human_ago(now_ms.saturating_sub(e.info.last_used_ms)));
            let head = format!("{n:>3}  ");
            let body = width.saturating_sub(display_width(&head));
            let room = body.saturating_sub(display_width(&facts) + 2);
            let (title, facts) = if room < 12 { (truncate_to_width(&clean(&e.title), body), String::new()) } else { (truncate_to_width(&clean(&e.title), room), facts) };
            let pad = body.saturating_sub(display_width(&title) + display_width(&facts));
            let facts = if facts.is_empty() { String::new() } else { format!("{}{}", " ".repeat(pad), lk.faint(&facts)) };
            format!("{}{}{facts}", lk.faint(&head), lk.secondary(&title))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use kael_backend::ProviderId;
    use kael_session::domain::saved_session::SessionInfo;
    use std::path::PathBuf;

    const NOW: u64 = 10 * 86_400_000;

    fn entry(title: &str, turns: usize, ago_min: u64) -> SessionEntry {
        SessionEntry {
            path: PathBuf::from(format!("{title}.json")),
            info: SessionInfo {
                turns,
                last_used_ms: NOW - ago_min * 60_000,
                providers: vec![ProviderId::Claude],
                current: Some((ProviderId::Claude, "sonnet".into())),
            },
            title: title.into(),
            app: None,
        }
    }

    fn three() -> Vec<SessionEntry> {
        vec![entry("fix the parser", 4, 5), entry("add a settings page", 1, 120), entry("rename the crate", 9, 3000)]
    }

    #[test]
    fn escape_sequences_and_text_decode_to_keys() {
        assert_eq!(decode(b"\x1b[A"), vec![Key::Up]);
        assert_eq!(decode(b"\x1bOB"), vec![Key::Down]);
        assert_eq!(decode(b"\x1b"), vec![Key::Cancel]);
        assert_eq!(decode(b"\x1b[C"), vec![]);
        assert_eq!(decode(b"\r"), vec![Key::Enter]);
        assert_eq!(decode(b"\x7f"), vec![Key::Backspace]);
        assert_eq!(decode(b"\x03"), vec![Key::Interrupt]);
        assert_eq!(decode("aé".as_bytes()), vec![Key::Char('a'), Key::Char('é')]);
        assert_eq!(decode(b"\t"), vec![]);
    }

    #[test]
    fn the_cursor_moves_and_stops_at_the_ends() {
        let mut p = Picker::new(three(), 5);
        assert_eq!(p.press(Key::Up), Outcome::Continue);
        assert_eq!(p.press(Key::Down), Outcome::Continue);
        assert_eq!(p.press(Key::Down), Outcome::Continue);
        assert_eq!(p.press(Key::Down), Outcome::Continue);
        assert_eq!(p.press(Key::Enter), Outcome::Chosen(2));
    }

    #[test]
    fn enter_takes_the_first_session_by_default_and_esc_leaves() {
        assert_eq!(Picker::new(three(), 5).press(Key::Enter), Outcome::Chosen(0));
        assert_eq!(Picker::new(three(), 5).press(Key::Cancel), Outcome::Cancelled);
        assert_eq!(Picker::new(three(), 5).press(Key::Interrupt), Outcome::Cancelled);
    }

    #[test]
    fn typing_narrows_the_list_and_enter_takes_the_match() {
        let mut p = Picker::new(three(), 5);
        for c in "SETT".chars() {
            p.press(Key::Char(c));
        }
        assert_eq!(p.visible(), vec![1]);
        assert_eq!(p.press(Key::Enter), Outcome::Chosen(1));
    }

    #[test]
    fn backspace_widens_it_again_and_nothing_matching_takes_nothing() {
        let mut p = Picker::new(three(), 5);
        p.press(Key::Char('z'));
        assert!(p.visible().is_empty());
        assert_eq!(p.press(Key::Enter), Outcome::Continue);
        p.press(Key::Backspace);
        assert_eq!(p.visible().len(), 3);
    }

    #[test]
    fn every_word_must_match_and_the_provider_counts() {
        let e = entry("fix the parser", 4, 5);
        assert!(matches(&e, "parser fix"));
        assert!(!matches(&e, "parser nope"));
        assert!(matches(&e, "claude"));
        assert!(matches(&e, ""));
    }

    #[test]
    fn a_chat_from_an_app_names_the_app_and_is_found_by_it() {
        let e = SessionEntry { app: Some(ProviderId::Gemini), ..entry("fix the parser", 0, 5) };
        assert!(matches(&e, "antigravity parser") && !matches(&entry("fix the parser", 4, 5), "from antigravity"));
        let rows = numbered((1..).zip(&[e.clone(), entry("add tests", 4, 5)]), NOW, 80, Style::off());
        assert!(rows[0].contains("from Antigravity · ") && !rows[0].contains("turn"), "{rows:#?}");
        assert!(rows[1].contains("4 turns · "), "{rows:#?}");
    }

    #[test]
    fn the_page_follows_the_cursor() {
        let entries: Vec<_> = (0..6).map(|i| entry(&format!("task {i}"), 1, i)).collect();
        let mut p = Picker::new(entries, 2);
        for _ in 0..3 {
            p.press(Key::Down);
        }
        let text = p.render(NOW, 60, Style::off()).join("\n");
        assert!(text.contains("▸ task 3"), "{text}");
        assert!(!text.contains("task 0"), "{text}");
        assert!(text.contains("3-4 of 6"), "{text}");
        p.press(Key::PageUp);
        let text = p.render(NOW, 60, Style::off()).join("\n");
        assert!(text.contains("▸ task 1"), "{text}");
    }

    #[test]
    fn the_list_shows_what_was_asked_and_when() {
        let lines = Picker::new(three(), 5).render(NOW, 70, Style::off());
        let text = lines.join("\n");
        assert!(lines[0].starts_with("━━ SESSIONS ─") && lines[0].ends_with(" 3 of 3 · this folder"), "{text}");
        assert_eq!(lines[2], "› type to search");
        assert_eq!(lines[3], "─".repeat(70));
        assert_eq!(lines[5], "TODAY");
        assert!(lines[6].starts_with("▸ fix the parser ") && lines[6].ends_with("4 turns · claude sonnet · 5m ago"), "{text}");
        assert!(lines[7].starts_with("  add a settings page ") && lines[7].ends_with("1 turn · claude sonnet · 2h ago"), "{text}");
        assert_eq!(lines[9], "PREVIOUS 7 DAYS");
        assert!(lines[10].ends_with("2d ago"), "{text}");
        assert_eq!(lines.last().unwrap(), "[↑↓] move   [enter] continue   [esc] close");
        assert!(lines.iter().all(|l| display_width(l) <= 70), "{text}");
    }

    #[test]
    fn the_count_follows_the_search_and_the_hit_is_amber() {
        let mut p = Picker::new(three(), 5);
        for c in "parser".chars() {
            p.press(Key::Char(c));
        }
        let plain = p.render(NOW, 60, Style::off());
        assert!(plain[0].ends_with(" 1 of 3 · this folder"), "{plain:?}");
        assert_eq!(plain[2], "› parser");
        let lit = p.render(NOW, 60, Style::on()).join("\n");
        assert!(lit.contains("parser") && !lit.contains("fix the parser"), "the hit is painted apart: {lit:?}");
    }

    #[test]
    fn the_sessions_fall_into_date_groups() {
        assert_eq!(date_group(0), "today");
        assert_eq!(date_group(30 * 3_600_000), "yesterday");
        assert_eq!(date_group(3 * 86_400_000), "previous 7 days");
        assert_eq!(date_group(20 * 86_400_000), "previous 30 days");
        assert_eq!(date_group(90 * 86_400_000), "older");
    }

    #[test]
    fn a_narrow_row_keeps_the_title_and_drops_the_facts() {
        let lines = Picker::new(three(), 5).render(NOW, 24, Style::off());
        assert_eq!(lines[6], "▸ fix the parser");
        assert!(lines.iter().all(|l| display_width(l) <= 24), "{lines:?}");
    }

    #[test]
    fn a_title_cannot_move_the_cursor_or_overflow() {
        let long = format!("go\x1b[2J{}", "x".repeat(200));
        let lines = Picker::new(vec![entry(&long, 1, 1)], 5).render(NOW, 40, Style::off());
        assert!(lines.iter().all(|l| !l.contains('\x1b') && display_width(l) <= 40), "{lines:?}");
    }

    #[test]
    fn the_page_fits_the_screen() {
        assert_eq!(page_for(Some(24)), 7);
        assert_eq!(page_for(Some(10)), 1);
        assert_eq!(page_for(Some(200)), 10);
        assert_eq!(page_for(None), 8);
    }

    #[test]
    fn the_plain_list_is_numbered() {
        let lines = numbered((1..).zip(&three()), NOW, 60, Style::off());
        assert!(lines[0].starts_with("  1  fix the parser ") && lines[0].ends_with(" 4 turns · 5m ago"), "{lines:?}");
        assert!(lines[2].starts_with("  3  rename the crate ") && lines[2].ends_with(" 9 turns · 2d ago"), "{lines:?}");
        assert!(lines.iter().all(|l| display_width(l) == 60), "{lines:?}");
    }
}
