//! Turnout's shared pieces: buttons, key caps, menus, the usage ring and bar, status dots and
//! the +/- counts. Every screen builds from these, so a change to one shows everywhere.

use std::cell::Cell;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    div, point, prelude::*, px, Animation, AnimationElement, AnimationExt, AnyElement, App,
    BoxShadow, ClickEvent, Div, ElementId, FocusHandle, FontWeight, Hsla, Pixels,
    SharedString, SpringAnimation, SpringAnimationElement, SpringConfig, Stateful, Window,
};

use crate::card_body::{CardScroll, More};
use crate::icon::Icon;
use crate::theme::{face, Palette, Radius, Type};

/// How a button looks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Light fill, dark text: the one main action.
    Primary,
    /// Outlined.
    Secondary,
    /// Text only.
    Quiet,
    /// Outlined, red text: undoes or refuses.
    Danger,
    /// Amber fill: the yes to something that waits on the person.
    Needs,
}

/// A 28-high button with an optional icon and key cap.
pub struct Button {
    id: ElementId,
    label: SharedString,
    icon: Option<Icon>,
    key: Option<&'static str>,
    kind: Kind,
    disabled: bool,
    tip: Option<SharedString>,
    /// Why it is disabled.
    why_not: Option<SharedString>,
    icon_only: bool,
    wraps: bool,
    on_click: Option<OnClick>,
}

/// A button's fill, text colour and outline for its kind. A disabled button of any kind drops
/// its fill and colour to the faint grey, so it never looks pressable.
fn look(kind: Kind, disabled: bool) -> (Hsla, Hsla, Option<Hsla>) {
    let clear = gpui::transparent_black();
    if disabled {
        return match kind {
            Kind::Primary | Kind::Needs => (Palette::hover().into(), Palette::faint().into(), None),
            Kind::Secondary | Kind::Danger => {
                (clear, Palette::faint().into(), Some(Palette::line().into()))
            }
            Kind::Quiet => (clear, Palette::faint().into(), None),
        };
    }
    match kind {
        Kind::Primary => (Palette::text().into(), Palette::bg().into(), None),
        Kind::Secondary => (
            clear,
            Palette::text().into(),
            Some(Palette::line_strong().into()),
        ),
        Kind::Quiet => (clear, Palette::text2().into(), None),
        Kind::Danger => (
            clear,
            Palette::failed().into(),
            Some(Palette::line_strong().into()),
        ),
        Kind::Needs => (Palette::needs().into(), Palette::bg().into(), None),
    }
}

