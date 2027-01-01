//! A picker: a setting sheet you choose from. `/model`, `/mode`, `/effort`,
//! `/thinking`, `/permissions`, `/providers` and `/rewind` describe their choices once as a
//! [`Picker`]; the full screen opens it over the dimmed screen and lets the person move with
//! ↑↓ and choose with enter (see `input::picker`), and everywhere else it is printed as the
//! setting sheet it always was ([`Picker::printed`]).
//!
//! ```text
//! ━━ MODEL ────────────────────────────────────── now auto
//!
//! › type to filter
//! ────────────────────────────────────────────────────────
//!   auto               the router picks per turn       now
//!
//! CLAUDE
//! ▸ claude-opus-5-5    top · 1M       ●●●●○○○○○○   42%
//! ┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄
//! Every turn goes to claude-opus-5-5 (claude), context up to 1M.
//!
//! [↑↓] move   [enter] use   [esc] close
//! ```
//!
//! A choice says what it does as the line a person would type (`/model claude`), so choosing
//! runs exactly what typing it runs.

use kael_shared::domain::kbd::cap;
use crate::render::look::{self, Look};
use crate::render::sheet::{self, Group, Sheet, SheetRow, Tone};
use crate::render::{display_width, strip_ansi, truncate_to_width};

/// A key a choice answers to besides moving.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PickKey {
    Enter,
    Backspace,
    Tab,
    Char(char),
}

impl PickKey {
    /// How its keycap reads: `enter`, `backspace`, `tab`, `r`.
    pub fn cap(self) -> String {
        match self {
            PickKey::Enter => cap::ENTER.into(),
            PickKey::Backspace => cap::BACKSPACE.into(),
            PickKey::Tab => cap::TAB.into(),
            PickKey::Char(c) => c.to_string(),
        }
    }
}

/// What choosing does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PickAction {
    /// Run this line as if it was typed and sent (`/model claude`).
    Run(String),
    /// Put this text in the input box for the person to finish (`/permissions allow `).
    Type(String),
}

/// One choice: a row of the sheet and what its keys do.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Choice {
    /// The faint label of the run of rows it sits in (`claude`).
    pub group: Option<String>,
    /// The tab it is listed under (0 when the picker has none).
    pub tab: usize,
    pub name: String,
    /// What it does, lined up across the sheet; may carry painted pieces (a meter).
    pub about: String,
    /// Flush right.
    pub right: String,
    pub tone: Tone,
    /// The setting as it is now: the cursor starts here and the row says `now`.
    pub current: bool,
    /// Shown below the dashed rule while the cursor is on it; empty: the picker's own detail.
    pub detail: Vec<String>,
    pub actions: Vec<(PickKey, PickAction)>,
}

impl Choice {
    pub fn new(name: impl Into<String>, about: impl Into<String>, current: bool) -> Self {
        Self { name: name.into(), about: about.into(), current, ..Self::default() }
    }
    /// Enter runs `line`.
    pub fn runs(self, line: impl Into<String>) -> Self {
        self.on(PickKey::Enter, PickAction::Run(line.into()))
    }
    pub fn on(mut self, key: PickKey, action: PickAction) -> Self {
        self.actions.push((key, action));
        self
    }
    pub fn group(mut self, group: impl Into<String>) -> Self {
        self.group = Some(group.into());
        self
    }
    pub fn tab(mut self, tab: usize) -> Self {
        self.tab = tab;
        self
    }
    pub fn tone(mut self, tone: Tone) -> Self {
        self.tone = tone;
        self
    }
    pub fn right(mut self, right: impl Into<String>) -> Self {
        self.right = right.into();
        self
    }
    pub fn detail(mut self, detail: Vec<String>) -> Self {
        self.detail = detail;
        self
    }
    /// What `key` does on this choice.
    pub fn action(&self, key: PickKey) -> Option<&PickAction> {
        self.actions.iter().find(|(k, _)| *k == key).map(|(_, a)| a)
    }
    /// Whether the filter (lower case) is in its name, description or group.
    pub fn matches(&self, filter: &str) -> bool {
        if filter.is_empty() {
            return true;
        }
        let hay = format!("{} {} {}", self.name, strip_ansi(&self.about), self.group.as_deref().unwrap_or_default()).to_lowercase();
        filter.split_whitespace().all(|word| hay.contains(word))
    }
}

/// A key of the whole picker: its keycap label, and what it does when no choice says
/// otherwise. With no action it is only a hint, shown while the selected choice answers to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Binding {
    pub key: PickKey,
    pub label: String,
    /// Only on this tab.
    pub tab: Option<usize>,
    pub action: Option<PickAction>,
}

