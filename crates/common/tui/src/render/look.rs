//! The jev look: Flashboard's palette and the handful of shapes every screen is built from.
//!
//! The rules (see `docs/design/terminal.md`):
//! - Ink is the only accent. Nothing is filled: a selected row gets `▸` and full ink, the rest
//!   stay secondary. Rust (`alert`) means stopped or failed, amber (`decide`) means the person
//!   decides, green (`added`) marks added lines. Nothing else is coloured.
//! - Structure is drawn with rules: the header is threaded with them, section titles are spaced
//!   capitals set into a rule, a menu opens under one bright rule with its title set in it.
//! - Speakers sit in a left column (`you`, `opus`, `w1`), not behind a bar.
//! - Keys show as keycaps; meters are dots.
//!
//! Every painter is plain text when colour is off, and every state also has a glyph or a word,
//! so nothing depends on colour alone. Truecolor gets the exact palette, 256-colour the nearest
//! shades, 16-colour falls back to dim, bold, red, yellow, green and reverse video.

use crate::render::ansi::RESET;
use crate::render::style::{hue_code, GREEN_ON_LIGHT, YELLOW_ON_LIGHT};
use crate::render::{display_width, light_background, truncate_to_width, ColorDepth, Rgb, Style};

/// One theme's colours.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Palette {
    pub bg: Rgb,
    pub panel: Rgb,
    pub raised: Rgb,
    pub ink: Rgb,
    pub secondary: Rgb,
    pub faint: Rgb,
    pub empty: Rgb,
    pub rule: Rgb,
    pub alert: Rgb,
    pub decide: Rgb,
    pub added: Rgb,
    pub del_bg: Rgb,
    pub add_bg: Rgb,
}

pub const DARK: Palette = Palette {
    bg: Rgb(0x15, 0x15, 0x17),
    panel: Rgb(0x1D, 0x1D, 0x20),
    raised: Rgb(0x26, 0x25, 0x29),
    ink: Rgb(0xF2, 0xEF, 0xE8),
    secondary: Rgb(0xB3, 0xAC, 0xA0),
    faint: Rgb(0x8A, 0x84, 0x78),
    empty: Rgb(0x4A, 0x48, 0x44),
    rule: Rgb(0x34, 0x33, 0x2F),
    alert: Rgb(0xEF, 0x7D, 0x61),
    decide: Rgb(0xE2, 0xAE, 0x4C),
    added: Rgb(0x9C, 0xCB, 0x8A),
    del_bg: Rgb(0x33, 0x20, 0x1B),
    add_bg: Rgb(0x1F, 0x2A, 0x1C),
};

pub const LIGHT: Palette = Palette {
    bg: Rgb(0xFA, 0xF8, 0xF4),
    panel: Rgb(0xEF, 0xEB, 0xE3),
    raised: Rgb(0xE6, 0xE1, 0xD6),
    ink: Rgb(0x1E, 0x1E, 0x22),
    secondary: Rgb(0x55, 0x50, 0x4A),
    faint: Rgb(0x6E, 0x68, 0x5D),
    empty: Rgb(0xCF, 0xC9, 0xBC),
    rule: Rgb(0xDD, 0xD7, 0xCB),
    alert: Rgb(0xA8, 0x33, 0x1A),
    decide: Rgb(0x8A, 0x5A, 0x00),
    added: Rgb(0x2F, 0x6B, 0x27),
    del_bg: Rgb(0xF6, 0xDD, 0xD5),
    add_bg: Rgb(0xDD, 0xEB, 0xD6),
};

/// The palette for the terminal's background.
pub fn palette() -> Palette {
    #[cfg(test)]
    if let Some(p) = crate::render::look_tests::test_look::palette() {
        return p;
    }
    if light_background() {
        LIGHT
    } else {
        DARK
    }
}

/// The colour roles. Each maps to a palette entry and to a 16-colour fallback.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Ink,
    Secondary,
    Faint,
    Empty,
    Rule,
    Alert,
    Decide,
    Added,
}

