//! The row under the message, and what its one button shows: a mark, the model and the mode (and
//! the effort), and a small chevron. Where the window is narrow, what stands beside the button
//! gives way first ([`Bar`]), then the label itself ([`SteerLabel`]). Both settle it once they
//! know their room, in the frame they're drawn in, so nothing jumps after.

use gpui::{
    point, px, relative, size, AnyElement, App, AvailableSpace, Bounds, Element, ElementId,
    GlobalElementId, InspectorElementId, IntoElement, LayoutId, Pixels, ShapedLine, SharedString,
    Style, TextRun, Window,
};
use turnout_core::domain::steer_menu::Words;

use crate::theme::Type;

/// A model's name is never longer than this on the button, however much room there is.
const NAME_AT_MOST: f32 = 220.0;

/// A name shorter than this says too little: what is beside the button goes first, then the
/// effort.
const NAME_SHORT: f32 = 84.0;

/// And under this it says nothing: then the mode stands alone. Only a window forced narrower
/// than Turnout allows gets there.
const NAME_AT_LEAST: f32 = 24.0;

/// The label's parts, as wide as each is in full.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Widths {
    name: Pixels,
    /// The mode with the dot before it.
    mode: Pixels,
    /// The effort with the dot before it; nothing without one.
    effort: Pixels,
}

/// What shows of the label.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Fitted {
    /// The room the model's name gets; `None`: the mode stands alone.
    name: Option<Pixels>,
    effort: bool,
}

/// What shows in `room`: all of it if it fits. Else the name is shortened, then the effort goes,
/// then the name. The mode is never given up for them, since it says what the AI may do unasked.
fn fitted(room: Pixels, w: Widths, short: Pixels, least: Pixels) -> Fitted {
    let with = room - w.mode - w.effort;
    let without = room - w.mode;
    if with >= w.name.min(short) {
        Fitted {
            name: Some(with.min(w.name)),
            effort: true,
        }
    } else if without >= w.name.min(least) {
        Fitted {
            name: Some(without.min(w.name)),
            effort: false,
        }
    } else {
        Fitted {
            name: None,
            effort: false,
        }
    }
}

/// The label.
pub(crate) struct SteerLabel {
    lead: AnyElement,
    words: Words,
    tail: AnyElement,
    t: Type,
}

impl SteerLabel {
    /// `lead` before `words` and `tail` after them: a mark the size of an icon, and a chevron
    /// the size of small text.
    pub(crate) fn new(
        lead: impl IntoElement,
        words: Words,
        tail: impl IntoElement,
        t: Type,
    ) -> Self {
        Self {
            lead: lead.into_any_element(),
            words,
            tail: tail.into_any_element(),
            t,
        }
    }

    /// The parts' texts: the name, then the mode and the effort with their dots.
    fn texts(&self) -> (SharedString, String, String) {
        (
            self.words.model.clone().into(),
            format!(" \u{b7} {}", self.words.mode),
            self.words
                .effort
                .map_or(String::new(), |e| format!(" \u{b7} {e}")),
        )
    }

    fn widths(&self, window: &Window) -> Widths {
        let (name, mode, effort) = self.texts();
        Widths {
            name: name_width(name, self.t, window),
            mode: shape(mode.into(), self.t, window).width(),
            effort: shape(effort.into(), self.t, window).width(),
        }
    }

    /// What the mark and the chevron take, each with its gap.
    fn ends(&self) -> (Pixels, Pixels) {
        let gap = self.t.len(6.0);
        (self.t.icon() + gap, self.t.small() + gap)
    }
}

fn run(len: usize, window: &Window) -> TextRun {
    let style = window.text_style();
    TextRun {
        len,
        font: style.font(),
        color: style.color,
        background_color: None,
        underline: None,
        strikethrough: None,
    }
}

/// `text` on one line, in the small text of a button.
fn shape(text: SharedString, t: Type, window: &Window) -> ShapedLine {
    let run = run(text.len(), window);
    window
        .text_system()
        .shape_line(text, t.small(), &[run], None)
}

/// How wide a model's name is on the button when it isn't short of room.
fn name_width(name: SharedString, t: Type, window: &Window) -> Pixels {
    shape(name, t, window).width().min(t.len(NAME_AT_MOST))
}

