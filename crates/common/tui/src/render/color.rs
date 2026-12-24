//! Colours: the terminal's depth and a colour as red, green, blue with the conversions to SGR.

/// How many colours the terminal shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColorDepth {
    TrueColor,
    Ansi256,
    Ansi16,
}

impl ColorDepth {
    /// From `COLORTERM` (`truecolor`/`24bit`) and `TERM` (`*256color`); anything else is 16.
    pub fn resolve(colorterm: Option<&str>, term: Option<&str>) -> Self {
        if colorterm.is_some_and(|c| matches!(c.to_ascii_lowercase().as_str(), "truecolor" | "24bit")) {
            Self::TrueColor
        } else if term.is_some_and(|t| t.contains("256color") || t.contains("direct")) {
            Self::Ansi256
        } else {
            Self::Ansi16
        }
    }

    /// [`ColorDepth::resolve`], then terminals known to draw true colour without saying so in
    /// `COLORTERM`: Windows Terminal (`WT_SESSION`, which sets no `TERM`) and `TERM_PROGRAM`
    /// iTerm.app, WezTerm, vscode or ghostty. Not inside tmux or screen, which may not pass it on.
    pub fn resolve_known(colorterm: Option<&str>, term: Option<&str>, wt_session: Option<&str>, term_program: Option<&str>) -> Self {
        let depth = Self::resolve(colorterm, term);
        let multiplexed = term.is_some_and(|t| t.starts_with("screen") || t.starts_with("tmux"));
        let known = wt_session.is_some_and(|v| !v.is_empty())
            || term_program.is_some_and(|p| matches!(p.to_ascii_lowercase().as_str(), "iterm.app" | "wezterm" | "vscode" | "ghostty"));
        if depth != Self::TrueColor && known && !multiplexed && term != Some("dumb") {
            Self::TrueColor
        } else {
            depth
        }
    }

    /// The depth this process draws at: read from the environment on the first call only,
    /// so painting never asks the environment again. Unit tests draw at true colour (unless
    /// one asks for another depth, see `look_tests::test_look`), so a colour check means the same on
    /// a laptop and in CI (which sets no `COLORTERM`).
    #[cfg(test)]
    pub fn detect() -> Self {
        crate::render::look_tests::test_look::depth()
    }

    /// The depth this process draws at: read from the environment on the first call only,
    /// so painting never asks the environment again.
    #[cfg(not(test))]
    pub fn detect() -> Self {
        static DEPTH: std::sync::OnceLock<ColorDepth> = std::sync::OnceLock::new();
        *DEPTH.get_or_init(|| {
            let var = |k: &str| std::env::var(k).ok();
            Self::resolve_known(var("COLORTERM").as_deref(), var("TERM").as_deref(), var("WT_SESSION").as_deref(), var("TERM_PROGRAM").as_deref())
        })
    }
}


/// How far apart a colour's channels may be for it to count as a grey at 256 colours.
const NEAR_GREY_SPREAD: u8 = 32;

/// A colour as red, green, blue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgb(pub u8, pub u8, pub u8);

/// The sixteen base colours as most terminals draw them, in SGR order (30-37, then 90-97).
const ANSI16: [Rgb; 16] = [
    Rgb(0, 0, 0),
    Rgb(205, 0, 0),
    Rgb(0, 205, 0),
    Rgb(205, 205, 0),
    Rgb(0, 0, 238),
    Rgb(205, 0, 205),
    Rgb(0, 205, 205),
    Rgb(229, 229, 229),
    Rgb(127, 127, 127),
    Rgb(255, 0, 0),
    Rgb(0, 255, 0),
    Rgb(255, 255, 0),
    Rgb(92, 92, 255),
    Rgb(255, 0, 255),
    Rgb(0, 255, 255),
    Rgb(255, 255, 255),
];

