//! The body of a card that asks the person something (see [`crate::ui::AskCard`]), where the
//! window is too low for all of it. It scrolls then, and says right over the buttons how much
//! more there is, so that a command is never allowed by someone who took its first lines for
//! all of it.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{canvas, div, prelude::*, px, AnyElement, Div, FontWeight, Pixels, Point, ScrollHandle};

use crate::icon::Icon;
use crate::theme::{Palette, Type};

/// Room for the ring around a row reached with Tab, which scrolling would cut off.
const RING: Pixels = px(4.0);

/// The height of the line that says how much more there is.
const TELLS: f32 = 26.0;

/// How far the body of the card is scrolled, and whether it says how much more there is.
#[derive(Default)]
pub struct CardScroll {
    pub(crate) handle: ScrollHandle,
    /// How many lines or choices it says are below; `None` where all of the body fits.
    tells: Rc<Cell<Option<usize>>>,
}

/// What a card has more of, further down.
pub struct More {
    /// One of it: "line".
    pub one: &'static str,
    /// The body's last pieces, all that have some of it.
    pub pieces: Vec<Rows>,
}

/// The lines or choices in one piece of the body.
#[derive(Clone, Copy)]
pub struct Rows {
    /// The height of each, with the gap over it.
    pub each: Pixels,
    /// The height of the last one, with the gap over it.
    pub last: Pixels,
    /// What the piece has under the last one.
    pub under: Pixels,
}

impl Rows {
    /// Rows that are all `each` high.
    pub fn of(each: Pixels) -> Self {
        Self {
            each,
            last: each,
            under: px(0.0),
        }
    }

    /// How many there are in the lowest `hidden` of the piece, one that shows only in part among
    /// them. `snap` gives a height as it is drawn, in whole pixels of the screen.
    fn below(self, hidden: Pixels, snap: impl Fn(Pixels) -> Pixels) -> usize {
        /// A line has this much air at its foot.
        const AIR: f32 = 0.1;
        let each = snap(self.each);
        let hidden = hidden - self.under - each * AIR;
        if hidden <= px(0.0) {
            return 0;
        }
        1 + ((hidden - self.last) / each).ceil().max(0.0) as usize
    }
}

impl More {
    /// How many there are below what shows of the body that `scroll` scrolls.
    fn below(&self, scroll: &ScrollHandle, snap: impl Fn(Pixels) -> Pixels) -> usize {
        let end = scroll.bounds().bottom() - scroll.offset().y;
        let last = (0..scroll.children_count()).rev();
        last.zip(self.pieces.iter().rev())
            .filter_map(|(at, rows)| {
                let piece = scroll.bounds_for_item(at)?;
                Some(rows.below((piece.bottom() - end).min(piece.size.height), &snap))
            })
            .sum()
    }

    /// The words for `below` of them.
    fn words(&self, below: usize) -> String {
        match below {
            0 => "No more below".to_owned(),
            1 => format!("1 more {} below", self.one),
            n => format!("{n} more {}s below", self.one),
        }
    }
}

/// Whether the card is to say how much more there is, when it scrolls by `most` and does so
/// already (`tells`) or not. What it says takes `room` from the body, which counts as free.
fn is_to_tell(most: Pixels, tells: bool, room: Pixels) -> bool {
    most > if tells { room } else { px(0.0) } + px(0.5)
}

impl CardScroll {
    /// Another card shows, or another page of it: from the top.
    pub(crate) fn to_top(&self) {
        self.handle.set_offset(Point::default());
    }

    /// Whether there's more of the card than shows.
    pub(crate) fn scrolls(&self) -> bool {
        self.tells.get().is_some()
    }

    /// How much of the body is below what shows.
    fn hidden(&self) -> Pixels {
        self.handle.max_offset().y + self.handle.offset().y
    }

    /// Whether the body's piece `at` starts out of sight, over what shows.
    pub(crate) fn passed(&self, at: usize, t: Type) -> bool {
        let piece = self.handle.bounds_for_item(at).filter(|_| self.scrolls());
        piece.is_some_and(|piece| {
            let over = self.handle.bounds().top() - piece.top() - self.handle.offset().y;
            over > t.len(8.0)
        })
    }

