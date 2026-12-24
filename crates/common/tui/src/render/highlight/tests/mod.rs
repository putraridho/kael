//! Tests for the syntax highlighter, by what they exercise.

use super::*;
use crate::render::strip_ansi;
use crate::render::test_facts::*;

use crate::render::look::{self, Look};
use crate::render::{ColorDepth, Style};

/// The look the tests paint with: truecolor on the dark palette, so every role has its own SGR.
fn lk(style: Style) -> Look {
    Look::with(style, ColorDepth::TrueColor, look::DARK)
}

fn hl(lang: Lang, line: &str, style: Style) -> String {
    highlight_line(lang, line, &mut LineState::Normal, &lk(style))
}

/// A keyword as the highlighter paints it: bold ink.
fn kw(s: &str) -> String {
    lk(ON).strong(s)
}

/// A string: secondary.
fn st(s: &str) -> String {
    lk(ON).secondary(s)
}

/// The faint role's SGR, to say no comment was found.
fn faint_sgr() -> String {
    look::DARK.faint.sgr(ColorDepth::TrueColor)
}

/// A comment: faint.
fn cm(s: &str) -> String {
    lk(ON).faint(s)
}

mod text;
mod tokens;