impl Binding {
    pub fn hint(key: PickKey, label: impl Into<String>) -> Self {
        Self { key, label: label.into(), tab: None, action: None }
    }
    pub fn does(key: PickKey, label: impl Into<String>, action: PickAction) -> Self {
        Self { key, label: label.into(), tab: None, action: Some(action) }
    }
    pub fn on_tab(mut self, tab: usize) -> Self {
        self.tab = Some(tab);
        self
    }
}

/// What a picker shows and offers. Owned, so it can travel from the session to the screen.
#[derive(Debug, Clone, Default)]
pub struct Picker {
    pub title: String,
    pub right: String,
    pub about: Option<String>,
    /// `Some`: a `›` filter line with this placeholder, and typing filters the rows.
    pub placeholder: Option<String>,
    /// Tab names; the count of each tab's choices follows the name. ←→ switch.
    pub tabs: Vec<String>,
    pub choices: Vec<Choice>,
    /// Shown in place of the rows when none is listed (an empty tab, nothing matches).
    pub empty: String,
    pub note: Vec<String>,
    pub blocks: Vec<String>,
    /// Below the dashed rule when the selected choice has no detail of its own.
    pub detail: Vec<String>,
    pub bindings: Vec<Binding>,
    /// What enter is called on the keys row (`use`, `rewind`).
    pub enter: String,
    /// What Esc is called (`close`, `keep`).
    pub esc: String,
    /// The digits choose the rows by number (`1-4`).
    pub numbers: bool,
    /// The keys row of the printed sheet: the commands to type.
    pub printed_keys: Vec<(String, String)>,
}

/// The choices in order, a group per run of the same label.
fn groups(rows: Vec<(Option<String>, SheetRow)>) -> Vec<Group> {
    let mut out: Vec<Group> = Vec::new();
    for (label, row) in rows {
        match out.last_mut() {
            Some(last) if last.label == label => last.rows.push(row),
            _ => out.push(Group { label, rows: vec![row] }),
        }
    }
    out
}

impl Picker {
    /// The printed setting sheet: every choice, the current one marked, the picker's detail
    /// and the commands that change it.
    pub fn printed(&self, width: usize, lk: &Look) -> String {
        let rows = self.choices.iter().map(|c| (c.group.clone(), SheetRow { name: c.name.clone(), about: c.about.clone(), right: c.right.clone(), selected: c.current, tone: c.tone })).collect();
        let keys: Vec<(&str, &str)> = self.printed_keys.iter().map(|(k, d)| (k.as_str(), d.as_str())).collect();
        let s = Sheet {
            title: &self.title,
            right: self.right.clone(),
            airy: true,
            about: self.about.clone(),
            groups: groups(rows),
            note: self.note.clone(),
            blocks: self.blocks.clone(),
            detail: self.detail.clone(),
            keys,
            ..Sheet::default()
        };
        sheet::page(&s, width, lk)
    }

    /// How many choices `tab` lists.
    pub fn tab_len(&self, tab: usize) -> usize {
        self.choices.iter().filter(|c| c.tab == tab).count()
    }
}

/// Where the person is in an open picker.
#[derive(Debug, Clone, Copy)]
pub struct PickView<'a> {
    pub filter: &'a str,
    pub tab: usize,
    /// The choices listed (indices into `choices`), in order.
    pub visible: &'a [usize],
    /// The selected one, an index into `visible`.
    pub cursor: usize,
}

/// The tab row (`Allowed 2   Folders 1`, the open one in ink) and the ink rule under it.
fn tab_rows(p: &Picker, open: usize, width: usize, lk: &Look) -> [String; 2] {
    let (mut row, mut under, mut at) = (String::new(), String::new(), 0);
    for (i, name) in p.tabs.iter().enumerate() {
        let label = format!("{name} {}", p.tab_len(i));
        if i > 0 {
            row.push_str("   ");
            at += 3;
        }
        let w = display_width(&label);
        if i == open {
            row.push_str(&lk.ink(&label));
            under = format!("{}{}", " ".repeat(at), lk.ink(&look::rule(w)));
        } else {
            row.push_str(&lk.faint(&label));
        }
        at += w;
    }
    [truncate_to_width(&row, width), truncate_to_width(&under, width)]
}

