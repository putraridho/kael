//! Where a menu and its submenu float: above the button, beside the row, always wholly inside
//! the window. The arithmetic is plain functions over measured boxes; [`floating`] is the
//! element that measures its content and puts it there in the same frame, so nothing is ever
//! drawn in one place and then moved to another.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    canvas, point, prelude::*, px, AnyElement, App, Bounds, Corners, Display, Element, ElementId,
    GlobalElementId, InspectorElementId, IntoElement, LayoutId, Pixels, Point, Position, Size,
    Style, Window,
};

use crate::theme::Radius;
use crate::ui::elevation;

/// The room kept between what floats and the window's edges.
pub(crate) const MARGIN: Pixels = px(8.0);

/// The gap between a menu and its button, and between a submenu and its menu.
pub(crate) const GAP: Pixels = px(6.0);

/// The box something was last drawn in, for what is placed by it.
pub(crate) type Measured = Rc<Cell<Bounds<Pixels>>>;

/// Lies over its parent, unseen, and notes where that is drawn in `at`. What lies over a parent
/// lies within its border, so one with a border `border` wide is that much larger.
pub(crate) fn noted(at: &Measured, border: Pixels) -> impl IntoElement {
    let at = at.clone();
    canvas(
        move |inside, _, _| at.set(inside.dilate(border)),
        |_, _, _, _| {},
    )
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

/// Where a menu of `size` goes for a `button` in the middle of a page: under it, their right edges
/// in line, or over it where the window ends before. It is always wholly inside the window.
pub(crate) fn dropped(
    button: Bounds<Pixels>,
    size: Size<Pixels>,
    window: Size<Pixels>,
) -> Point<Pixels> {
    let under = button.bottom() + GAP;
    let over = button.top() - GAP - size.height;
    let last = window.height - MARGIN - size.height;
    let y = if under > last && over >= MARGIN { over } else { under };
    let y = y.min(last).max(MARGIN);
    let far = (window.width - MARGIN - size.width).max(MARGIN);
    point((button.right() - size.width).clamp(MARGIN, far), y)
}

/// How wide a submenu of the menu spanning `menu` (left, right) is, and whether it lies over the
/// menu: `most`, or what the roomier side has. With less than `least` there it goes over the
/// menu, from `names`, where the rows' names end, on.
pub(crate) fn width_beside(
    menu: (Pixels, Pixels),
    names: Pixels,
    least: Pixels,
    most: Pixels,
    window: Size<Pixels>,
) -> (Pixels, bool) {
    let (left, right) = (menu.0, window.width - menu.1);
    let room = left.max(right) - GAP - MARGIN;
    if room >= least.min(most) {
        return (room.min(most), false);
    }
    ((window.width - MARGIN - names).max(least).min(most), true)
}

/// Where a submenu of `size` goes beside `row` of the menu `menu`. Its own rows start `tops`
/// below its top, and one of them is level with `row`: the first, or the first with which it
/// doesn't reach below the menu, over the message box's buttons. It opens to the right, else to
/// the left; with room on neither side it lies over the menu's right part.
pub(crate) fn beside(
    row: Bounds<Pixels>,
    menu: Bounds<Pixels>,
    size: Size<Pixels>,
    tops: &[Pixels],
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
    // Half a pixel is lost in the sums, not on the screen.
    let lowest = menu.bottom() - size.height + px(0.5);
    let mut level = tops.iter().map(|top| row.top() - *top);
    let y = level.clone().find(|y| *y <= lowest).or(level.next_back());
    let end = window.height - MARGIN - size.height;
    point(x.max(MARGIN), y.unwrap_or(row.top()).min(end).max(MARGIN))
}

/// Where a tooltip of `size` goes for `button`: right under it, or over it where the window ends
/// before, but never on it.
pub(crate) fn off(
    button: Bounds<Pixels>,
    size: Size<Pixels>,
    window: Size<Pixels>,
) -> Point<Pixels> {
    const NEAR: Pixels = px(3.0);
    /// Over it, where room is short.
    const NEARER: Pixels = px(1.0);
    let under = button.bottom() + NEAR;
    let y = if under + size.height <= window.height {
        under
    } else {
        button.top() - NEARER - size.height
    };
    point(left_over(button, size.width, window), y)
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
        after: None,
    }
}

/// Where content of a size goes.
type Place = Box<dyn FnOnce(Size<Pixels>, &Window) -> Point<Pixels>>;

/// See [`floating`].
pub(crate) struct Floating {
    child: AnyElement,
    measured: Measured,
    at: Option<Place>,
    /// What is placed by it, and whether that lies over it.
    after: Option<(AnyElement, bool)>,
}

