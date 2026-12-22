//! The small marks that move while a turn runs, all three drawn as a row of dots: the working
//! mark, whose dots ride a slow wave, and the arrow back to the newest text, whose dots swell and
//! spread. The words of what is running have a slow light cross them. How each moves is in
//! `turnout_core::domain::loops`; with motion reduced they stand still.

use gpui::{canvas, div, point, prelude::*, px, Bounds, Div, HighlightStyle, Hsla, PathBuilder};
use gpui::{Pixels, SharedString, StyledText, Window};
use turnout_core::domain::loops;

use crate::theme::{Palette, Type};

/// One dot: how far it is from the middle of its box, and its radius.
type Dot = (f32, f32, f32);

/// The working mark, `shows` of it there (0 to 1), `now` on the clock of what loops (`None`
/// stands still). Its dots come out of the middle as it arrives and go back there as it leaves.
pub(crate) fn working(shows: f32, now: Option<u64>, t: Type) -> Div {
    dots(Palette::text2().into(), t, move |dot| {
        let rise = now.map_or(0.0, |now| loops::wave(dot, now));
        ((dot as f32 - 1.0) * 5.5 * shows, -2.2 * rise * shows, 1.8)
    })
    .opacity(shows)
}

/// What the arrow back to the newest text shows while a turn runs.
pub(crate) fn more_coming(now: Option<u64>, t: Type) -> Div {
    dots(Palette::text2().into(), t, move |dot| {
        let swell = now.map_or(0.5, loops::swell);
        ((dot as f32 - 1.0) * (4.5 + swell), 0.0, 1.3 + 0.5 * swell)
    })
}

/// Three dots around the middle of a box as large as an icon. They are drawn as shapes, not as
/// boxes: a box is moved to the nearest whole pixel, which would make a slow move jerk.
fn dots(color: Hsla, t: Type, at: impl Fn(usize) -> Dot + 'static) -> Div {
    let unit = t.len(1.0);
    div().flex_none().size(t.icon()).child(
        canvas(
            |_, _, _| {},
            move |bounds, (), window, _| {
                for dot in 0..3 {
                    circle(bounds, at(dot), unit, color, window);
                }
            },
        )
        .size_full(),
    )
}

fn circle(within: Bounds<Pixels>, (x, y, r): Dot, unit: Pixels, color: Hsla, window: &mut Window) {
    let middle = within.center() + point(unit * x, unit * y);
    let r = unit * r;
    let (left, right) = (middle - point(r, px(0.0)), middle + point(r, px(0.0)));
    let mut path = PathBuilder::fill();
    path.move_to(left);
    path.arc_to(point(r, r), px(0.0), false, true, right);
    path.arc_to(point(r, r), px(0.0), false, true, left);
    path.close();
    if let Ok(path) = path.build() {
        window.paint_path(path, color);
    }
}

/// The words of what is running, with the slow light crossing them; `from` is how many characters
/// stand before them on their line. With motion reduced they are plainly bright instead.
pub(crate) fn lit(words: &str, from: usize, now: Option<u64>) -> Div {
    let Some(now) = now else {
        return div().text_color(Palette::text()).child(words.to_owned());
    };
    let marks = words.char_indices().enumerate().filter_map(|(i, (at, c))| {
        let light = loops::light(from + i, now);
        let style = HighlightStyle {
            color: Some(Palette::text2_lit(light).into()),
            ..Default::default()
        };
        (light > 0.0).then_some((at..at + c.len_utf8(), style))
    });
    div()
        .text_color(Palette::text2())
        .child(StyledText::new(SharedString::from(words.to_owned())).with_highlights(marks))
}
