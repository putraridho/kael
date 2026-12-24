//! The edges of a page that goes on past what shows of it: over it a line, with what is by it
//! fading out, and under it the words that say so.

use gpui::{
    canvas, div, fill, linear_color_stop, linear_gradient, point, prelude::*, px, size, AnyElement,
    AvailableSpace, Bounds, Hsla, Pixels, ScrollHandle, Stateful, Div,
};

use super::held::{Room, PAD};
use crate::focus::Scrolls;
use crate::icon::Icon;
use crate::theme::{Palette, Type};
use crate::window::PageDown;

/// How far in the page fades at its upper edge.
const FADES: Pixels = px(28.0);

/// How high the words at the lower edge are, at the default text size.
const SAYS: f32 = 28.0;

/// Whether some of the page is over what `scroll` shows of it, and under it. The free `room` around
/// it is none of it.
pub(crate) fn beyond(scroll: &ScrollHandle, room: Room) -> (bool, bool) {
    let (y, most) = (scroll.offset().y, scroll.max_offset().y);
    (-y > PAD + room.over, most + y > PAD + room.under)
}

/// The page, for what has to be scrolled into view: the words at the lower edge hide what is under
/// them.
#[derive(Clone)]
pub(super) struct PageScroll(pub ScrollHandle, pub Type);

impl Scrolls for PageScroll {
    fn view(&self) -> Bounds<Pixels> {
        let mut view = self.0.bounds();
        view.size.height -= self.1.len(SAYS);
        view
    }

    fn offset(&self) -> Pixels {
        self.0.offset().y
    }

    fn nudge(&self, by: Pixels) {
        self.0.nudge(by);
    }
}

/// The words at the lower edge. A press on them goes on reading, rather than to what is under them.
fn more_below(t: Type) -> Stateful<Div> {
    div()
        .id("more-below")
        .flex()
        .items_center()
        .justify_center()
        .gap(t.len(6.0))
        .w_full()
        .h(t.len(SAYS))
        .border_t_1()
        .border_color(Palette::faint())
        .bg(Palette::bg())
        .text_size(t.small())
        .text_color(Palette::text2())
        .cursor_pointer()
        .block_mouse_except_scroll()
        .on_click(|_, window, cx| window.dispatch_action(Box::new(PageDown), cx))
        .child(Icon::ArrowDown.view(t.small(), Palette::text2()))
        .child("More below")
}

/// Lies over what `scroll` scrolls and marks the edges past which there is more. It is drawn after
/// it, so it says what is so in the same frame.
pub(crate) fn edges(scroll: &ScrollHandle, room: Room, t: Type) -> impl IntoElement {
    let scroll = scroll.clone();
    canvas(
        move |view, window, cx| {
            let (over, under) = beyond(&scroll, room);
            let words = under.then(|| {
                let mut words: AnyElement = more_below(t).into_any_element();
                let space = view.size.map(AvailableSpace::Definite);
                let tall = words.layout_as_root(space, window, cx).height;
                words.prepaint_at(point(view.left(), view.bottom() - tall), window, cx);
                words
            });
            (over, words)
        },
        |view, (over, words), window, cx| {
            if over {
                let ground = Hsla::from(Palette::bg());
                let strip = |height| Bounds { origin: view.origin, size: size(view.size.width, height) };
                let (from, to) = (linear_color_stop(ground, 0.0), linear_color_stop(ground.alpha(0.0), 1.0));
                window.paint_quad(fill(strip(FADES), linear_gradient(180.0, from, to)));
                window.paint_quad(fill(strip(px(1.0)), Palette::faint()));
            }
            if let Some(mut words) = words {
                words.paint(window, cx);
            }
        },
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}
