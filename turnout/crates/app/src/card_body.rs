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
    tells: Rc<Cell<bool>>,
}

/// What a card has more of, further down.
pub struct More {
    /// One of it: "line".
    pub one: &'static str,
    /// The height of each, with the gap to the next.
    pub each: Pixels,
    /// What the body has under the last one.
    pub under: Pixels,
    /// How many there are, if that is known.
    pub count: Option<usize>,
}

impl More {
    /// How many there are in the lowest `hidden` of the body, one that shows only in part among
    /// them.
    fn below(&self, hidden: Pixels) -> usize {
        /// A line has this much air at its foot.
        const AIR: f32 = 0.1;
        let below = ((hidden - self.under) / self.each - AIR).ceil().max(0.0) as usize;
        self.count.map_or(below, |count| below.min(count))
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
        self.tells.get()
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
    pub(crate) fn body(&self, pieces: Vec<AnyElement>, more: &More, t: Type) -> Div {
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
        // Only once it's laid out is it known what fits: the next frame has it right.
        let (after, told) = (self.handle.clone(), self.tells.clone());
        let check = canvas(
            move |_, window, _| {
                let most = after.max_offset().y;
                let tell = is_to_tell(most, tells, room);
                let moved = (most + after.offset().y - hidden).abs() > px(0.5);
                if tell != tells || (tell && moved) {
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
            .children(tells.then(|| self.mark(t)))
            .child(check.absolute().size_0());
        let body = div().flex().flex_col().min_h_0().child(list);
        if !tells {
            return body;
        }
        let below = more.below(hidden - RING);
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
                .child(more.words(below)),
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
        let more = More {
            one: "line",
            each: px(18.0),
            under: px(17.0),
            count: None,
        };
        let below = |hidden: f32| more.words(more.below(px(hidden)));
        assert_eq!(below(17.0 + 18.0 * 12.0), "12 more lines below");
        assert_eq!(below(17.0 + 18.0 * 11.5), "12 more lines below");
        assert_eq!(below(17.0 + 18.0), "1 more line below");
        assert_eq!(
            below(17.0 + 6.0),
            "1 more line below",
            "cut through its letters"
        );
        assert_eq!(below(17.0), "No more below", "only the box's edge is left");
        assert_eq!(below(0.0), "No more below");
        let choices = More {
            count: Some(3),
            ..more
        };
        assert_eq!(choices.below(px(1000.0)), 3, "the question isn't a choice");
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