impl Rgb {
    /// `#rrggbb` (the `#` is optional).
    pub fn parse_hex(s: &str) -> Option<Self> {
        let h = s.trim().trim_start_matches('#');
        if h.len() != 6 || !h.is_ascii() {
            return None;
        }
        let byte = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).ok();
        Some(Self(byte(0)?, byte(2)?, byte(4)?))
    }

    fn distance(self, o: Self) -> u32 {
        let d = |a: u8, b: u8| (i32::from(a) - i32::from(b)).pow(2) as u32;
        d(self.0, o.0) + d(self.1, o.1) + d(self.2, o.2)
    }

    /// WCAG relative luminance, 0 (black) to 1 (white).
    pub fn luminance(self) -> f64 {
        let lin = |c: u8| {
            let c = f64::from(c) / 255.0;
            if c <= 0.03928 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
        };
        0.2126 * lin(self.0) + 0.7152 * lin(self.1) + 0.0722 * lin(self.2)
    }

    /// WCAG contrast ratio against `other`.
    pub fn contrast(self, other: Self) -> f64 {
        let (a, b) = (self.luminance(), other.luminance());
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    /// The nearest of the 256-colour palette's 6x6x6 cube and its 24-step grey ramp
    /// (232-255, `8 + 10 * i`), so near-greys stay grey instead of turning olive or black.
    fn to_256(self) -> u8 {
        const LEVELS: [u8; 6] = [0, 95, 135, 175, 215, 255];
        let level = |c: u8| LEVELS.iter().enumerate().min_by_key(|(_, l)| i32::from(c).abs_diff(i32::from(**l))).map_or(0, |(i, _)| i);
        let (r, g, b) = (level(self.0), level(self.1), level(self.2));
        let cube = Self(LEVELS[r], LEVELS[g], LEVELS[b]);
        let mean = (u32::from(self.0) + u32::from(self.1) + u32::from(self.2)) / 3;
        let step = (mean.saturating_sub(8) + 5) / 10;
        let step = step.min(23) as u8;
        let grey = Self(8 + 10 * step, 8 + 10 * step, 8 + 10 * step);
        let spread = self.0.max(self.1).max(self.2) - self.0.min(self.1).min(self.2);
        if spread <= NEAR_GREY_SPREAD && self.distance(grey) < self.distance(cube) {
            232 + step
        } else {
            (16 + 36 * r + 6 * g + b) as u8
        }
    }

    fn to_16(self) -> usize {
        ANSI16.iter().enumerate().min_by_key(|(_, c)| self.distance(**c)).map_or(7, |(i, _)| i)
    }

    /// The SGR parameters selecting this colour as a foreground at `depth`.
    pub fn sgr(self, depth: ColorDepth) -> String {
        let mut out = String::new();
        self.push_sgr(depth, &mut out);
        out
    }

    /// [`Rgb::sgr`], appended to `out` with no allocation of its own.
    pub fn push_sgr(self, depth: ColorDepth, out: &mut String) {
        use std::fmt::Write;
        let _ = match depth {
            ColorDepth::TrueColor => write!(out, "38;2;{};{};{}", self.0, self.1, self.2),
            ColorDepth::Ansi256 => write!(out, "38;5;{}", self.to_256()),
            ColorDepth::Ansi16 => {
                let i = self.to_16();
                write!(out, "{}", if i < 8 { 30 + i } else { 90 + i - 8 })
            }
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn near_greys_take_the_grey_ramp_and_colours_the_cube() {
        let n = |c: Rgb| c.to_256();
        assert_eq!(n(Rgb(0x34, 0x33, 0x2F)), 236, "a dark rule stays grey, not olive");
        assert_eq!(n(Rgb(0x15, 0x15, 0x17)), 233, "a dark background is not pure black");
        assert_eq!(n(Rgb(0xEF, 0xEB, 0xE3)), 255);
        assert_eq!(n(Rgb(0, 0, 0)), 16);
        assert_eq!(n(Rgb(255, 255, 255)), 231);
        assert_eq!(n(Rgb(0xEF, 0x7D, 0x61)), 209, "a colour keeps its hue");
        assert_eq!(n(Rgb(0x2F, 0x6B, 0x27)), 22, "a dark green keeps its hue though a grey is nearer");
        assert_eq!(n(Rgb(0xDD, 0xD7, 0xCB)), 188, "a warm light grey stays grey");
    }

    #[test]
    fn depth_detection_table() {
        for (ct, term, want) in [
            (Some("truecolor"), Some("xterm"), ColorDepth::TrueColor),
            (Some("24bit"), None, ColorDepth::TrueColor),
            (None, Some("xterm-256color"), ColorDepth::Ansi256),
            (None, Some("screen"), ColorDepth::Ansi16),
            (None, None, ColorDepth::Ansi16),
        ] {
            assert_eq!(ColorDepth::resolve(ct, term), want);
        }
    }

    #[test]
    fn terminals_known_for_true_colour_get_it_without_colorterm() {
        use ColorDepth::*;
        for (term, wt, program, want) in [
            (None, Some("{guid}"), None, TrueColor),
            (Some("xterm-256color"), None, Some("iTerm.app"), TrueColor),
            (Some("xterm-256color"), None, Some("WezTerm"), TrueColor),
            (Some("xterm-256color"), None, Some("Apple_Terminal"), Ansi256),
            (Some("tmux-256color"), Some("{guid}"), None, Ansi256),
            (Some("screen"), None, Some("vscode"), Ansi16),
            (Some("dumb"), Some("{guid}"), None, Ansi16),
            (None, Some(""), None, Ansi16),
        ] {
            assert_eq!(ColorDepth::resolve_known(None, term, wt, program), want, "{term:?} {wt:?} {program:?}");
        }
    }

    #[test]
    fn colour_sequences_per_depth() {
        let orange = Rgb(255, 135, 0);
        assert_eq!(orange.sgr(ColorDepth::TrueColor), "38;2;255;135;0");
        assert_eq!(orange.sgr(ColorDepth::Ansi256), "38;5;208");
        assert_eq!(Rgb(0, 205, 0).sgr(ColorDepth::Ansi16), "32");
        assert_eq!(Rgb(255, 0, 0).sgr(ColorDepth::Ansi16), "91");
    }

    #[test]
    fn hex_parsing() {
        assert_eq!(Rgb::parse_hex("#ff8700"), Some(Rgb(255, 135, 0)));
        assert_eq!(Rgb::parse_hex("00ff00"), Some(Rgb(0, 255, 0)));
        for bad in ["", "#fff", "#gggggg", "#ff87000", "ééé"] {
            assert_eq!(Rgb::parse_hex(bad), None, "{bad}");
        }
    }
}