impl Button {
    /// A button.
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            icon: None,
            key: None,
            kind: Kind::Secondary,
            disabled: false,
            tip: None,
            why_not: None,
            icon_only: false,
            wraps: false,
            on_click: None,
        }
    }

    /// Its label takes as many lines as it needs where one is too narrow.
    pub fn wraps(mut self) -> Self {
        self.wraps = true;
        self
    }

    /// Only the icon, where there's no room for the label: that is its tooltip then.
    pub fn icon_only(mut self, icon_only: bool) -> Self {
        self.icon_only = icon_only;
        self
    }

    /// With a tooltip.
    pub fn tooltip(mut self, tip: impl Into<SharedString>) -> Self {
        self.tip = Some(tip.into());
        self
    }

    /// With an icon before the label.
    pub fn icon(mut self, icon: Icon) -> Self {
        self.icon = Some(icon);
        self
    }

    /// With a key cap after the label.
    pub fn key(mut self, key: &'static str) -> Self {
        self.key = Some(key);
        self
    }

    /// How it looks.
    pub fn kind(mut self, kind: Kind) -> Self {
        self.kind = kind;
        self
    }

    /// Greyed, and a press does nothing: what one does has to be given with [`Self::on_click`],
    /// for a listener put on the element that [`Self::render`] gives hears a press either way.
    /// [`Self::disabled_for`] also says why.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// [`Self::disabled`] while there is a reason `why`, which its tooltip then gives.
    pub fn disabled_for(mut self, why: Option<&'static str>) -> Self {
        self.why_not = why.map(Into::into);
        self.disabled(why.is_some())
    }

    /// What a press does, while the button isn't disabled.
    pub fn on_click(
        mut self,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Box::new(on_click));
        self
    }

    /// The element, at the window's text size.
    pub fn render(self, t: Type) -> Stateful<Div> {
        let (bg, fg, border) = look(self.kind, self.disabled);
        let mut el = div()
            .id(self.id)
            .flex()
            .flex_none()
            .items_center()
            .gap(t.len(6.0))
            .h(t.control())
            .px(t.len(10.0))
            .rounded(Radius::CONTROL)
            .bg(bg)
            .text_color(fg)
            .text_size(t.body())
            .font_weight(FontWeight::MEDIUM)
            .whitespace_nowrap();
        if let Some(b) = border {
            el = el.border_1().border_color(b);
        }
        if self.wraps {
            el = el
                .h_auto()
                .min_h(t.control())
                .max_w_full()
                .py(t.len(3.0))
                .whitespace_normal();
        }
        if let Some(icon) = self.icon {
            el = el.child(icon.view(t.icon(), fg));
        }
        if self.icon_only {
            // Square, like any button with room for one icon.
            el = el.px_0().w(t.control()).justify_center();
        } else {
            let label = self.label.clone();
            el = if self.wraps {
                el.child(div().min_w_0().child(label))
            } else {
                el.child(label)
            };
        }
        if let Some(key) = self.key {
            el = el.child(kbd(key, t));
        }
        if !self.disabled {
            let hover: Hsla = match self.kind {
                Kind::Primary => Palette::text2().into(),
                Kind::Needs => Palette::needs_hover().into(),
                _ => Palette::hover().into(),
            };
            el = el
                .cursor_pointer()
                .hover(move |s| s.bg(hover))
                .active(pressed)
                .tab_index(0)
                .focus_visible(focus_ring);
        }
        if let Some(on_click) = self.on_click {
            // Also while disabled: a press that began before is over then, rather than kept for
            // the next time the button can be pressed.
            let disabled = self.disabled;
            el = el.on_click(move |event, window, cx| {
                if !disabled {
                    on_click(event, window, cx);
                }
            });
        }
        if let Some(tip) = self.why_not.or(self.tip).or(self.icon_only.then_some(self.label)) {
            el = el.tooltip(crate::tooltip::text(tip));
        }
        el
    }
}

/// What a click on a button does.
type OnClick = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

/// A button on an [`AskCard`] and what a click on it does.
pub struct Action(Button);

impl Action {
    /// `button`, running `on_click` when clicked.
    pub fn new(
        button: Button,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self(button.on_click(on_click))
    }

    fn render(self, kind: Kind, t: Type) -> Stateful<Div> {
        self.0.kind(kind).render(t)
    }
}

/// What a button on an [`AskCard`] other than its one main action may look like: the main
/// action's fills are kept for it alone.
fn second(kind: Kind) -> Kind {
    match kind {
        Kind::Primary | Kind::Needs => Kind::Secondary,
        other => other,
    }
}

/// A card that asks the person something before the turn goes on: an approval, a question, a
/// form. Every one is built the same way: a header strip with the amber dot, what is asked and
/// anything at its right end; a body; and one row of actions under it, a note at the left and
/// the one main action, in amber, last.
pub struct AskCard {
    title: AnyElement,
    /// The piece of the body the header stands in for, and what it says.
    subject: Option<(usize, SharedString)>,
    aside: Option<AnyElement>,
    body: Vec<AnyElement>,
    note: Option<AnyElement>,
    others: Vec<Action>,
    main: Option<Action>,
}

impl AskCard {
    /// A card headed `title`.
    pub fn new(title: impl IntoElement) -> Self {
        Self {
            title: title.into_any_element(),
            subject: None,
            aside: None,
            body: Vec::new(),
            note: None,
            others: Vec::new(),
            main: None,
        }
    }