/// Paints in the jev palette. Cheap to copy; build one per frame.
#[derive(Debug, Clone, Copy)]
pub struct Look {
    pub style: Style,
    pub depth: ColorDepth,
    pub palette: Palette,
}

impl Look {
    /// The look for this process: the colour depth read from the environment once, and the
    /// palette for the background resolved at startup. Nothing here reads the environment.
    pub fn new(style: Style) -> Self {
        Self::with(style, ColorDepth::detect(), palette())
    }

    /// A fixed depth and palette, whatever the environment says (tests, previews).
    pub fn with(style: Style, depth: ColorDepth, palette: Palette) -> Self {
        Self { style, depth, palette }
    }

    fn light(&self) -> bool {
        self.palette == LIGHT
    }

    fn rgb(&self, role: Role) -> Rgb {
        let p = &self.palette;
        match role {
            Role::Ink => p.ink,
            Role::Secondary => p.secondary,
            Role::Faint => p.faint,
            Role::Empty => p.empty,
            Role::Rule => p.rule,
            Role::Alert => p.alert,
            Role::Decide => p.decide,
            Role::Added => p.added,
        }
    }

    /// The SGR for a role. 16-colour terminals get the person's own palette: ink is the
    /// default foreground, secondary and faint are dim, empty and rule are dim, alert red,
    /// decide yellow, added green. On a light background yellow and green are too pale to
    /// read, so decide and added take the darker shades [`hue_code`] picks there.
    fn push_code(&self, role: Role, out: &mut String) {
        if self.depth == ColorDepth::Ansi16 {
            match role {
                Role::Ink => out.push_str("39"),
                Role::Secondary | Role::Faint | Role::Empty | Role::Rule => out.push('2'),
                Role::Alert => out.push_str("31"),
                Role::Decide => out.push_str(&hue_code("33", YELLOW_ON_LIGHT, self.light())),
                Role::Added => out.push_str(&hue_code("32", GREEN_ON_LIGHT, self.light())),
            }
            return;
        }
        self.rgb(role).push_sgr(self.depth, out);
    }

    /// The background SGR parameters for `c`; nothing on 16 colours.
    fn push_bg_code(&self, c: Rgb, out: &mut String) -> bool {
        if self.depth == ColorDepth::Ansi16 {
            return false;
        }
        let at = out.len();
        c.push_sgr(self.depth, out);
        out.replace_range(at..at + 1, "4");
        true
    }

    pub fn paint(&self, role: Role, s: &str) -> String {
        if !self.style.enabled || s.is_empty() {
            return s.to_string();
        }
        let mut out = String::with_capacity(s.len() + 24);
        out.push_str("\x1b[");
        self.push_code(role, &mut out);
        out.push('m');
        let open = out.len();
        enclose(out, open, s, "")
    }

    pub fn ink(&self, s: &str) -> String {
        self.paint(Role::Ink, s)
    }
    pub fn secondary(&self, s: &str) -> String {
        self.paint(Role::Secondary, s)
    }
    pub fn faint(&self, s: &str) -> String {
        self.paint(Role::Faint, s)
    }
    pub fn empty(&self, s: &str) -> String {
        self.paint(Role::Empty, s)
    }
    pub fn rule_ink(&self, s: &str) -> String {
        self.paint(Role::Rule, s)
    }
    pub fn alert(&self, s: &str) -> String {
        self.paint(Role::Alert, s)
    }
    pub fn decide(&self, s: &str) -> String {
        self.paint(Role::Decide, s)
    }
    pub fn added(&self, s: &str) -> String {
        self.paint(Role::Added, s)
    }
    /// Ink and bold: titles and the selected row.
    pub fn strong(&self, s: &str) -> String {
        if !self.style.enabled || s.is_empty() {
            return s.to_string();
        }
        format!("\x1b[1m{}", self.ink(s))
    }

