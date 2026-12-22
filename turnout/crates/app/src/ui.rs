//! Turnout's shared pieces: buttons, key caps, menus, the usage ring and bar, status dots and
//! the +/- counts. Every screen builds from these, so a change to one shows everywhere.

use std::time::Duration;

use gpui::{
    div, prelude::*, px, Animation, AnimationElement, AnimationExt, AnyElement, Div, ElementId,
    FontWeight, Hsla, Pixels, SharedString, SpringAnimation, SpringAnimationElement, SpringConfig,
    Stateful,
};

use crate::icon::Icon;
use crate::theme::{face, Palette, Type};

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
        }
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

    /// Greyed and not clickable.
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    /// The element, at the window's text size.
    pub fn render(self, t: Type) -> Stateful<Div> {
        let (bg, fg, border): (Hsla, Hsla, Option<Hsla>) = match self.kind {
            Kind::Primary => (Palette::text().into(), Palette::bg().into(), None),
            Kind::Secondary => (
                gpui::transparent_black(),
                Palette::text().into(),
                Some(Palette::line_strong().into()),
            ),
            Kind::Quiet => (gpui::transparent_black(), Palette::text2().into(), None),
            Kind::Danger => (
                gpui::transparent_black(),
                Palette::failed().into(),
                Some(Palette::line_strong().into()),
            ),
            Kind::Needs => (Palette::needs().into(), Palette::bg().into(), None),
        };
        let fg = if self.disabled {
            Palette::faint().into()
        } else {
            fg
        };
        let mut el = div()
            .id(self.id)
            .flex()
            .flex_none()
            .items_center()
            .gap(t.len(6.0))
            .h(t.control())
            .px(t.len(10.0))
            .rounded(px(8.0))
            .bg(bg)
            .text_color(fg)
            .text_size(t.body())
            .font_weight(FontWeight::MEDIUM)
            .whitespace_nowrap();
        if let Some(b) = border {
            el = el.border_1().border_color(b);
        }
        if let Some(icon) = self.icon {
            el = el.child(icon.view(t.icon(), fg));
        }
        el = el.child(self.label);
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
                .tab_index(0)
                .focus_visible(|s| s.border_1().border_color(Palette::text2()));
        }
        el
    }
}

/// A 28-square icon button; `active` gives it the raised fill.
pub fn icon_button(id: impl Into<ElementId>, icon: Icon, active: bool, t: Type) -> Stateful<Div> {
    let fg = if active {
        Palette::text()
    } else {
        Palette::text2()
    };
    div()
        .id(id)
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(t.control())
        .rounded(px(8.0))
        .when(active, |d| d.bg(Palette::raised()))
        .cursor_pointer()
        .hover(|s| s.bg(Palette::hover()))
        .tab_index(0)
        .focus_visible(|s| s.border_1().border_color(Palette::text2()))
        .child(icon.view(t.icon(), fg))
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
        .rounded(px(4.0))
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

pub fn cmd() -> &'static str {
    if cfg!(target_os = "macos") {
        "⌘"
    } else {
        "Ctrl"
    }
}

/// A 6 px status dot. `None`: an empty space of the same size.
pub fn dot(color: Option<Hsla>) -> Div {
    let d = div().flex_none().size(px(6.0)).rounded(px(3.0));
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
                .rounded(px(1.0))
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
        .rounded(px(2.0))
        .bg(Palette::line())
        .child(
            div()
                .h_full()
                .rounded(px(2.0))
                .bg(color)
                .w(gpui::relative(f32::from(percent.min(100)) / 100.0)),
        )
}

/// One row of a menu: icon or mark, label, hint, a tick when checked, a chevron for a submenu.
pub struct MenuRow {
    id: ElementId,
    label: SharedString,
    lead: Option<AnyElement>,
    hint: Option<SharedString>,
    checked: bool,
    submenu: bool,
    toggle: Option<bool>,
    dim: bool,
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
            submenu: false,
            toggle: None,
            dim: false,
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