    /// What the next piece of the body says. The header says it too once that is scrolled out of
    /// sight.
    pub fn subject(mut self, subject: impl Into<SharedString>) -> Self {
        self.subject = Some((self.body.len(), subject.into()));
        self
    }

    /// Something at the right end of the header: a pager, a count.
    pub fn aside(mut self, aside: impl IntoElement) -> Self {
        self.aside = Some(aside.into_any_element());
        self
    }

    /// One more piece of the body, under the ones before.
    pub fn body(mut self, piece: impl IntoElement) -> Self {
        self.body.push(piece.into_any_element());
        self
    }

    /// Muted words at the left of the actions.
    pub fn note(mut self, note: impl IntoElement) -> Self {
        self.note = Some(note.into_any_element());
        self
    }

    /// A button beside the main action. A primary or amber kind is drawn outlined instead.
    pub fn action(mut self, action: Action) -> Self {
        self.others.push(action);
        self
    }

    /// The one main action, drawn in amber, last in the row.
    pub fn main(mut self, action: Action) -> Self {
        self.main = Some(action);
        self
    }

    /// The element, at the window's text size. Where the window is too low for all of it, the
    /// body scrolls in `scroll` and says how much `more` there is: the title and the buttons
    /// stay in sight.
    pub fn render(self, scroll: &CardScroll, more: More, t: Type) -> Div {
        let title = match self.subject {
            Some((piece, subject)) if scroll.passed(piece, t) => {
                div().truncate().child(subject).into_any_element()
            }
            _ => self.title,
        };
        let head = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(t.len(10.0))
            .min_h(t.control() + t.len(16.0))
            .px(t.len(14.0))
            .py(t.len(8.0))
            .bg(Palette::needs_wash())
            .border_b_1()
            .border_color(Palette::line())
            .child(dot(Some(Palette::needs().into())))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .font_weight(FontWeight::MEDIUM)
                    .child(title),
            )
            .children(self.aside);
        // Where the card is too narrow for one row, the rest goes under it: no answer is ever
        // cut off.
        let mut actions = div()
            .flex()
            .flex_none()
            // Where they don't fit beside each other, the main one stays last, at the right.
            .flex_wrap()
            .justify_end()
            .items_center()
            .gap(t.len(6.0))
            .children(self.note.map(|note| {
                div()
                    .flex_1()
                    .min_w(t.len(160.0))
                    .text_size(t.small())
                    .text_color(Palette::muted())
                    .child(note)
            }));
        let mut others: Vec<_> = self
            .others
            .into_iter()
            .map(|a| {
                let kind = second(a.0.kind);
                a.render(kind, t)
            })
            .collect();
        // The no and the yes stay beside each other.
        let no = others.pop();
        let yes = self.main.map(|main| main.render(Kind::Needs, t));
        let both = div().flex().flex_none().items_center().gap(t.len(6.0));
        actions = actions
            .children(others)
            .child(both.children(no).children(yes));
        div().flex().flex_col().min_h_0().child(head).child(
            div()
                .flex()
                .flex_col()
                .min_h_0()
                .gap(t.len(10.0))
                .px(t.len(14.0))
                .pt(t.len(12.0))
                .child(scroll.body(self.body, more, t))
                .child(actions),
        )
    }
}

/// The shadow under what floats over the window: every menu, the command menu, tooltips.
pub fn elevation() -> Vec<BoxShadow> {
    vec![
        BoxShadow {
            color: Palette::shadow(),
            offset: point(px(0.0), px(6.0)),
            blur_radius: px(20.0),
            spread_radius: px(0.0),
            inset: false,
        },
        BoxShadow {
            color: Palette::shadow().alpha(Palette::shadow().a * 0.6),
            offset: point(px(0.0), px(1.0)),
            blur_radius: px(2.0),
            spread_radius: px(0.0),
            inset: false,
        },
    ]
}

/// How a button held down shows it: a little fainter, at once.
pub fn pressed(s: gpui::StyleRefinement) -> gpui::StyleRefinement {
    s.opacity(0.75)
}