    /// Alert and bold: a failure that must be read (`✗ exit 101 · 2.3s`).
    pub fn strong_alert(&self, s: &str) -> String {
        if !self.style.enabled || s.is_empty() {
            return s.to_string();
        }
        format!("\x1b[1m{}", self.alert(s))
    }

    /// A file path or a link: ink, italic and underlined, so it reads as something to open
    /// without a colour of its own. Plain with colour off.
    pub fn link(&self, s: &str) -> String {
        if !self.style.enabled || s.is_empty() {
            return s.to_string();
        }
        let mut out = String::with_capacity(s.len() + 32);
        out.push_str("\x1b[3;4;");
        self.push_code(Role::Ink, &mut out);
        out.push('m');
        let open = out.len();
        enclose(out, open, s, "")
    }

    /// A row on a band of `bg` across `width` columns: the row (already painted) is cut to
    /// the width and padded with spaces, so the tint runs the whole row. Where there is no
    /// background to paint (colour off, 16 colours) it is the row as it is, trailing spaces
    /// trimmed.
    pub fn band(&self, row: &str, width: usize, bg: Rgb) -> String {
        let row = truncate_to_width(row, width);
        if !self.style.enabled || self.depth == ColorDepth::Ansi16 {
            return row.trim_end().to_string();
        }
        let pad = width.saturating_sub(display_width(&row));
        self.on(bg, &format!("{row}{}", " ".repeat(pad)))
    }

    /// Whether [`Look::band`] paints a background here.
    pub fn has_bands(&self) -> bool {
        self.style.enabled && self.depth != ColorDepth::Ansi16
    }

    /// `s` on a background colour; plain (or reverse for `keycap`) on 16-colour terminals.
    fn on(&self, bg: Rgb, s: &str) -> String {
        if !self.style.enabled || s.is_empty() {
            return s.to_string();
        }
        let mut out = String::with_capacity(s.len() + 48);
        out.push_str("\x1b[");
        if !self.push_bg_code(bg, &mut out) {
            return s.to_string();
        }
        out.push('m');
        let open = out.len();
        let close = out.clone();
        enclose(out, open, s, &close)
    }
    /// Inline code: ink on the raised colour; at 16 colours, where there is no tint to tell
    /// it from prose, underlined instead.
    pub fn code(&self, s: &str) -> String {
        if self.style.enabled && self.depth == ColorDepth::Ansi16 && !s.is_empty() {
            return format!("\x1b[4m{}{RESET}", s.replace(RESET, &format!("{RESET}\x1b[4m")));
        }
        self.on_raised(&self.ink(s))
    }
    pub fn on_raised(&self, s: &str) -> String {
        self.on(self.palette.raised, s)
    }
    pub fn on_panel(&self, s: &str) -> String {
        self.on(self.palette.panel, s)
    }
    /// A removed line in a diff: alert text on the removed tint.
    pub fn del_line(&self, s: &str) -> String {
        self.on(self.palette.del_bg, &self.alert(s))
    }
    /// An added line in a diff: added text on the added tint.
    pub fn add_line(&self, s: &str) -> String {
        self.on(self.palette.add_bg, &self.added(s))
    }

    /// A key as a keycap: ` esc ` in ink on the raised colour; reverse video on 16 colours,
    /// `[esc]` with colour off.
    pub fn keycap(&self, key: &str) -> String {
        if !self.style.enabled {
            return format!("[{key}]");
        }
        if self.depth == ColorDepth::Ansi16 {
            return format!("\x1b[7m {key} {RESET}");
        }
        self.on_raised(&self.ink(&format!(" {key} ")))
    }
}

/// `out` (which holds an opening SGR in its first `open` bytes) followed by `s`, every reset
/// inside `s` reopened with that SGR, then `close` and a reset: one allocation when `s` has
/// no reset of its own.
fn enclose(mut out: String, open: usize, s: &str, close: &str) -> String {
    if s.contains(RESET) {
        let sgr = out[..open].to_string();
        for (i, part) in s.split(RESET).enumerate() {
            if i > 0 {
                out.push_str(RESET);
                out.push_str(&sgr);
            }
            out.push_str(part);
        }
    } else {
        out.push_str(s);
    }
    out.push_str(close);
    out.push_str(RESET);
    out
}

