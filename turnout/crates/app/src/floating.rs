//! Where a menu and its submenu float: above the button, beside the row, always wholly inside
//! the window. The arithmetic is plain functions over measured boxes; [`floating`] is the
//! element that measures its content and puts it there in the same frame, so nothing is ever
//! drawn in one place and then moved to another.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    canvas, point, prelude::*, px, AnyElement, App, Bounds, Display, Element, ElementId,
    GlobalElementId, InspectorElementId, IntoElement, LayoutId, Pixels, Point, Position, Size,
    Style, Window,
};

/// The room kept between what floats and the window's edges.
pub(crate) const MARGIN: Pixels = px(8.0);

/// The gap between a menu and its button, and between a submenu and its menu.
pub(crate) const GAP: Pixels = px(6.0);

/// The box something was last drawn in, for what is placed by it.
pub(crate) type Measured = Rc<Cell<Bounds<Pixels>>>;

/// Lies over its parent, unseen, and notes where that is drawn in `at`.
pub(crate) fn noted(at: &Measured) -> impl IntoElement {
    let at = at.clone();
    canvas(move |bounds, _, _| at.set(bounds), |_, _, _, _| {})
        .absolute()
        .top_0()
        .left_0()
        .size_full()
}

/// The left edge of a menu `width` wide over `button`: the button's own, or as far left as the
/// window needs.
pub(crate) fn left_over(button: Bounds<Pixels>, width: Pixels, window: Size<Pixels>) -> Pixels {
    button.left().min(window.width - MARGIN - width).max(MARGIN)
}

/// Where a menu of `size` goes above `button`.
pub(crate) fn above(
    button: Bounds<Pixels>,
    size: Size<Pixels>,
    window: Size<Pixels>,
) -> Point<Pixels> {
    point(
        left_over(button, size.width, window),
        (button.top() - GAP - size.height).max(MARGIN),
    )
}

/// How wide a submenu beside a menu spanning `menu` (left, right) is: `most`, or what the
/// roomier side has, but never under `least`.
pub(crate) fn width_beside(
    menu: (Pixels, Pixels),
    least: Pixels,
    most: Pixels,
    window: Size<Pixels>,
) -> Pixels {
    let (left, right) = (menu.0, window.width - menu.1);
    let room = left.max(right) - GAP - MARGIN;
    room.min(most).max(least)
}

/// Where a submenu of `size` goes beside `row` of the menu `menu`. Its first row, `inset` below
/// its top, is level with `row`. Where it would reach below the menu, over the message box's
/// buttons, it goes up by whole rows, so its rows stay level with `row`; one as tall as the menu
/// shares the menu's bottom edge. It opens to the right, else to the left; with room on neither
/// side it lies over the menu's right part, which leaves the rows' names in sight.
pub(crate) fn beside(
    row: Bounds<Pixels>,
    menu: Bounds<Pixels>,
    size: Size<Pixels>,
    inset: Pixels,
    window: Size<Pixels>,
) -> Point<Pixels> {
    let far = window.width - MARGIN - size.width;
    let (right, left) = (menu.right() + GAP, menu.left() - GAP - size.width);
    let x = if right <= far {
        right
    } else if left >= MARGIN {
        left
    } else {
        far
    };
    let level = row.top() - inset;
    let over = level + size.height - menu.bottom();
    let up = (over / row.size.height.max(px(1.0))).ceil().max(0.0);
    let mut y = level - row.size.height * up;
    if y < menu.top() {
        y = menu.bottom() - size.height;
    }
    let lowest = window.height - MARGIN - size.height;
    point(x.max(MARGIN), y.min(lowest).max(MARGIN))
}

/// Whether the pointer, now at `now`, is on its way from `from` (where it left the open
/// submenu's row) to that submenu: inside the triangle from there to the submenu's near corners.
/// The rows it crosses then don't take the submenu away.
pub(crate) fn heads_for(from: Point<Pixels>, now: Point<Pixels>, submenu: Bounds<Pixels>) -> bool {
    /// How far past the corners a hand may stray.
    const SLACK: Pixels = px(12.0);
    let near = if submenu.center().x > from.x {
        submenu.left()
    } else {
        submenu.right()
    };
    let way = near - from.x;
    if way == px(0.0) {
        return false;
    }
    let share = (now.x - from.x) / way;
    if share <= 0.0 {
        return false;
    }
    let share = share.min(1.0);
    let top = from.y + (submenu.top() - SLACK - from.y) * share;
    let bottom = from.y + (submenu.bottom() + SLACK - from.y) * share;
    (top..=bottom).contains(&now.y)
}

/// `child`, put where `at` says for its size, in window coordinates, and its box noted in
/// `measured`.
pub(crate) fn floating(
    child: impl IntoElement,
    measured: Measured,
    at: impl FnOnce(Size<Pixels>, &Window) -> Point<Pixels> + 'static,
) -> Floating {
    Floating {
        child: child.into_any_element(),
        measured,
        at: Some(Box::new(at)),
    }
}

/// Where content of a size goes.
type Place = Box<dyn FnOnce(Size<Pixels>, &Window) -> Point<Pixels>>;

/// See [`floating`].
pub(crate) struct Floating {
    child: AnyElement,
    measured: Measured,
    at: Option<Place>,
}