impl Floating {
    /// With another one that is placed by this one's box, and lies `over` it or beside it. Beside
    /// it the shadows of both are drawn first, this one's here, not by itself, so that neither
    /// falls on the other.
    pub(crate) fn then(mut self, next: Option<Floating>, over: bool) -> Self {
        self.after = next.map(|next| (next.into_any_element(), over));
        self
    }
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
        let after = self.after.as_mut();
        let after = after.map(|(next, _)| next.request_layout(window, cx));
        let style = Style {
            position: Position::Absolute,
            display: Display::Flex,
            ..Style::default()
        };
        let all = [child].into_iter().chain(after);
        (window.request_layout(style, all, cx), child)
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
        if let Some((next, _)) = &mut self.after {
            next.prepaint(window, cx);
        }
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
        let mut after = self.after.as_mut();
        if let Some((next, _)) = after.take_if(|(_, over)| !*over) {
            let corners = Corners::all(Radius::CONTROL);
            window.paint_drop_shadows(self.measured.get(), corners, &elevation());
            next.paint(window, cx);
        }
        self.child.paint(window, cx);
        if let Some((next, _)) = after {
            next.paint(window, cx);
        }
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

    /// Where the rows of a submenu start: the first, a hairline, and more.
    const TOPS: [Pixels; 8] = [
        px(5.0),
        px(40.0),
        px(66.0),
        px(92.0),
        px(118.0),
        px(144.0),
        px(170.0),
        px(196.0),
    ];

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
    fn a_menu_drops_under_its_button_wherever_the_window_has_room() {
        let menu = size(px(200.0), px(150.0));
        let window = size(px(800.0), px(600.0));
        let at = |x, y| dropped(rect(x, y, 120.0, 28.0), menu, window);
        assert_eq!(at(600.0, 300.0), point(px(520.0), px(334.0)));
        assert_eq!(at(600.0, 500.0), point(px(520.0), px(344.0)), "over it");
        assert_eq!(at(20.0, 300.0).x, MARGIN);
        for y in [-40.0, 20.0, 120.0, 400.0, 560.0, 620.0] {
            for tall in [150.0, 330.0, 580.0] {
                let at = dropped(rect(600.0, y, 120.0, 28.0), size(px(200.0), px(tall)), window);
                assert!(at.y >= MARGIN && at.y + px(tall) <= window.height - MARGIN, "{y} {tall}: {at:?}");
            }
        }
    }

    #[test]
    fn a_row_of_the_submenu_is_level_with_its_row() {
        let window = size(px(1280.0), px(820.0));
        let menu = rect(300.0, 454.0, 280.0, 300.0);
        let row = rect(305.0, 560.0, 270.0, 26.0);
        let at = |tall: f32| beside(row, menu, size(px(280.0), px(tall)), &TOPS, window);
        assert_eq!(at(120.0), point(px(586.0), px(555.0)));
        // They would reach below the menu: up, until another row is level with it.
        for tall in [210.0, 240.0, 290.0, 300.0] {
            let y = at(tall).y;
            assert!(y + px(tall) <= menu.bottom());
            assert!(TOPS.iter().any(|top| y + *top == row.top()), "{tall}: {y}");
        }
        assert_eq!(at(210.0).y, px(520.0));
    }

    #[test]
    fn a_submenu_flips_then_lies_over_the_menu() {
        let sub = size(px(200.0), px(120.0));
        let row = rect(305.0, 560.0, 270.0, 26.0);
        let menu = rect(300.0, 454.0, 280.0, 300.0);
        let flipped = beside(row, menu, sub, &TOPS, size(px(640.0), px(820.0)));
        assert_eq!(flipped.x, px(94.0), "left of the menu, a gap between");
        let menu = rect(40.0, 454.0, 280.0, 300.0);
        let over = beside(row, menu, sub, &TOPS, size(px(400.0), px(820.0)));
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
                    let across = (menu.left(), menu.right());
                    let names = menu.left() + px(110.0);
                    let (wide, _) = width_beside(across, names, px(180.0), px(280.0), window);
                    for tall in [60.0_f32, 200.0, 290.0] {
                        let sub = size(wide, px(tall.min(height as f32 - 16.0)));
                        for row in [0.0, 100.0, 250.0] {
                            let row = rect(left + 5.0, f32::from(menu.top()) + row, 270.0, 26.0);
                            let at = beside(row, menu, sub, &TOPS, window);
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
    fn a_submenu_narrows_to_the_room_beside_the_menu_then_goes_over_it() {
        let menu = (px(45.0), px(345.0));
        let wide = |most: f32, window: f32| {
            let window = size(px(window), px(600.0));
            width_beside(menu, px(155.0), px(180.0), px(most), window)
        };
        assert_eq!(wide(300.0, 640.0), (px(281.0), false));
        assert_eq!(wide(240.0, 640.0), (px(240.0), false));
        assert_eq!(wide(300.0, 500.0), (px(300.0), true));
        assert_eq!(wide(400.0, 500.0), (px(337.0), true), "the names in sight");
        assert_eq!(wide(300.0, 330.0), (px(180.0), true));
    }

    #[test]
    fn a_tooltip_never_lies_on_its_button() {
        let button = rect(60.0, 560.0, 200.0, 28.0);
        let window = |tall: f32| size(px(640.0), px(tall));
        let line = size(px(400.0), px(29.0));
        assert_eq!(off(button, line, window(620.0)), point(px(60.0), px(591.0)));
        assert_eq!(off(button, line, window(619.0)), point(px(60.0), px(530.0)));
        let long = size(px(600.0), px(48.0));
        assert_eq!(off(button, long, window(620.0)), point(px(32.0), px(511.0)));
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