    /// Opens a submenu.
    pub fn submenu(mut self, submenu: bool) -> Self {
        self.submenu = submenu;
        self
    }

    /// A switch at the end, on or off.
    pub fn toggle(mut self, on: bool) -> Self {
        self.toggle = Some(on);
        self
    }

    /// Muted: not usable yet.
    pub fn dim(mut self, dim: bool) -> Self {
        self.dim = dim;
        self
    }

    /// The element.
    pub fn render(self, t: Type) -> Stateful<Div> {
        let fg = if self.dim {
            Palette::muted()
        } else {
            Palette::text()
        };
        let mut row = div()
            .id(self.id)
            .flex()
            .items_center()
            .gap(t.len(8.0))
            .h(t.len(26.0))
            .px(t.len(8.0))
            .rounded(px(6.0))
            .text_size(t.body())
            .text_color(fg)
            .cursor_pointer()
            .hover(|s| s.bg(Palette::hover()));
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
                    .child(hint),
            );
        }
        if self.checked {
            row = row.child(Icon::Done.view(t.icon(), Palette::text()));
        }
        if self.submenu {
            row = row.child(Icon::ChevronRight.view(t.icon(), Palette::muted()));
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
        .rounded(h / 2.0)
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

/// A menu's box: raised, outlined, 8 px padding inside.
pub fn menu(t: Type) -> Div {
    div()
        .flex()
        .flex_col()
        .min_w(t.len(200.0))
        .p(t.len(4.0))
        .rounded(px(8.0))
        .border_1()
        .border_color(Palette::line_strong())
        .bg(Palette::surface())
        .shadow_md()
}

/// A small muted label over a group of menu rows.
pub fn menu_label(text: impl Into<SharedString>, t: Type) -> Div {
    div()
        .px(t.len(8.0))
        .pt(t.len(6.0))
        .pb(t.len(2.0))
        .text_size(t.small())
        .text_color(Palette::muted())
        .child(text.into())
}

/// A hairline between groups.
pub fn divider() -> Div {
    div().my(px(4.0)).h(px(1.0)).bg(Palette::line())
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
        .when_some(note, |d, n| {
            d.child(
                div()
                    .text_size(t.small())
                    .text_color(Palette::muted())
                    .child(n),
            )
        })
        .child(div().flex_1())
}

/// Fades a piece in once, the first frame it shows, sliding `rise` px into place (up when
/// positive, down when negative). 220 ms, easing out, and done: nothing in Turnout loops. With
/// motion reduced it is simply there.
pub fn enter(id: impl Into<ElementId>, el: Div, rise: f32) -> AnimationElement<Div> {
    let ms = if crate::theme::still() { 1 } else { 220 };
    el.relative().with_animation(
        id,
        Animation::new(Duration::from_millis(ms)).with_easing(|t| 1.0 - (1.0 - t).powi(3)),
        move |el, d| el.opacity(d).top(px(rise * (1.0 - d))),
    )
}

/// A side pane that slides in from its own edge (`left` or right) and back out: its width
/// follows a spring with no bounce, so a second click halfway turns it around from where it is.
pub fn slide(
    left: bool,
    id: &'static str,
    open: bool,
    width: Pixels,
    pane: impl IntoElement,
) -> SpringAnimationElement<Div> {
    div()
        .flex()
        .when(left, |d| d.justify_end())
        .flex_none()
        .h_full()
        .overflow_hidden()
        .child(pane)
        .with_spring(
            id,
            SpringAnimation::new(SpringConfig::new(500.0, 2.0 * 500f32.sqrt(), 1.0)).to(open),
            move |el, phase| el.w(width * phase.0.clamp(0.0, 1.0)),
        )
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_command_key_is_named_for_the_platform() {
        assert!(!super::cmd().is_empty());
    }
}
