//! A panel's output made safe to draw: its lines of text, each run of it in one of Kael's own
//! roles. A panel may colour its text with SGR codes (bold, dim and the sixteen colours); each
//! is mapped onto a role of the theme, so a panel looks like the rest of the screen on a dark
//! or a light terminal and `NO_COLOR` still means no colour. Every other escape sequence and
//! control character is dropped, so a panel cannot move the cursor, clear the screen, set the
//! title or write a link.

use crate::render::look::{Look, Role};
use crate::render::truncate_to_width;

/// The tone of a run of text: one of the theme's roles.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Tone {
    #[default]
    Ink,
    Secondary,
    Faint,
    Alert,
    Decide,
    Added,
}

impl Tone {
    fn role(self) -> Role {
        match self {
            Tone::Ink => Role::Ink,
            Tone::Secondary => Role::Secondary,
            Tone::Faint => Role::Faint,
            Tone::Alert => Role::Alert,
            Tone::Decide => Role::Decide,
            Tone::Added => Role::Added,
        }
    }
}

/// A run of text in one tone, bold or not.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Span {
    pub text: String,
    pub tone: Tone,
    pub bold: bool,
}

/// One line of a panel's output.
pub type InkLine = Vec<Span>;

/// The SGR state while a line is read.
#[derive(Debug, Clone, Copy, Default)]
struct Pen {
    bold: bool,
    dim: bool,
    colour: Option<Tone>,
}

impl Pen {
    fn tone(self) -> Tone {
        if self.dim { Tone::Faint } else { self.colour.unwrap_or_default() }
    }

    /// Apply one SGR sequence's parameters (`1;31`). Unknown ones are ignored; a 256-colour
    /// or true-colour foreground (`38;5;n`, `38;2;r;g;b`) is skipped whole.
    fn apply(&mut self, params: &str) {
        let numbers: Vec<Option<u16>> = params.split(';').map(|p| if p.is_empty() { Some(0) } else { p.split(':').next().and_then(|n| n.parse().ok()) }).collect();
        let mut i = 0;
        while i < numbers.len() {
            match numbers[i] {
                Some(0) => *self = Pen::default(),
                Some(1) => self.bold = true,
                Some(2) => self.dim = true,
                Some(22) => {
                    self.bold = false;
                    self.dim = false;
                }
                Some(30 | 90) => self.colour = Some(Tone::Faint),
                Some(31 | 91) => self.colour = Some(Tone::Alert),
                Some(32 | 92) => self.colour = Some(Tone::Added),
                Some(33 | 93) => self.colour = Some(Tone::Decide),
                Some(34..=36 | 94..=96) => self.colour = Some(Tone::Secondary),
                Some(37 | 97 | 39) => self.colour = None,
                Some(38 | 48) => {
                    i += match numbers.get(i + 1) {
                        Some(Some(5)) => 2,
                        Some(Some(2)) => 4,
                        _ => 0,
                    };
                }
                _ => {}
            }
            i += 1;
        }
    }
}

/// Characters that change how text around them is laid out without showing: the bidi
/// controls, which could make a line read as something it is not.
fn layout_control(c: char) -> bool {
    matches!(c, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

/// A panel's whole output as lines of runs: text kept, SGR mapped onto tones, every other
/// escape and control dropped, a tab made a space. At most `most` lines are read.
pub fn ink_lines(output: &str, most: usize) -> Vec<InkLine> {
    let mut lines = Vec::new();
    for raw in output.split('\n').take(most) {
        lines.push(ink_line(raw));
    }
    while lines.last().is_some_and(Vec::is_empty) {
        lines.pop();
    }
    lines
}

fn ink_line(raw: &str) -> InkLine {
    let mut spans: InkLine = Vec::new();
    let mut pen = Pen::default();
    let mut chars = raw.chars().peekable();
    let push = |spans: &mut InkLine, pen: Pen, c: char| match spans.last_mut() {
        Some(last) if last.tone == pen.tone() && last.bold == pen.bold => last.text.push(c),
        _ => spans.push(Span { text: c.to_string(), tone: pen.tone(), bold: pen.bold }),
    };
    while let Some(c) = chars.next() {
        match c {
            '\x1b' => match chars.next() {
                Some('[') => {
                    let mut params = String::new();
                    let mut last = None;
                    for c in chars.by_ref() {
                        if ('\x40'..='\x7e').contains(&c) {
                            last = Some(c);
                            break;
                        }
                        params.push(c);
                    }
                    if last == Some('m') && params.chars().all(|c| c.is_ascii_digit() || c == ';' || c == ':') {
                        pen.apply(&params);
                    }
                }
                Some(']' | 'P' | '_' | '^' | 'X') => {
                    while let Some(c) = chars.next() {
                        if c == '\x07' || (c == '\x1b' && chars.next_if_eq(&'\\').is_some()) {
                            break;
                        }
                    }
                }
                _ => {}
            },
            '\t' => push(&mut spans, pen, ' '),
            c if c.is_control() || layout_control(c) => {}
            c => push(&mut spans, pen, c),
        }
    }
    spans.retain(|s| !s.text.is_empty());
    spans
}

/// `line` painted with `lk` and cut to `width` columns (ending in `…` when cut).
pub fn paint(line: &[Span], width: usize, lk: &Look) -> String {
    let mut out = String::new();
    for span in line {
        let text = lk.paint(span.tone.role(), &span.text);
        if span.bold && lk.style.enabled {
            out.push_str("\x1b[1m");
        }
        out.push_str(&text);
    }
    truncate_to_width(&out, width)
}