/// Capitals for a section or menu title: `team` → `TEAM`.
pub fn caps(s: &str) -> String {
    s.to_uppercase()
}

/// A rule of `n` columns.
pub fn rule(n: usize) -> String {
    "─".repeat(n)
}

/// The bright edge a menu or sheet opens with (`━━ MODEL`): what tells a printed sheet apart
/// from other output.
pub const MENU_EDGE: char = '━';

/// How a titled rule is drawn: its glyph and colour, and whether a short stretch opens the
/// row before the title (`── TITLE`, in `lead`'s glyph and colour) and closes it after
/// `right` (`right ──`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Line {
    pub glyph: char,
    pub role: Role,
    pub lead: Option<(char, Role)>,
    pub tail: bool,
}

impl Line {
    /// A section: `TEAM ────────── 2 LIVE`.
    pub const SECTION: Line = Line { glyph: '─', role: Role::Rule, lead: None, tail: false };
    /// A menu or sheet's top: a bright edge, then the title set into a faint rule,
    /// `━━ MODEL ────── now opus`.
    pub const MENU: Line = Line { glyph: '─', role: Role::Rule, lead: Some((MENU_EDGE, Role::Ink)), tail: false };
    /// A card where the person decides: `── ALLOW THIS COMMAND? ───── for: tests ──`.
    pub const DECIDE: Line = Line { glyph: '─', role: Role::Decide, lead: Some(('─', Role::Decide)), tail: true };
    /// A section-weight rule in another colour, opened by a short stretch: `── TITLE ────`.
    pub const fn led(role: Role) -> Line {
        Line { glyph: '─', role, lead: Some(('─', role)), tail: false }
    }
}

/// The one titled rule every block and sheet opens with: `title` (already painted) set into
/// a rule drawn as `line` says, with `right` (already painted, may be empty) flush right.
/// The rule fills the row to `width` (at least one cell of it) and the row is cut to fit.
pub fn titled(title: &str, right: &str, line: Line, width: usize, lk: &Look) -> String {
    let edge = |n: usize| lk.paint(line.role, &line.glyph.to_string().repeat(n));
    let lead = if line.lead.is_some() { 3 } else { 0 };
    let (rw, tail) = if right.is_empty() { (0, 0) } else { (display_width(right) + 1, if line.tail { 3 } else { 0 }) };
    let fill = width.saturating_sub(lead + display_width(title) + 1 + rw + tail).max(1);
    let mut row = String::new();
    if let Some((glyph, role)) = line.lead {
        row.push_str(&lk.paint(role, &glyph.to_string().repeat(2)));
        row.push(' ');
    }
    row.push_str(title);
    row.push(' ');
    row.push_str(&edge(fill));
    if !right.is_empty() {
        row.push(' ');
        row.push_str(right);
        if line.tail {
            row.push(' ');
            row.push_str(&edge(2));
        }
    }
    truncate_to_width(&row, width)
}

/// A label set into a faint rule across `width`: `TEAM ────────────── 2 LIVE`. The label is
/// capitals in faint; `right` (may be empty) sits flush right. Used for side-panel sections
/// and any titled block.
pub fn section(label: &str, right: &str, width: usize, lk: &Look) -> String {
    titled(&lk.faint(&caps(label)), &lk.faint(&caps(right)), Line::SECTION, width, lk)
}

/// An amber rule with `title` set into it in capitals, and `right` (may be empty) near its
/// end: `── W1 · CODEX ASKS ────────── for: tests for the empty case ──`. Amber means the
/// person decides.
pub fn decide_rule(title: &str, right: &str, width: usize, lk: &Look) -> String {
    titled(&lk.decide(&caps(title)), &lk.faint(right), Line::DECIDE, width, lk)
}