/// Shows [`focus_ring`] around `el`.
pub fn ringed(mut el: Stateful<Div>) -> Stateful<Div> {
    let style = std::mem::take(el.style());
    *el.style() = focus_ring(style);
    el
}

/// How a button or row reached with Tab shows it: a ring outside it, in the text colour with
/// a gap of the background between, so it reads on any fill (the dark Send button too) and
/// moves nothing.
pub fn focus_ring(s: gpui::StyleRefinement) -> gpui::StyleRefinement {
    let ring = |color: gpui::Hsla, spread: f32| gpui::BoxShadow {
        color,
        offset: gpui::point(px(0.0), px(0.0)),
        blur_radius: px(0.0),
        spread_radius: px(spread),
        inset: false,
    };
    s.shadow(vec![
        ring(Palette::text().into(), 3.0),
        ring(Palette::bg().into(), 1.5),
    ])
}

/// One of a few choices side by side: the one that is `on` has an outline that is seen at a glance,
/// and one the pointer is on is lit less than that.
pub fn chosen(el: Stateful<Div>, on: bool) -> Stateful<Div> {
    let el = el.border_1();
    if on {
        return el.border_color(Palette::chosen_line()).bg(Palette::on()).text_color(Palette::text());
    }
    el.border_color(gpui::transparent_black())
        .text_color(Palette::text2())
        .hover(|s| s.bg(Palette::beside_chosen()))
}

/// A 28-square icon button; `active` gives it the raised fill.
pub fn icon_button(id: impl Into<ElementId>, icon: Icon, active: bool, t: Type) -> Stateful<Div> {
    let fg = if active {
        Palette::text()
    } else {
        Palette::text2()
    };
    small_button(id, t)
        .rounded(Radius::CONTROL)
        .when(active, |d| d.bg(Palette::raised()))
        .child(icon.view(t.icon(), fg))
}

/// A round button with room for one icon.
pub fn round_button(id: impl Into<ElementId>, t: Type) -> Stateful<Div> {
    small_button(id, t).rounded_full()
}

/// A square button with room for one icon.
fn small_button(id: impl Into<ElementId>, t: Type) -> Stateful<Div> {
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(t.control())
        .cursor_pointer()
        .hover(|s| s.bg(Palette::hover()))
        .active(pressed)
        .tab_index(0)
        .focus_visible(focus_ring)
}

/// A key cap: DM Mono on the raised fill, its label centred in the cap.
pub fn kbd(key: &str, t: Type) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .h(t.len(18.0))
        .min_w(t.len(18.0))
        .px(t.len(5.0))
        .rounded(Radius::KEY)
        .border_1()
        .border_color(Palette::line_strong())
        .bg(Palette::raised())
        .font_family(face::MONO)
        .text_size(t.len(11.0))
        .line_height(t.len(16.0))
        .text_color(Palette::text2())
        .font_weight(FontWeight::NORMAL)
        .child(key.to_owned())
}

/// The platform's command key, as shown on caps.
/// The yes key on an approval: ⌘↵ on macOS, Ctrl↵ elsewhere.
pub fn cmd_enter() -> &'static str {
    if cfg!(target_os = "macos") {
        "⌘↵"
    } else {
        "Ctrl↵"
    }
}

/// A shortcut of the command key and `key`, as a tooltip writes it: "⌘N" on macOS, "Ctrl+N"
/// elsewhere.
pub fn shortcut(key: &str) -> String {
    if cfg!(target_os = "macos") {
        format!("{}{key}", cmd())
    } else {
        format!("{}+{key}", cmd())
    }
}

pub fn cmd() -> &'static str {
    if cfg!(target_os = "macos") {
        "⌘"
    } else {
        "Ctrl"
    }
}

/// A 6 px status dot. `None`: an empty space of the same size.
pub fn dot(color: Option<Hsla>) -> Div {
    let d = div().flex_none().size(px(6.0)).rounded_full();
    match color {
        Some(c) => d.bg(c),
        None => d,
    }
}