/// `text` cut to `room` with an ellipsis, or whole when it fits.
fn cut(text: SharedString, room: Pixels, t: Type, window: &Window) -> SharedString {
    if shape(text.clone(), t, window).width() <= room + px(0.5) {
        return text;
    }
    // Shaped, not summed up letter by letter, so what is left really fits.
    let mut kept = text.to_string();
    loop {
        kept.pop();
        let shorter = SharedString::from(format!("{}\u{2026}", kept.trim_end_matches([' ', '-'])));
        if kept.is_empty() || shape(shorter.clone(), t, window).width() <= room {
            return shorter;
        }
    }
}

impl Element for SteerLabel {
    type RequestLayoutState = Widths;
    type PrepaintState = (ShapedLine, Pixels, bool);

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
    ) -> (LayoutId, Widths) {
        let w = self.widths(window);
        let (lead, tail) = self.ends();
        let mut style = Style {
            flex_shrink: 1.0,
            ..Style::default()
        };
        // A pixel over, so that rounding never costs a letter.
        style.size.width = (lead + w.name + w.mode + w.effort + tail + px(1.0)).into();
        style.size.height = relative(1.0).into();
        style.min_size.width = px(0.0).into();
        (window.request_layout(style, None, cx), w)
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        w: &mut Widths,
        window: &mut Window,
        cx: &mut App,
    ) -> (ShapedLine, Pixels, bool) {
        let (lead, tail) = self.ends();
        let (name, mode, effort) = self.texts();
        let room = bounds.size.width - lead - tail;
        let fit = fitted(room, *w, self.t.len(NAME_SHORT), self.t.len(NAME_AT_LEAST));
        let mut marked = true;
        let text = match fit.name {
            Some(name_room) => {
                let name = cut(name, name_room, self.t, window);
                format!("{name}{mode}{}", if fit.effort { &effort } else { "" }).into()
            }
            None => {
                let mode = SharedString::from(self.words.mode);
                // Even the mark goes before the mode does.
                marked = shape(mode.clone(), self.t, window).width() <= room;
                cut(
                    mode,
                    if marked { room } else { room + lead },
                    self.t,
                    window,
                )
            }
        };
        let line = shape(text, self.t, window);
        let from = bounds.left() + if marked { lead } else { px(0.0) };
        let mut put = |el: &mut AnyElement, x: Pixels, side: Pixels| {
            let space = size(
                AvailableSpace::Definite(side),
                AvailableSpace::Definite(side),
            );
            el.layout_as_root(space, window, cx);
            let y = bounds.top() + (bounds.size.height - side) / 2.0;
            el.prepaint_at(window.pixel_snap_point(point(x, y)), window, cx);
        };
        if marked {
            put(&mut self.lead, bounds.left(), self.t.icon());
        }
        let after = from + line.width() + self.t.len(6.0);
        put(&mut self.tail, after, self.t.small());
        (line, from, marked)
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Widths,
        (line, from, marked): &mut (ShapedLine, Pixels, bool),
        window: &mut Window,
        cx: &mut App,
    ) {
        if *marked {
            self.lead.paint(window, cx);
        }
        let _ = line.paint(
            point(*from, bounds.top()),
            bounds.size.height,
            gpui::TextAlign::Left,
            None,
            window,
            cx,
        );
        self.tail.paint(window, cx);
    }
}

/// The row under the message: the button at the left, the rest after it.
pub(crate) struct Bar {
    button: AnyElement,
    /// The model's name on the button, which may be shortened a little before anything goes.
    name: SharedString,
    beside: Vec<Beside>,
    t: Type,
}

/// What may stand beside the button.
pub(crate) struct Beside {
    /// As wide as the button leaves room for, whatever shows just now. Not drawn.
    pub(crate) least: AnyElement,
    /// What is drawn, in full and then with ever less of it.
    pub(crate) shown: Vec<AnyElement>,
}

/// Which of the rests, `least` wide each, stands beside a button `button` wide, and how wide the
/// button is then: the first that leaves it `short`, else the last.
fn settled(room: Pixels, button: Pixels, short: Pixels, least: &[Pixels]) -> (usize, Pixels) {
    let fits = least.iter().position(|least| short <= room - *least);
    let at = fits.unwrap_or(least.len().saturating_sub(1));
    let left = room - least.get(at).copied().unwrap_or_default();
    (at, button.min(left).max(px(0.0)))
}