/// The header threaded with rules: `KAEL ── folder ── branch ───────────── 14:02`. `parts` go
/// left to right after the brand, each separated by a short rule; `right` sits flush right
/// after a rule that fills the row.
pub fn header(brand: &str, parts: &[&str], right: &str, width: usize, lk: &Look) -> String {
    let mut row = lk.strong(&caps(brand));
    let mut used = display_width(brand);
    for (i, p) in parts.iter().enumerate() {
        if p.is_empty() {
            continue;
        }
        let piece = format!(" {} {}", lk.rule_ink("──"), if i == 0 { lk.secondary(p) } else { lk.faint(p) });
        let pw = 4 + display_width(p);
        if used + pw + display_width(right) + 4 > width {
            break;
        }
        row.push_str(&piece);
        used += pw;
    }
    let rw = if right.is_empty() { 0 } else { display_width(right) + 1 };
    let fill = width.saturating_sub(used + 1 + rw).max(1);
    row.push(' ');
    row.push_str(&lk.rule_ink(&rule(fill)));
    if !right.is_empty() {
        row.push(' ');
        row.push_str(&lk.faint(right));
    }
    truncate_to_width(&row, width)
}

/// The speaker column's width: wide enough for `codex`, `sonnet`, `w12`.
pub const GUTTER: usize = 7;

/// The widest a block of prose (the answer, narration, reasoning) is laid out, speaker column
/// included: past about a hundred columns a line is hard to read. Tool rows, the status
/// flush right and everything else that is not prose keep the full width.
pub const PROSE_MAX: usize = 100;

/// The width the prose of a screen `width` columns wide is laid out to: the turn's width, no
/// wider than [`PROSE_MAX`].
pub fn prose_width(width: usize) -> usize {
    turn_width(width).min(PROSE_MAX)
}

/// The width a turn's rows are laid out to on a screen `width` columns wide. Conversation
/// text uses the full available width; the speaker gutter is part of that width.
pub fn turn_width(width: usize) -> usize {
    width
}

/// A block with its speaker in the left column: `you    add retries…`. The speaker is bold ink;
/// `lines` are already painted and are cut to fit; continuation rows get an empty gutter.
pub fn gutter(speaker: &str, lines: &[String], width: usize, lk: &Look) -> Vec<String> {
    lines.iter().enumerate().map(|(i, l)| gutter_row(if i == 0 { speaker } else { "" }, l, width, lk)).collect()
}

/// One row of a [`gutter`] block: `speaker` (empty on a continuation row) in the left column,
/// then `line` cut to the rest of `width`.
pub fn gutter_row(speaker: &str, line: &str, width: usize, lk: &Look) -> String {
    let who = truncate_to_width(speaker, GUTTER - 1);
    let pad = GUTTER - display_width(&who);
    format!("{}{}{}", lk.strong(&who), " ".repeat(pad), truncate_to_width(line, width.saturating_sub(GUTTER)))
}

/// A menu or sheet's top: a short bright edge, then the title (strong) set into a faint rule
/// with faint meta, `━━ MODEL ────── now opus`.
pub fn menu_top(title: &str, right: &str, width: usize, lk: &Look) -> String {
    titled(&lk.strong(&caps(title)), &lk.faint(right), Line::MENU, width, lk)
}

/// A dashed divider inside a menu, before its detail.
pub fn dashed(width: usize, lk: &Look) -> String {
    lk.rule_ink(&"┄".repeat(width))
}

/// A list row's leading mark: `▸ ` when selected, two spaces otherwise. Pair with
/// [`Look::ink`] for the selected row and [`Look::secondary`] for the rest.
pub fn marker(selected: bool) -> &'static str {
    if selected {
        "▸ "
    } else {
        "  "
    }
}

/// A list row: the marker, then `text`, in ink when selected and secondary otherwise.
pub fn list_row(selected: bool, text: &str, width: usize, lk: &Look) -> String {
    let row = format!("{}{text}", marker(selected));
    truncate_to_width(&if selected { lk.ink(&row) } else { lk.secondary(&row) }, width)
}