/// The keycaps the picker answers to right now.
fn hints(p: &Picker, v: &PickView) -> Vec<(String, String)> {
    let selected = v.visible.get(v.cursor).map(|&i| &p.choices[i]);
    let mut keys = Vec::new();
    if v.visible.len() > 1 {
        keys.push((cap::UP_DOWN.to_string(), "move".to_string()));
    }
    if p.tabs.len() > 1 {
        keys.push((cap::LEFT_RIGHT.to_string(), "tab".to_string()));
    }
    if p.numbers && p.placeholder.is_none() && v.visible.len() > 1 {
        keys.push((format!("1-{}", v.visible.len().min(9)), "pick".to_string()));
    }
    if selected.is_some_and(|c| c.action(PickKey::Enter).is_some()) {
        keys.push((cap::ENTER.to_string(), p.enter.clone()));
    }
    for b in p.bindings.iter().filter(|b| b.tab.is_none_or(|t| t == v.tab)) {
        if b.action.is_some() || selected.is_some_and(|c| c.action(b.key).is_some()) {
            keys.push((b.key.cap(), b.label.clone()));
        }
    }
    keys.push((cap::ESC.to_string(), p.esc.clone()));
    keys
}

/// The open picker's rows with the choices `from..to` of the visible ones listed.
fn layout(p: &Picker, v: &PickView, from: usize, to: usize, blocks: bool, width: usize, lk: &Look) -> Vec<String> {
    let selected = v.visible.get(v.cursor).copied();
    let rows = v.visible[from..to]
        .iter()
        .map(|&i| {
            let c = &p.choices[i];
            let right = if c.right.is_empty() && c.current { "now".to_string() } else { c.right.clone() };
            (c.group.clone(), SheetRow { name: c.name.clone(), about: c.about.clone(), right, selected: selected == Some(i), tone: c.tone })
        })
        .collect();
    let detail = selected.map(|i| &p.choices[i].detail).filter(|d| !d.is_empty()).unwrap_or(&p.detail).clone();
    let mut keys = hints(p, v);
    let windowed = to - from < v.visible.len();
    let at = if windowed { format!("{}-{} of {}", from + 1, to, v.visible.len()) } else { String::new() };
    let room = width.saturating_sub(if at.is_empty() { 0 } else { display_width(&at) + 2 });
    let row_w = |keys: &[(String, String)]| display_width(&look::keys(&keys.iter().map(|(k, d)| (k.as_str(), d.as_str())).collect::<Vec<_>>(), usize::MAX, lk));
    while keys.len() > 1 && row_w(&keys) > room {
        keys.remove(0);
    }
    let keys: Vec<(&str, &str)> = keys.iter().map(|(k, d)| (k.as_str(), d.as_str())).collect();
    let mut note = p.note.clone();
    if v.visible.is_empty() && !p.empty.is_empty() {
        note.insert(0, p.empty.clone());
    }
    let s = Sheet {
        title: &p.title,
        right: p.right.clone(),
        airy: true,
        filter: v.filter,
        placeholder: p.placeholder.as_deref().unwrap_or_default(),
        about: p.about.clone(),
        groups: groups(rows),
        note,
        blocks: if blocks { p.blocks.clone() } else { Vec::new() },
        detail,
        keys,
        keys_right: &at,
        ..Sheet::default()
    };
    let mut out = sheet::sheet(&s, width, lk);
    if p.tabs.len() > 1 {
        let at = out.len().min(2);
        out.splice(at..at, tab_rows(p, v.tab, width, lk));
    }
    out
}