impl Element for Floating {
    type RequestLayoutState = LayoutId;
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, LayoutId) {
        let child = self.child.request_layout(window, cx);
        let style = Style {
            position: Position::Absolute,
            display: Display::Flex,
            ..Style::default()
        };
        (window.request_layout(style, [child], cx), child)
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        child: &mut LayoutId,
        window: &mut Window,
        cx: &mut App,
    ) {
        let size = window.layout_bounds(*child).size;
        let Some(at) = self.at.take() else {
            return;
        };
        // On whole device pixels, so its hairlines stay crisp.
        let origin = window.pixel_snap_point(at(size, window));
        self.measured.set(Bounds { origin, size });
        window.with_element_offset(origin - bounds.origin, |window| {
            self.child.prepaint(window, cx);
        });
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut LayoutId,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.child.paint(window, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::size;

    fn rect(x: f32, y: f32, w: f32, h: f32) -> Bounds<Pixels> {
        Bounds {
            origin: point(px(x), px(y)),
            size: size(px(w), px(h)),
        }
    }

    const INSET: Pixels = px(5.0);

    #[test]
    fn the_menu_sits_over_its_button_and_inside_the_window() {
        let button = rect(300.0, 760.0, 120.0, 28.0);
        let menu = size(px(280.0), px(300.0));
        let wide = size(px(1280.0), px(820.0));
        assert_eq!(above(button, menu, wide), point(px(300.0), px(454.0)));
        // Too narrow a window to share the button's left edge: moved left just enough.
        let narrow = size(px(500.0), px(820.0));
        assert_eq!(above(button, menu, narrow).x, px(212.0));
        // Too low a one: against the top.
        let low = rect(300.0, 200.0, 120.0, 28.0);
        assert_eq!(above(low, menu, wide).y, MARGIN);
    }

    #[test]
    fn a_submenu_is_level_with_its_row() {
        let window = size(px(1280.0), px(820.0));
        let menu = rect(300.0, 454.0, 280.0, 300.0);
        let row = rect(305.0, 560.0, 270.0, 26.0);
        let at = beside(row, menu, size(px(280.0), px(120.0)), INSET, window);
        assert_eq!(at, point(px(586.0), px(555.0)));
        // It would reach below the menu: up by whole rows, still level with one of its own.
        let at = beside(row, menu, size(px(280.0), px(210.0)), INSET, window);
        assert_eq!(at.y, px(529.0));
        // As tall as the menu: their bottom edges meet.
        let at = beside(row, menu, size(px(280.0), px(290.0)), INSET, window);
        assert_eq!(at.y, px(464.0));
    }

    #[test]
    fn a_submenu_flips_then_lies_over_the_menu() {
        let sub = size(px(200.0), px(120.0));
        let row = rect(305.0, 560.0, 270.0, 26.0);
        let menu = rect(300.0, 454.0, 280.0, 300.0);
        let flipped = beside(row, menu, sub, INSET, size(px(640.0), px(820.0)));
        assert_eq!(flipped.x, px(94.0), "left of the menu, a gap between");
        let menu = rect(40.0, 454.0, 280.0, 300.0);
        let over = beside(row, menu, sub, INSET, size(px(400.0), px(820.0)));
        assert_eq!(over.x, px(192.0), "against the window's right edge");
    }

    #[test]
    fn a_submenu_is_always_inside_the_window() {
        for width in (320..1400).step_by(40) {
            for height in (300..900).step_by(50) {
                let window = size(px(width as f32), px(height as f32));
                for left in [8.0, 45.0, 305.0] {
                    let button = rect(left, height as f32 - 60.0, 90.0, 28.0);
                    let menu_size = size(px(280.0), px(280.0_f32.min(height as f32 - 80.0)));
                    let menu = Bounds {
                        origin: above(button, menu_size, window),
                        size: menu_size,
                    };
                    let wide =
                        width_beside((menu.left(), menu.right()), px(180.0), px(280.0), window);
                    for tall in [60.0_f32, 200.0, 290.0] {
                        let sub = size(wide, px(tall.min(height as f32 - 16.0)));
                        for row in [0.0, 100.0, 250.0] {
                            let row = rect(left + 5.0, f32::from(menu.top()) + row, 270.0, 26.0);
                            let at = beside(row, menu, sub, INSET, window);
                            assert!(at.x >= MARGIN && at.y >= MARGIN, "{at:?} in {window:?}");
                            assert!(at.x + sub.width <= window.width - MARGIN, "{window:?}");
                            assert!(at.y + sub.height <= window.height - MARGIN, "{window:?}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_submenu_narrows_to_the_room_beside_the_menu() {
        let window = size(px(640.0), px(600.0));
        let menu = (px(45.0), px(345.0));
        assert_eq!(width_beside(menu, px(180.0), px(300.0), window), px(281.0));
        assert_eq!(width_beside(menu, px(180.0), px(240.0), window), px(240.0));
        let tight = size(px(400.0), px(600.0));
        assert_eq!(width_beside(menu, px(180.0), px(300.0), tight), px(180.0));
    }

    #[test]
    fn a_pointer_on_its_way_to_the_submenu_keeps_it() {
        let sub = rect(586.0, 400.0, 280.0, 300.0);
        let from = point(px(400.0), px(420.0));
        assert!(
            heads_for(from, point(px(440.0), px(460.0)), sub),
            "diagonal"
        );
        assert!(!heads_for(from, point(px(401.0), px(460.0)), sub), "down");
        assert!(!heads_for(from, point(px(380.0), px(430.0)), sub), "away");
        // To one on the left.
        let left = rect(20.0, 400.0, 280.0, 300.0);
        assert!(heads_for(from, point(px(360.0), px(460.0)), left));
        assert!(!heads_for(from, point(px(440.0), px(430.0)), left));
    }
}