/// Key hints as keycaps on one row: `[esc] interrupt   [/] commands`. Hints that do not
/// fit are left off whole. A slash command (`/model auto`) is typed, not pressed, so it is
/// written in ink rather than on a keycap.
pub fn keys(pairs: &[(&str, &str)], width: usize, lk: &Look) -> String {
    let mut row = String::new();
    let mut used = 0;
    for (k, does) in pairs {
        let cap = if k.len() > 1 && k.starts_with('/') { lk.ink(k) } else { lk.keycap(k) };
        let cw = display_width(k) + if k.len() > 1 && k.starts_with('/') { 0 } else { 2 };
        let piece_w = cw + 1 + display_width(does) + if used == 0 { 0 } else { 3 };
        if used + piece_w > width {
            break;
        }
        if used > 0 {
            row.push_str("   ");
        }
        row.push_str(&cap);
        row.push(' ');
        row.push_str(&lk.faint(does));
        used += piece_w;
    }
    row
}

/// [`keys`] on two rows where one is too short for them; the last one, the way out, always shows.
pub fn key_rows(pairs: &[(&str, &str)], width: usize, lk: &Look) -> Vec<String> {
    let all = keys(pairs, usize::MAX, lk);
    let Some((last, others)) = pairs.split_last().filter(|_| display_width(&all) > width) else { return vec![all] };
    let first = keys(others, width, lk);
    let shown = (1..=others.len()).rev().find(|n| keys(&others[..*n], usize::MAX, lk) == first).unwrap_or(0);
    let end = keys(&[*last], width, lk);
    let rest = keys(&others[shown..], width.saturating_sub(display_width(&end) + 3), lk);
    vec![first, if rest.is_empty() { end } else { format!("{rest}   {end}") }]
}

/// The part of `text` that shows in a field of `width` columns after its prompt, when the cursor
/// is after `before`, and the cursor's column.
pub fn in_view(text: &str, before: &str, width: usize) -> (String, usize) {
    let room = width.saturating_sub(3);
    if display_width(before) <= room {
        return (text.to_string(), 2 + display_width(before));
    }
    let from = before.char_indices().map(|(at, _)| at).find(|at| display_width(&before[*at..]) < room).unwrap_or(before.len());
    (format!("…{}", &text[from..]), 3 + display_width(&before[from..]))
}

/// A dot meter: `filled` of `total` dots in ink (or `role`), the rest as `○` in the empty
/// colour so meaning never relies on colour alone: `●●●●○○○○○○`.
pub fn dots(filled: usize, total: usize, role: Role, lk: &Look) -> String {
    let filled = filled.min(total);
    let rest = lk.empty(&OPEN_DOT.repeat(total - filled));
    format!("{}{rest}", lk.paint(role, &FULL_DOT.repeat(filled)))
}

/// A meter's filled dot, and its empty one when colour cannot tell them apart.
pub const FULL_DOT: &str = "●";
pub const OPEN_DOT: &str = "○";

/// A percentage as a ten-dot meter.
pub fn meter(pct: u8, lk: &Look) -> String {
    dots(meter_dots(pct), 10, Role::Ink, lk)
}

/// How many of a ten-dot meter's dots a percentage fills.
pub fn meter_dots(pct: u8) -> usize {
    (usize::from(pct.min(100)) + 5) / 10
}

/// The mode word in spaced capitals: `EDIT`. Ask, auto and shell are amber (the person
/// decides), the rest ink.
pub fn mode_word(name: &str, lk: &Look) -> String {
    let w = caps(name);
    match name.to_ascii_lowercase().as_str() {
        "ask" | "auto" | "shell" => lk.decide(&w),
        _ => lk.ink(&w),
    }
}