/// Green `+n` and red `−n`, each only when not zero.
pub fn counts(added: u32, removed: u32, t: Type) -> Div {
    div()
        .flex()
        .flex_none()
        .gap(t.len(4.0))
        .font_family(face::MONO)
        .text_size(t.mono())
        .when(added > 0, |d| {
            d.child(
                div()
                    .text_color(Palette::added())
                    .child(format!("+{added}")),
            )
        })
        .when(removed > 0, |d| {
            d.child(
                div()
                    .text_color(Palette::failed())
                    .child(format!("−{removed}")),
            )
        })
}

/// A ring showing `percent` of the context used, with the number beside it. Drawn as dots on
/// a circle: lit up to the share used.
pub fn usage_ring(percent: u8, t: Type) -> Div {
    let size = t.len(16.0);
    let dots = 12usize;
    let lit = (usize::from(percent) * dots).div_ceil(100);
    let mut ring = div().relative().flex_none().size(size);
    let r = f32::from(size) / 2.0 - 1.5;
    for i in 0..dots {
        let a = std::f32::consts::TAU * (i as f32) / (dots as f32) - std::f32::consts::FRAC_PI_2;
        let (x, y) = (
            f32::from(size) / 2.0 + r * a.cos() - 1.0,
            f32::from(size) / 2.0 + r * a.sin() - 1.0,
        );
        let c = if i < lit {
            Palette::text2()
        } else {
            Palette::line_strong()
        };
        ring = ring.child(
            div()
                .absolute()
                .left(px(x))
                .top(px(y))
                .size(px(2.0))
                .rounded_full()
                .bg(c),
        );
    }
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(t.len(6.0))
        .text_size(t.small())
        .text_color(Palette::text2())
        .child(ring)
        .child(format!("{percent}%"))
}

/// A thin bar for a plan's use: amber past 80%, since it may soon need the person.
pub fn usage_bar(percent: u8, t: Type) -> Div {
    let color = if percent >= 80 {
        Palette::needs()
    } else {
        Palette::text2()
    };
    div()
        .h(t.len(3.0))
        .w_full()
        .rounded(Radius::MARK)
        .bg(Palette::line())
        .child(
            div()
                .h_full()
                .rounded(Radius::MARK)
                .bg(color)
                .w(gpui::relative(f32::from(percent.min(100)) / 100.0)),
        )
}

/// A line of plain text with its `backticked` parts in the code face on a chip, in the colour
/// of the line around them (a muted hint stays muted).
pub fn rich(text: &str) -> gpui::StyledText {
    let line = crate::prose::inline(text);
    let code: Vec<std::ops::Range<usize>> = line
        .marks
        .iter()
        .filter(|(_, mark)| matches!(mark, crate::prose::Mark::Code))
        .map(|(range, _)| range.clone())
        .collect();
    let chip = gpui::HighlightStyle {
        background_color: Some(Palette::raised().into()),
        ..Default::default()
    };
    gpui::StyledText::new(SharedString::from(line.text))
        .with_highlights(code.iter().map(|r| (r.clone(), chip)))
        .with_font_family_overrides(
            code.into_iter()
                .map(|r| (r, crate::theme::code_face()))
                .collect::<Vec<_>>(),
        )
}

/// One row of a menu: icon or mark, label, hint, a tick when checked, a chevron for a submenu.
pub struct MenuRow {
    id: ElementId,
    label: SharedString,
    lead: Option<AnyElement>,
    hint: Option<SharedString>,
    checked: bool,
    /// Opens a submenu to the left, so its chevron points that way.
    submenu_left: bool,
    toggle: Option<bool>,
    off: bool,
    /// Whether it is the row the keys and the pointer are on, where the menu keeps that itself.
    lit: Option<bool>,
}

