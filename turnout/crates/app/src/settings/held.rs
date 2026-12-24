//! Keeps the text size that was picked under the pointer. Another text size makes everything over
//! the choice taller or shorter, which would move it away from under the hand that is trying the
//! sizes one after the other.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    point, px, AnyElement, App, Bounds, Element, ElementId, GlobalElementId,
    InspectorElementId, IntoElement, LayoutId, Pixels, ScrollHandle, Window,
};

/// The room over and under the page, in px whatever the text size.
pub(super) const PAD: Pixels = px(32.0);

/// Where a press was: how far down the window, and which share of the choice was over it.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Press {
    y: Pixels,
    share: f32,
}

/// Where the choice is, and what keeps it there.
#[derive(Debug, Default)]
pub(crate) struct Hold {
    press: Cell<Option<Press>>,
    laid_out: Cell<Option<LayoutId>>,
    drawn: Cell<Bounds<Pixels>>,
    room: Cell<Room>,
}

/// Free room over and under the page, without which it couldn't be scrolled to where it is held.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct Room {
    pub over: Pixels,
    pub under: Pixels,
}

impl Hold {
    /// Something is about to change the page's heights: what is at `y` of the choice stays there.
    pub(crate) fn hold(&self, y: Pixels) {
        let drawn = self.drawn.get();
        if drawn.size.height > px(0.0) {
            let share = ((y - drawn.top()) / drawn.size.height).clamp(0.0, 1.0);
            self.press.set(Some(Press { y, share }));
        }
    }

    /// Lets go, as for another page.
    pub(super) fn let_go(&self) {
        self.press.set(None);
        self.room.set(Room::default());
    }

    pub(crate) fn room(&self) -> Room {
        self.room.get()
    }

    /// Where the choice was drawn last.
    #[cfg(test)]
    pub(crate) fn drawn(&self) -> Bounds<Pixels> {
        self.drawn.get()
    }
}

/// How far the page is to be scrolled, and the free room it takes, for it to be at `y` under the
/// view's top edge (more than nothing further down), when it is `tall` without free room in a
/// view `view` tall.
fn placed(y: Pixels, tall: Pixels, view: Pixels) -> (Pixels, Room) {
    let over = y.max(px(0.0));
    let scrolled = y - over;
    let under = if scrolled < px(0.0) { (view - scrolled - tall).max(px(0.0)) } else { px(0.0) };
    (scrolled, Room { over, under })
}

/// `choice`, which is what [`Hold`] holds.
pub(super) fn choice(choice: impl IntoElement, hold: &Rc<Hold>) -> impl IntoElement {
    Held { child: choice.into_any_element(), hold: hold.clone(), page: None }
}

/// All of the page that `scroll` scrolls, with the choice somewhere in it. In the frame that has
/// the new sizes it is drawn where it has to be; the ones after find it scrolled there.
pub(super) fn page(page: impl IntoElement, hold: &Rc<Hold>, scroll: &ScrollHandle) -> impl IntoElement {
    Held { child: page.into_any_element(), hold: hold.clone(), page: Some(scroll.clone()) }
}

struct Held {
    child: AnyElement,
    hold: Rc<Hold>,
    /// Set for the page, not for the choice.
    page: Option<ScrollHandle>,
}

impl Held {
    /// How far off the page is, once the choice's new place in it is known.
    fn off(&self, scroll: &ScrollHandle, page: Bounds<Pixels>, window: &mut Window) -> Option<Pixels> {
        let press = self.hold.press.take()?;
        let choice = window.layout_bounds(self.hold.laid_out.get()?);
        let off = press.y - choice.top() - choice.size.height * press.share;
        let off = window.pixel_snap(off);
        let view = scroll.bounds();
        let y = page.top() + off - PAD - view.top();
        let (scrolled, room) = placed(y, page.size.height + PAD * 2.0, view.size.height);
        scroll.set_offset(point(scroll.offset().x, scrolled));
        self.hold.room.set(room);
        window.on_next_frame(|window, _| window.refresh());
        Some(off)
    }
}

impl Element for Held {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let id = self.child.request_layout(window, cx);
        if self.page.is_none() {
            self.hold.laid_out.set(Some(id));
        }
        (id, ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let off = match &self.page {
            Some(scroll) => self.off(scroll, bounds, window).unwrap_or_default(),
            None => {
                self.hold.drawn.set(bounds);
                px(0.0)
            }
        };
        window.with_element_offset(point(px(0.0), off), |window| {
            self.child.prepaint(window, cx);
        });
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        (): &mut (),
        (): &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_can_be_scrolled_to_wherever_it_is_held() {
        let at = |y, tall, view| placed(px(y), px(tall), px(view));
        assert_eq!(at(0.0, 500.0, 800.0), (px(0.0), Room::default()), "as it always is");
        for (y, tall, view) in [(-40.0, 500.0, 800.0), (-40.0, 900.0, 800.0), (-200.0, 900.0, 800.0), (30.0, 500.0, 800.0), (30.0, 900.0, 800.0)] {
            let (scrolled, room) = at(y, tall, view);
            assert_eq!(room.over + scrolled, px(y), "it is where it is held");
            let most = (px(tall) + room.over + room.under - px(view)).max(px(0.0));
            assert!(scrolled <= px(0.0) && scrolled >= -most, "{y} {tall} {view}: {scrolled:?} of {most:?}");
        }
    }
}