/// The input line: `› text` (or a faint placeholder), and the underline beneath it in the
/// empty colour (ink while the field is focused for typing in a form). Returns both rows.
pub fn input_line(prompt: &str, text: &str, placeholder: &str, width: usize, focused_ink: bool, lk: &Look) -> [String; 2] {
    let shown = if text.is_empty() { lk.faint(placeholder) } else { text.to_string() };
    let top = truncate_to_width(&format!("{} {shown}", lk.ink(prompt)), width);
    let under = if focused_ink { lk.ink(&rule(width)) } else { lk.empty(&rule(width)) };
    [top, under]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::strip_ansi;

    fn plain() -> Look {
        Look::with(Style::off(), ColorDepth::TrueColor, DARK)
    }

    #[test]
    fn a_reset_inside_painted_text_reopens_the_colour_and_a_background_closes_twice() {
        for depth in [ColorDepth::TrueColor, ColorDepth::Ansi256] {
            let lk = Look::with(Style { enabled: true, terminal: true }, depth, DARK);
            let fg = format!("\x1b[{}m", DARK.faint.sgr(depth));
            assert_eq!(lk.faint("a\x1b[0mb"), format!("{fg}a\x1b[0m{fg}b\x1b[0m"));
            let bg = format!("\x1b[{}m", DARK.raised.sgr(depth).replacen("38;", "48;", 1));
            assert_eq!(lk.on_raised("a\x1b[0mb"), format!("{bg}a\x1b[0m{bg}b{bg}\x1b[0m"));
        }
    }

    #[test]
    fn section_sets_label_into_rule() {
        let s = section("team", "2 live", 30, &plain());
        assert_eq!(display_width(&s), 30);
        assert!(s.starts_with("TEAM ─"));
        assert!(s.ends_with(" 2 LIVE"));
    }

    #[test]
    fn header_threads_parts() {
        let h = header("kael", &["~/p/jev", "main ±3"], "14:02", 60, &plain());
        assert!(h.starts_with("KAEL ── ~/p/jev ── main ±3 ─"));
        assert!(h.ends_with(" 14:02"));
        assert_eq!(display_width(&h), 60);
    }

    #[test]
    fn gutter_puts_speaker_first_row_only() {
        let rows = gutter("codex", &["one".into(), "two".into()], 40, &plain());
        assert_eq!(rows[0], "codex  one");
        assert_eq!(rows[1], "       two");
    }

    #[test]
    fn turn_rows_use_the_full_terminal_width() {
        assert_eq!(turn_width(80), 80);
        assert_eq!(turn_width(200), 200);
        assert_eq!(prose_width(80), 80, "a narrow screen keeps its width");
        assert_eq!(prose_width(200), PROSE_MAX, "prose stops at a readable width while the screen does not");
    }

    #[test]
    fn keys_drop_whole_hints() {
        let k = keys(&[("esc", "interrupt"), ("ctrl p", "commands")], 20, &plain());
        assert_eq!(k, "[esc] interrupt");
    }

    #[test]
    fn meter_rounds_to_dots() {
        assert_eq!(meter(42, &plain()), "●●●●○○○○○○");
        let on = meter(42, &Look::with(Style::on(), ColorDepth::TrueColor, DARK));
        assert_eq!(strip_ansi(&on), "●●●●○○○○○○", "hollow empty dots stay distinct even with colour on");
    }

    #[test]
    fn colour_paints_truecolor() {
        let lk = Look::with(Style::on(), ColorDepth::TrueColor, DARK);
        assert!(lk.alert("x").contains("38;2;239;125;97"));
        let light = Look::with(Style::on(), ColorDepth::TrueColor, LIGHT);
        assert!(light.alert("x").contains("38;2;168;51;26"));
    }

    #[test]
    fn sixteen_colours_fall_back() {
        let lk = Look::with(Style::on(), ColorDepth::Ansi16, DARK);
        assert!(lk.faint("x").starts_with("\x1b[2m"));
        assert!(lk.keycap("esc").contains("\x1b[7m"));
    }

    #[test]
    fn keys_take_a_second_row_and_the_last_one_stays() {
        let pairs = [("a", "add"), ("d", "delete"), ("esc", "close")];
        assert_eq!(key_rows(&pairs, 60, &plain()), ["[a] add   [d] delete   [esc] close"]);
        assert_eq!(key_rows(&pairs, 25, &plain()), ["[a] add   [d] delete", "[esc] close"]);
        assert_eq!(key_rows(&pairs, 14, &plain()), ["[a] add", "[esc] close"]);
    }

    #[test]
    fn a_field_shows_what_is_before_the_cursor() {
        assert_eq!(in_view("abcdef", "abc", 20), ("abcdef".into(), 5));
        assert_eq!(in_view("abcdefghij", "abcdefghij", 9), ("…fghij".into(), 8));
        assert_eq!(in_view("漢字漢字漢字", "漢字漢字漢字", 9), ("…漢字".into(), 7));
    }

    #[test]
    fn menu_top_fits() {
        let t = menu_top("model", "now opus", 40, &plain());
        assert!(t.starts_with("━━ MODEL ─"));
        assert!(t.ends_with(" now opus"));
        assert_eq!(display_width(&t), 40);
    }

    #[test]
    fn header_fills_the_row_with_nothing_on_the_right() {
        for w in [30, 60, 81] {
            let h = header("jev", &["~/p"], "", w, &plain());
            assert_eq!(display_width(&h), w, "{h:?}");
        }
    }

    #[test]
    fn titled_rules_share_one_shape() {
        let lk = plain();
        assert_eq!(titled("PLAN", "3 parts", Line::SECTION, 20, &lk), format!("PLAN {} 3 parts", rule(7)));
        assert_eq!(titled("ASK", "for: x", Line::DECIDE, 24, &lk), format!("── ASK {} for: x ──", rule(7)));
        assert_eq!(display_width(&titled("ASK", "for: x", Line::DECIDE, 24, &lk)), 24);
        assert_eq!(titled("ASK", "", Line::DECIDE, 12, &lk), "── ASK ─────");
    }

    #[test]
    fn text_roles_read_on_their_background() {
        for p in [DARK, LIGHT] {
            for (name, c) in [("ink", p.ink), ("secondary", p.secondary), ("faint", p.faint), ("alert", p.alert), ("decide", p.decide), ("added", p.added)] {
                assert!(c.contrast(p.bg) >= 4.5, "{name} {:.2}", c.contrast(p.bg));
            }
        }
    }

    #[test]
    fn inline_code_is_underlined_at_sixteen_colours_and_tinted_above() {
        let on = Style { enabled: true, terminal: true };
        assert_eq!(Look::with(on, ColorDepth::Ansi16, DARK).code("x"), "\x1b[4mx\x1b[0m");
        let tc = Look::with(on, ColorDepth::TrueColor, DARK);
        assert_eq!(tc.code("x"), tc.on_raised(&tc.ink("x")));
        assert_eq!(Look::with(Style::off(), ColorDepth::Ansi16, DARK).code("x"), "x");
    }

    #[test]
    fn light_sixteen_colours_use_readable_shades() {
        let lk = Look::with(Style::on(), ColorDepth::Ansi16, LIGHT);
        assert!(lk.decide("x").starts_with("\x1b[38;5;94m"));
        assert!(lk.added("x").starts_with("\x1b[38;5;28m"));
        let dark = Look::with(Style::on(), ColorDepth::Ansi16, DARK);
        assert!(dark.decide("x").starts_with("\x1b[33m"));
    }

    #[test]
    fn rules_stay_grey_at_256_colours() {
        for p in [DARK, LIGHT] {
            let lk = Look::with(Style::on(), ColorDepth::Ansi256, p);
            let code: u8 = lk.rule_ink("─").split("38;5;").nth(1).and_then(|r| r.split('m').next()).and_then(|n| n.parse().ok()).unwrap_or(0);
            let cube_grey = [16, 59, 102, 145, 188, 231].contains(&code);
            assert!((232..=255).contains(&code) || cube_grey, "{code}");
        }
    }
}