impl MenuRow {
    /// A row.
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            lead: None,
            hint: None,
            checked: false,
            submenu_left: false,
            toggle: None,
            off: false,
            lit: None,
        }
    }

    /// An icon or mark before the label.
    pub fn lead(mut self, lead: impl IntoElement) -> Self {
        self.lead = Some(lead.into_any_element());
        self
    }

    /// Muted words after the label.
    pub fn hint(mut self, hint: impl Into<SharedString>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    /// Ticked.
    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = checked;
        self
    }

    /// Opens a submenu to its left (a menu at the window's right edge).
    pub fn submenu_left(mut self) -> Self {
        self.submenu_left = true;
        self
    }

    /// A switch at the end, on or off.
    pub fn toggle(mut self, on: bool) -> Self {
        self.toggle = Some(on);
        self
    }

    /// Can't be used now: muted, and not lit under the pointer.
    pub fn off(mut self, off: bool) -> Self {
        self.off = off;
        self
    }

    /// Lit or not as the menu says, which moves that with the pointer and the keys, instead of by
    /// the pointer alone.
    pub fn lit(mut self, lit: bool) -> Self {
        self.lit = Some(lit);
        self
    }

    /// The element.
    pub fn render(self, t: Type) -> Stateful<Div> {
        let fg = if self.off {
            Palette::muted()
        } else {
            Palette::text()
        };
        let mut row = div()
            .id(self.id)
            .flex()
            .flex_none()
            .items_center()
            .gap(t.len(8.0))
            .h(t.len(26.0))
            .px(t.len(8.0))
            .rounded(Radius::ROW)
            .text_size(t.body())
            .text_color(fg)
            .when(!self.off, |d| match self.lit {
                Some(lit) => d.cursor_pointer().when(lit, |d| d.bg(Palette::hover())),
                None => d.cursor_pointer().hover(|s| s.bg(Palette::hover())),
            });
        if let Some(lead) = self.lead {
            row = row.child(lead);
        }
        row = row.child(div().flex_1().whitespace_nowrap().child(self.label));
        if let Some(hint) = self.hint {
            row = row.child(
                div()
                    .text_size(t.small())
                    .text_color(Palette::muted())
                    .whitespace_nowrap()
                    .child(rich(&hint)),
            );
        }
        if self.checked {
            row = row.child(Icon::Done.view(t.icon(), Palette::text()));
        }
        if self.submenu_left {
            row = row.child(Icon::ChevronLeft.view(t.icon(), Palette::muted()));
        }
        if let Some(on) = self.toggle {
            row = row.child(switch(on, t));
        }
        row
    }
}

/// An on/off switch: a pill with a knob, light when on.
pub fn switch(on: bool, t: Type) -> Div {
    let h = t.len(16.0);
    div()
        .flex()
        .flex_none()
        .items_center()
        .w(t.len(28.0))
        .h(h)
        .p(px(2.0))
        .rounded_full()
        .when(on, |d| d.justify_end().bg(Palette::text()))
        .when(!on, |d| {
            d.bg(Palette::hover())
                .border_1()
                .border_color(Palette::line_strong())
        })
        .child(
            div()
                .size(h - px(4.0) - if on { px(0.0) } else { px(2.0) })
                .rounded_full()
                .bg(if on { Palette::bg() } else { Palette::text2() }),
        )
}

/// A menu's box: raised, outlined, 4 px padding inside, with the floating shadow.
pub fn menu(t: Type) -> Div {
    div()
        .flex()
        .flex_col()
        .min_w(t.len(200.0))
        .p(t.len(4.0))
        .rounded(Radius::CONTROL)
        .border_1()
        .border_color(Palette::line_strong())
        .bg(Palette::surface())
        .shadow(elevation())
}

/// A small muted label over a group of menu rows.
pub fn menu_label(text: impl Into<SharedString>, t: Type) -> Div {
    div()
        .flex_none()
        .px(t.len(8.0))
        .pt(t.len(6.0))
        .pb(t.len(2.0))
        .text_size(t.small())
        .text_color(Palette::muted())
        .child(text.into())
}

/// The room a [`divider`] takes, in px.
pub const DIVIDER: f32 = 9.0;

/// A hairline between groups.
pub fn divider() -> Div {
    div()
        .flex_none()
        .my(px((DIVIDER - 1.0) / 2.0))
        .h(px(1.0))
        .bg(Palette::line())
}