impl Bar {
    pub(crate) fn new(
        button: impl IntoElement,
        name: String,
        beside: Vec<Beside>,
        t: Type,
    ) -> Self {
        Self {
            button: button.into_any_element(),
            name: name.into(),
            beside,
            t,
        }
    }
}

impl Element for Bar {
    type RequestLayoutState = ();
    /// What shows beside the button.
    type PrepaintState = Option<AnyElement>;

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
    ) -> (LayoutId, ()) {
        let mut style = Style::default();
        style.size.width = relative(1.0).into();
        style.size.height = self.t.control().into();
        (window.request_layout(style, None, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Option<AnyElement> {
        let tall = AvailableSpace::Definite(bounds.size.height);
        let full = size(AvailableSpace::MaxContent, tall);
        let gap = self.t.len(6.0);
        let button = self.button.layout_as_root(full, window, cx).width;
        let name = name_width(self.name.clone(), self.t, window);
        let short = button - name + name.min(self.t.len(NAME_SHORT));
        let room = bounds.size.width - gap;
        let least = self.beside.iter_mut();
        let least: Vec<Pixels> = least
            .map(|beside| beside.least.layout_as_root(full, window, cx).width)
            .collect();
        let (at, wide) = settled(room, button, short, &least);
        let within = |wide: Pixels| size(AvailableSpace::Definite(wide), tall);
        self.button.layout_as_root(within(wide), window, cx);
        self.button.prepaint_at(bounds.origin, window, cx);
        let mut shown = std::mem::take(&mut self.beside.get_mut(at)?.shown);
        let fits = shown
            .iter_mut()
            .position(|rest| rest.layout_as_root(full, window, cx).width <= room - wide);
        let last = shown.len().checked_sub(1)?;
        let mut rest = shown.swap_remove(fits.unwrap_or(last));
        rest.layout_as_root(within(room - wide), window, cx);
        rest.prepaint_at(bounds.origin + point(wide + gap, px(0.0)), window, cx);
        Some(rest)
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        rest: &mut Option<AnyElement>,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.button.paint(window, cx);
        if let Some(rest) = rest {
            rest.paint(window, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: Widths = Widths {
        name: px(200.0),
        mode: px(60.0),
        effort: px(40.0),
    };

    fn fit(room: f32) -> (Option<f32>, bool) {
        let f = fitted(px(room), W, px(84.0), px(24.0));
        (f.name.map(f32::from), f.effort)
    }

    #[test]
    fn the_name_gives_way_then_the_effort_and_the_mode_never() {
        assert_eq!(fit(400.0), (Some(200.0), true));
        assert_eq!(fit(300.0), (Some(200.0), true));
        assert_eq!(fit(200.0), (Some(100.0), true));
        assert_eq!(fit(184.0), (Some(84.0), true));
        assert_eq!(
            fit(183.0),
            (Some(123.0), false),
            "the effort's room goes to the name"
        );
        assert_eq!(fit(84.0), (Some(24.0), false));
        assert_eq!(fit(83.0), (None, false));
        assert_eq!(fit(10.0), (None, false));
    }

    #[test]
    fn a_short_name_is_never_cut_for_the_effort() {
        let w = Widths {
            name: px(40.0),
            ..W
        };
        let at = |room: f32| fitted(px(room), w, px(84.0), px(24.0));
        assert_eq!(at(140.0).name, Some(px(40.0)));
        assert!(at(140.0).effort && !at(139.0).effort);
        assert_eq!(at(139.0).name, Some(px(40.0)));
    }

    #[test]
    fn what_is_beside_the_button_gives_way_before_the_name_is_short() {
        let at = |room: f32| {
            let (at, wide) = settled(px(room), px(300.0), px(180.0), &[px(150.0), px(120.0)]);
            (at, f32::from(wide))
        };
        assert_eq!(at(500.0), (0, 300.0));
        assert_eq!(at(400.0), (0, 250.0), "the name gives way a little first");
        assert_eq!(at(329.0), (1, 209.0));
        assert_eq!(at(200.0), (1, 80.0));
        assert_eq!(at(100.0), (1, 0.0));
    }
}
