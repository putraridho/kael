//! What the one-line field and the text area paint alike: the text runs (the composing text
//! underlined), the caret and the selection.

use std::ops::Range;

use gpui::px;
use gpui::{
    fill, point, size, Bounds, Font, Hsla, PaintQuad, Pixels, Point, TextRun, UnderlineStyle,
};

use super::ink::Ink;

/// The runs for `len` bytes of text in `font` and `color`, the `marked` part (what an input
/// method is composing) underlined.
pub(crate) fn runs(
    len: usize,
    marked: Option<Range<usize>>,
    color: Hsla,
    font: Font,
) -> Vec<TextRun> {
    let run = TextRun {
        len,
        font,
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    match marked {
        Some(marked) if marked.end <= len => [
            TextRun {
                len: marked.start,
                ..run.clone()
            },
            TextRun {
                len: marked.end - marked.start,
                underline: Some(UnderlineStyle {
                    color: Some(color),
                    thickness: px(1.0),
                    wavy: false,
                }),
                ..run.clone()
            },
            TextRun {
                len: len - marked.end,
                ..run
            },
        ]
        .into_iter()
        .filter(|r| r.len > 0)
        .collect(),
        _ => vec![run],
    }
}

/// The runs for `len` bytes where the `marks` (sorted, apart) are drawn as inline code: in
/// `mark_font` on a `chip` fill. Anything an input method composes is left unmarked.
pub(crate) fn marked_runs(
    len: usize,
    marks: &[Range<usize>],
    color: Hsla,
    font: Font,
    mark_font: Font,
    chip: Hsla,
) -> Vec<TextRun> {
    let run = |len: usize, mark: bool| TextRun {
        len,
        font: if mark {
            mark_font.clone()
        } else {
            font.clone()
        },
        color,
        background_color: mark.then_some(chip),
        underline: None,
        strikethrough: None,
    };
    let mut runs = Vec::with_capacity(marks.len() * 2 + 1);
    let mut at = 0;
    for mark in marks {
        if mark.start < at || mark.start >= mark.end || mark.end > len {
            continue;
        }
        runs.push(run(mark.start - at, false));
        runs.push(run(mark.end - mark.start, true));
        at = mark.end;
    }
    runs.push(run(len - at, false));
    runs.retain(|r| r.len > 0);
    runs
}

/// The caret: 1 px of ink at `at` (a row's top left), 2 px short of the row at each end.
pub(crate) fn caret(at: Point<Pixels>, row: Pixels, t: &Ink) -> PaintQuad {
    fill(
        Bounds::new(point(at.x, at.y + px(2.0)), size(px(1.0), row - px(4.0))),
        t.ink,
    )
}

/// A selected stretch of a row.
pub(crate) fn selection(bounds: Bounds<Pixels>, t: &Ink) -> PaintQuad {
    fill(bounds, t.ink.opacity(0.16))
}