/// A pane's header row: its title, muted words beside it, and buttons at the right end.
pub fn pane_header(title: impl Into<SharedString>, note: Option<SharedString>, t: Type) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .gap(t.len(8.0))
        .h(t.len(44.0))
        .px(t.len(12.0))
        .child(
            div()
                .text_size(t.body())
                .font_weight(FontWeight::MEDIUM)
                .text_color(Palette::text())
                .child(title.into()),
        )
        .child(
            // One line of them: in a narrow pane "2 active" is cut to "2".
            div()
                .flex_1()
                .min_w_0()
                .h(t.len(18.0))
                .overflow_hidden()
                .text_size(t.small())
                .line_height(t.len(18.0))
                .text_color(Palette::muted())
                .children(note),
        )
}

/// Fades a piece in once, the first frame it shows, sliding `rise` px into place (up when
/// positive, down when negative). 220 ms, easing out, and done: it doesn't loop. With
/// motion reduced it is simply there.
pub fn enter(id: impl Into<ElementId>, el: Div, rise: f32) -> AnimationElement<Div> {
    let ms = if crate::theme::still() { 1 } else { 120 };
    el.relative().with_animation(
        id,
        Animation::new(Duration::from_millis(ms)).with_easing(|t| 1.0 - (1.0 - t).powi(3)),
        move |el, d| el.opacity(d).top(px(rise * (1.0 - d))),
    )
}

/// A side pane that slides in from its own edge (`left` or right) and back out: its width
/// follows a spring with no bounce, so a second click halfway turns it around from where it is.
/// Shut, there is nothing of it, or Tab would go through it unseen. `whole` tells whether
/// something in it has the keyboard, and `shown` is told how much of it shows, from 0 to 1.
pub fn slide(
    left: bool,
    id: &'static str,
    open: bool,
    width: Pixels,
    whole: &FocusHandle,
    shown: &Rc<Cell<f32>>,
    pane: impl IntoElement + 'static,
) -> SpringAnimationElement<Div> {
    let shown = shown.clone();
    div()
        .track_focus(whole)
        .flex()
        .when(left, |d| d.justify_end())
        .flex_none()
        .h_full()
        .overflow_hidden()
        .with_spring(
            id,
            SpringAnimation::new(SpringConfig::new(500.0, 2.0 * 500f32.sqrt(), 1.0)).to(open),
            move |el, phase| {
                let shows = phase.0.clamp(0.0, 1.0);
                shown.set(shows);
                el.w(width * shows).when(open || shows > 0.0, |el| el.child(pane))
            },
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    const KINDS: [Kind; 5] = [
        Kind::Primary,
        Kind::Secondary,
        Kind::Quiet,
        Kind::Danger,
        Kind::Needs,
    ];

    #[test]
    fn the_command_key_is_named_for_the_platform() {
        assert!(!super::cmd().is_empty());
    }

    #[test]
    fn a_shortcut_keeps_its_key_apart_from_the_command_key() {
        let n = super::shortcut("N");
        assert!(n.ends_with('N'));
        if !cfg!(target_os = "macos") {
            assert_eq!(n, "Ctrl+N");
        }
    }

    #[test]
    fn a_disabled_button_looks_disabled_in_every_kind() {
        let faint: Hsla = Palette::faint().into();
        let loud: [Hsla; 3] = [
            Palette::needs().into(),
            Palette::text().into(),
            Palette::failed().into(),
        ];
        for kind in KINDS {
            let (bg, fg, border) = look(kind, true);
            assert_eq!(fg, faint, "{kind:?}");
            assert!(!loud.contains(&bg), "{kind:?} keeps a bright fill");
            assert_ne!(look(kind, false), (bg, fg, border), "{kind:?}");
        }
    }

    #[test]
    fn only_the_main_action_of_an_ask_card_is_filled() {
        for kind in KINDS {
            assert!(!matches!(second(kind), Kind::Primary | Kind::Needs));
        }
        assert_eq!(second(Kind::Quiet), Kind::Quiet);
    }
}