    /// `pieces` under each other, and under them, where they don't all fit, how much `more`
    /// there is.
    pub(crate) fn body(&self, pieces: Vec<AnyElement>, more: More, t: Type) -> Div {
        let (hidden, tells, room) = (self.hidden(), self.tells.get(), t.len(TELLS).round() + RING);
        let list = div()
            .id("ask-body")
            .flex()
            .flex_col()
            .min_h_0()
            .gap(t.len(8.0))
            .m(-RING)
            .p(RING)
            .overflow_y_scroll()
            .track_scroll(&self.handle)
            .children(pieces);
        let says = tells.map(|below| (below, more.words(below)));
        // Only once it's laid out is it known what fits: the next frame has it right.
        let (after, told) = (self.handle.clone(), self.tells.clone());
        let check = canvas(
            move |_, window, _| {
                let most = after.max_offset().y;
                let tell = is_to_tell(most, tells.is_some(), room)
                    .then(|| more.below(&after, |height| window.pixel_snap(height)));
                let moved = (most + after.offset().y - hidden).abs() > px(0.5);
                if tell != tells || (tell.is_some() && moved) {
                    told.set(tell);
                    window.on_next_frame(|window, _| window.refresh());
                }
            },
            |_, _, _, _| {},
        );
        let list = div()
            .relative()
            .flex()
            .flex_col()
            .min_h_0()
            .child(list)
            .children(tells.map(|_| self.mark(t)))
            .child(check.absolute().size_0());
        let body = div().flex().flex_col().min_h_0().child(list);
        let Some((below, words)) = says else {
            return body;
        };
        let color = if below > 0 {
            Palette::text()
        } else {
            Palette::muted()
        };
        body.child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .gap(t.len(6.0))
                .h(room - RING)
                .mt(RING)
                .border_t_1()
                .border_color(Palette::line_strong())
                .text_size(t.small())
                .font_weight(FontWeight::MEDIUM)
                .text_color(color)
                .children((below > 0).then(|| Icon::ArrowDown.view(t.small(), color)))
                .child(words),
        )
    }

    /// The thin mark in the card's edge that tells how far it's scrolled, as the menu's lists
    /// have it.
    fn mark(&self, t: Type) -> Div {
        let tall = self.handle.bounds().size.height - RING * 2.0;
        let most = self.handle.max_offset().y.max(px(1.0));
        let turned = (-self.handle.offset().y / most).clamp(0.0, 1.0);
        let mark = (tall * (tall / (tall + most)))
            .max(t.len(20.0))
            .min(tall)
            .max(px(0.0));
        div()
            .absolute()
            .top((tall - mark) * turned)
            .right(-t.len(8.0))
            .w(px(2.0))
            .h(mark)
            .rounded_full()
            .bg(Palette::line_strong())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_counts_the_lines_that_cannot_be_read() {
        // A command, with a smaller line on its folder under it.
        let command = Rows {
            each: px(18.0),
            last: px(4.0 + 17.0),
            under: px(9.0),
        };
        let below = |hidden: f32| command.below(px(hidden), |each| each);
        assert_eq!(below(30.0 + 18.0 * 11.0), 12);
        assert_eq!(below(30.0 + 18.0 * 10.5), 12);
        assert_eq!(below(30.0), 1);
        assert_eq!(below(9.0 + 6.0), 1, "cut through its letters");
        assert_eq!(below(9.0), 0, "only the box's edge is left");
        assert_eq!(below(-20.0), 0, "all of it shows");
        // Three choices 34 high with 8 between them.
        let choices = |hidden: f32| Rows::of(px(42.0)).below(px(hidden), |each| each);
        assert_eq!([118.0, 84.0, 42.0, 34.0].map(choices), [3, 2, 1, 1]);
        // A question 19.5 a line, drawn as 19, with its hint beside it or under it.
        let question = Rows {
            each: px(19.5),
            last: px(8.0 + 18.0),
            under: px(0.0),
        };
        let asked = |hidden: f32| question.below(px(hidden), |each| each.floor());
        assert_eq!([19.0, 26.0, 45.0, 64.0].map(asked), [1, 1, 2, 3]);
        assert_eq!(asked(19.0 * 100.0), 100);
    }

    #[test]
    fn it_says_how_many_in_words() {
        let more = More {
            one: "line",
            pieces: Vec::new(),
        };
        assert_eq!(more.words(12), "12 more lines below");
        assert_eq!(more.words(1), "1 more line below");
        assert_eq!(more.words(0), "No more below");
    }

    #[test]
    fn what_it_says_does_not_come_and_go() {
        let room = px(30.0);
        // A body `over` too tall for the card: it settles, whichever way it was before.
        for over in [-100.0_f32, -1.0, 0.0, 1.0, 15.0, 30.0, 31.0, 500.0] {
            for before in [false, true] {
                let mut tells = before;
                for _ in 0..4 {
                    let most = px(over) + if tells { room } else { px(0.0) };
                    tells = is_to_tell(most.max(px(0.0)), tells, room);
                }
                assert_eq!(tells, over > 0.5, "{over} {before}");
            }
        }
    }
}