/// The open picker as rows `width` wide and at most `max_rows` tall: when every choice does
/// not fit, the blocks go first, then the list shows the stretch around the cursor and says
/// which (`3-9 of 31`) on the keys row.
pub fn interactive(p: &Picker, v: &PickView, width: usize, max_rows: usize, lk: &Look) -> Vec<String> {
    let n = v.visible.len();
    let full = layout(p, v, 0, n, true, width, lk);
    if full.len() <= max_rows {
        return full;
    }
    let blocks = false;
    let mut size = n;
    loop {
        let from = v.cursor.saturating_sub(size / 2).min(n - size);
        let rows = layout(p, v, from, from + size, blocks, width, lk);
        if rows.len() <= max_rows || size <= 1 {
            let mut rows = rows;
            if rows.len() > max_rows {
                let keys = rows.pop();
                rows.truncate(max_rows.saturating_sub(1));
                rows.extend(keys);
            }
            return rows;
        }
        size = size.saturating_sub(rows.len() - max_rows).max(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::{ColorDepth, Style};

    fn plain() -> Look {
        Look::with(Style::off(), ColorDepth::TrueColor, look::DARK)
    }

    fn modes() -> Picker {
        Picker {
            title: "mode".into(),
            right: "/mode".into(),
            choices: vec![
                Choice::new("ask", "asks before edits", false).runs("/mode ask"),
                Choice::new("edit", "edits apply", true).runs("/mode edit"),
                Choice::new("auto", "runs everything", false).runs("/mode auto").tone(Tone::Decide),
            ],
            enter: "use".into(),
            esc: "keep".into(),
            numbers: true,
            printed_keys: vec![("/mode <name>".into(), "switch".into())],
            ..Picker::default()
        }
    }

    #[test]
    fn printed_it_is_the_setting_sheet_with_the_current_choice_marked() {
        let text = modes().printed(40, &plain());
        assert_eq!(
            text,
            "━━ MODE ────────────────────────── /mode\n\n  ask   asks before edits\n▸ edit  edits apply\n  auto  runs everything\n\n/mode <name> switch"
        );
    }

    #[test]
    fn open_the_cursor_is_marked_the_current_choice_says_now_and_the_keys_follow() {
        let p = modes();
        let visible = [0, 1, 2];
        let rows = interactive(&p, &PickView { filter: "", tab: 0, visible: &visible, cursor: 0 }, 40, 30, &plain());
        assert_eq!(
            rows,
            [
                "━━ MODE ────────────────────────── /mode",
                "",
                "▸ ask   asks before edits",
                "  edit  edits apply                  now",
                "  auto  runs everything",
                "",
                "[1-3] pick   [enter] use   [esc] keep",
            ]
        );
        let wide = interactive(&p, &PickView { filter: "", tab: 0, visible: &visible, cursor: 0 }, 60, 30, &plain());
        assert_eq!(wide.last().unwrap(), "[↑↓] move   [1-3] pick   [enter] use   [esc] keep", "the moving keys give way first");
    }

    #[test]
    fn a_filter_line_shows_what_was_typed_and_an_empty_list_says_so() {
        let p = Picker { placeholder: Some("type to filter".into()), empty: "nothing matches".into(), ..modes() };
        let rows = interactive(&p, &PickView { filter: "zzz", tab: 0, visible: &[], cursor: 0 }, 40, 30, &plain());
        assert_eq!(rows[2], "› zzz");
        assert!(rows.iter().any(|r| r.trim() == "nothing matches"), "{rows:#?}");
        assert!(!rows.last().unwrap().contains("[enter]"), "no choice, no enter: {rows:#?}");
        assert!(!rows.last().unwrap().contains("pick"), "a filtered picker has no number keys");
    }

    #[test]
    fn a_long_list_shows_the_stretch_around_the_cursor() {
        let choices = (1..=30).map(|i| Choice::new(format!("item {i}"), "", false).runs(format!("/x {i}"))).collect();
        let p = Picker { title: "long".into(), choices, enter: "use".into(), esc: "close".into(), ..Picker::default() };
        let visible: Vec<usize> = (0..30).collect();
        let rows = interactive(&p, &PickView { filter: "", tab: 0, visible: &visible, cursor: 20 }, 50, 12, &plain());
        assert!(rows.len() <= 12, "{rows:#?}");
        assert!(rows.iter().any(|r| r.starts_with("▸ item 21")), "{rows:#?}");
        assert!(rows.last().unwrap().ends_with(" of 30"), "{rows:#?}");
        assert!(rows.iter().all(|r| display_width(r) <= 50));
    }

    #[test]
    fn tabs_sit_under_the_title_with_counts_and_keys_show_only_when_they_work() {
        let p = Picker {
            title: "permissions".into(),
            tabs: vec!["Allowed".into(), "Folders".into()],
            choices: vec![
                Choice::new("Bash(ls:*)", "", false).on(PickKey::Backspace, PickAction::Run("/permissions remove Bash(ls:*)".into())),
                Choice::new("WebSearch", "", false).right("you · read only"),
                Choice::new("../other", "", false).tab(1),
            ],
            bindings: vec![Binding::hint(PickKey::Backspace, "remove").on_tab(0), Binding::does(PickKey::Char('n'), "new rule", PickAction::Type("/permissions allow ".into())).on_tab(0)],
            esc: "close".into(),
            ..Picker::default()
        };
        let visible = [0, 1];
        let rows = interactive(&p, &PickView { filter: "", tab: 0, visible: &visible, cursor: 0 }, 70, 30, &plain());
        assert_eq!(rows[2], "Allowed 2   Folders 1");
        assert_eq!(rows[3], "─────────");
        assert_eq!(rows.last().unwrap(), "[↑↓] move   [←→] tab   [backspace] remove   [n] new rule   [esc] close");
        let rows = interactive(&p, &PickView { filter: "", tab: 0, visible: &visible, cursor: 1 }, 60, 30, &plain());
        assert!(!rows.last().unwrap().contains("remove"), "a read-only rule cannot be removed: {rows:#?}");
    }

    #[test]
    fn the_filter_matches_every_word_in_name_about_or_group() {
        let c = Choice::new("claude-opus-5-5", "top · 1M", false).group("claude");
        assert!(c.matches("opus"));
        assert!(c.matches("claude top"));
        assert!(!c.matches("codex"));
        assert!(c.matches(""));
    }
}
