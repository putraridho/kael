//! Page Up and Page Down (Fn-Up and Fn-Down on a Mac keyboard): a screenful up or down in the
//! view in the middle of the window, wherever the keyboard is.

/// How much of a screenful one press moves, so a line or two of what was in view stays in view.
const KEEP: f64 = 0.88;

/// At the least this much stays, a line of the largest text and more, so that in a low view (a
/// card's) no line is cut at the bottom and then at the top.
const STAYS: f64 = 40.0;

/// How far one press goes in a view `height` tall.
pub(crate) fn step(height: f64) -> f64 {
    (height * KEEP)
        .min(height - STAYS)
        .max(height * 0.4)
        .max(1.0)
}

/// The scroll offset one press of Page Up or Page Down leaves: `offset` is the view's offset (0
/// at the top, negative further down), `most` how far it can scroll and `height` how tall it is,
/// all in pixels. It stops at the top and at the end.
pub(crate) fn paged(offset: f32, most: f32, height: f32, down: bool) -> f32 {
    let step = step(f64::from(height)) as f32;
    let next = if down { offset - step } else { offset + step };
    next.clamp(-most.max(0.0), 0.0)
}

#[cfg(test)]
mod tests {
    use super::paged;

    #[test]
    fn a_press_moves_most_of_a_screen() {
        assert_eq!(paged(0.0, 2000.0, 500.0, true), -440.0);
        assert_eq!(paged(-880.0, 2000.0, 500.0, false), -440.0);
    }

    #[test]
    fn a_line_cut_at_the_foot_of_a_low_view_is_whole_after_a_press() {
        assert_eq!(paged(0.0, 2000.0, 100.0, true), -60.0);
        assert_eq!(paged(0.0, 2000.0, 60.0, true), -24.0, "it still moves on");
    }

    #[test]
    fn it_stops_at_the_top_and_the_end() {
        assert_eq!(paged(-100.0, 2000.0, 500.0, false), 0.0);
        assert_eq!(paged(-1900.0, 2000.0, 500.0, true), -2000.0);
    }

    #[test]
    fn a_view_with_nothing_to_scroll_stays_put() {
        assert_eq!(paged(0.0, 0.0, 500.0, true), 0.0);
        assert_eq!(paged(0.0, -5.0, 500.0, false), 0.0);
    }
}
