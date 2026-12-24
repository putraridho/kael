//! The settings with more choices than fit side by side: a button and its menu. The button keeps
//! the keyboard while the menu shows, so the menu's keys are taken before the window hears them.

use gpui::{div, prelude::*, px, AnyElement, ClickEvent, Context, FocusHandle, Keystroke, MouseDownEvent, ScrollHandle, Window};
use turnout_core::application::SteerPart;
use turnout_core::domain::allowed::others;
use turnout_core::domain::session::{Effort, Pick};

use crate::conversation::state_words;
use crate::floating::{dropped, floating, noted, Measured, MARGIN};
use crate::icon::Icon;
use crate::sessions::tilde;
use crate::theme::{Palette, TextSize, Type};
use crate::ui::{enter, menu, MenuRow};
use crate::window::{Centre, Menu, Workspace};

/// A setting that is picked from a menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Drop {
    /// How large code is.
    Code,
    /// Which AI a new chat starts with.
    Ai,
    /// How long that thinks.
    Effort,
    /// The folder the permissions are of.
    Folder,
}

impl Drop {
    const ALL: [Drop; 4] = [Drop::Code, Drop::Ai, Drop::Effort, Drop::Folder];

    /// Its button among [`Workspace::tab_handles`].
    fn button(self) -> &'static str {
        match self {
            Drop::Code => "code-size-tab",
            Drop::Ai => "new-ai-tab",
            Drop::Effort => "new-effort-tab",
            Drop::Folder => "folder-of-tab",
        }
    }

    fn id(self) -> &'static str {
        match self {
            Drop::Code => "code-size",
            Drop::Ai => "new-ai",
            Drop::Effort => "new-effort",
            Drop::Folder => "folder-of",
        }
    }
}

/// What a row of the menu picks.
#[derive(Debug, Clone, PartialEq)]
enum To {
    Code(Option<TextSize>),
    Ai(Pick),
    Effort(Effort),
    Folder(String),
}

/// One row of the menu.
#[derive(Debug, Clone)]
struct Line {
    label: String,
    hint: String,
    on: bool,
    to: To,
}

/// The most letters of a folder's path that show.
const LONGEST: usize = 44;

/// `path` with its start cut off where it is longer than `most` letters: its end is what tells it
/// from another.
fn short_folder(path: &str, most: usize) -> String {
    let letters = path.chars().count();
    if letters <= most {
        return path.to_owned();
    }
    let end: String = path.chars().skip(letters + 1 - most).collect();
    // From the start of a folder's name on, if there is one.
    let from = end.find(['/', '\\']).unwrap_or(0);
    format!("\u{2026}{}", &end[from..])
}

/// How large code is in px beside that: [`Type::mono`] in a round number.
fn mono_px(size: TextSize) -> u32 {
    size.body() as u32 - 1
}

/// Where the button and its menu are, and what the open one lists. The rows stay as they were when
/// it opened, so none moves under the pointer.
#[derive(Default)]
pub(crate) struct DropMenu {
    buttons: [Measured; Drop::ALL.len()],
    menu: Measured,
    lines: Vec<Line>,
    lit: usize,
    scroll: ScrollHandle,
}

impl DropMenu {
    fn button(&self, which: Drop) -> &Measured {
        &self.buttons[which as usize]
    }

    #[cfg(test)]
    pub(crate) fn places(&self, which: Drop) -> (gpui::Bounds<gpui::Pixels>, gpui::Bounds<gpui::Pixels>) {
        (self.button(which).get(), self.menu.get())
    }

    #[cfg(test)]
    pub(crate) fn labels(&self) -> Vec<&str> {
        self.lines.iter().map(|line| line.label.as_str()).collect()
    }
}

/// The row `key` goes to from `at`, `last` being the last one.
fn step(at: usize, last: usize, key: &str) -> Option<usize> {
    Some(match key {
        "down" => (at + 1).min(last),
        "up" => at.saturating_sub(1),
        "home" | "pageup" => 0,
        "end" | "pagedown" => last,
        _ => return None,
    })
}

impl Workspace {
    /// What `pick` is called.
    pub(super) fn pick_name(&self, pick: &Pick) -> String {
        match pick {
            Pick::Auto => "Automatic".into(),
            Pick::Provider(id) => self.ai_name(id),
            Pick::Model { provider, model } => format!("{} \u{b7} {model}", self.ai_name(provider)),
        }
    }

    fn dropped(&self) -> Option<Drop> {
        match self.menu {
            Some(Menu::Setting(which)) => Some(which),
            _ => None,
        }
    }

    fn drop_button(&self, which: Drop) -> Option<FocusHandle> {
        self.tab_handles.borrow().get(&which.button().into()).cloned()
    }

    /// What the menu of `which` lists now.
    fn lines_of(&self, which: Drop, cx: &Context<Self>) -> Vec<Line> {
        let line = |label: String, hint: String, on: bool, to: To| Line { label, hint, on, to };
        match which {
            Drop::Code => {
                let now = Self::t(cx).code;
                let own = TextSize::ALL.map(|size| line(size.label().into(), format!("{} px", mono_px(size)), now == Some(size), To::Code(Some(size))));
                std::iter::once(line("Same as text".into(), String::new(), now.is_none(), To::Code(None))).chain(own).collect()
            }
            Drop::Ai => {
                let now = self.for_new_chats().pick;
                let mut lines = vec![line("Automatic".into(), "Picks for each message".into(), now == Pick::Auto, To::Ai(Pick::Auto))];
                for p in &self.providers {
                    let all = Pick::Provider(p.id.clone());
                    let model = match &now {
                        Pick::Model { provider, model } if *provider == p.id => Some(model.clone()),
                        _ => None,
                    };
                    if p.set_up && !p.off || model.is_some() || now == all {
                        let state = if p.off { "Turned off".into() } else { state_words(p, turnout_core::infrastructure::engine::now_ms()) };
                        let hint = if state == "Ready" { String::new() } else { state };
                        lines.push(line(p.name.clone(), hint, now == all, To::Ai(all)));
                    }
                    if let Some(model) = model {
                        lines.push(line(format!("{} \u{b7} {model}", p.name), String::new(), true, To::Ai(now.clone())));
                    }
                }
                lines
            }
            Drop::Effort => {
                let now = self.for_new_chats().effort;
                Effort::ALL.map(|effort| line(effort.label().into(), effort.meaning().into(), now == effort, To::Effort(effort))).into()
            }
            Drop::Folder => {
                let here = &self.session.folder;
                let now = self.permissions_of();
                let all = std::iter::once(here.clone()).chain(others(here, self.saved.iter().map(|row| row.folder.as_str())));
                all.map(|folder| {
                    let kept = self.prefs.allowed.count_in(&folder);
                    let hint = if kept > 0 { format!("{kept} allowed") } else { String::new() };
                    line(short_folder(&tilde(&folder), LONGEST), hint, folder == now, To::Folder(folder))
                })
                .collect()
            }
        }
    }

    fn open_drop(&mut self, which: Drop, window: &mut Window, cx: &mut Context<Self>) {
        let lines = self.lines_of(which, cx);
        self.prefs.drop.lit = lines.iter().position(|line| line.on).unwrap_or(0);
        self.prefs.drop.lines = lines;
        self.prefs.drop.scroll = ScrollHandle::new();
        self.prefs.drop.scroll.scroll_to_item(self.prefs.drop.lit);
        self.menu = Some(Menu::Setting(which));
        self.reveal_focused(window, cx);
    }

    /// Shuts the menu; the keyboard is on its button then.
    fn shut_drop(&mut self, which: Drop, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        if let Some(button) = self.drop_button(which) {
            window.focus(&button, cx);
        }
        cx.notify();
    }

    fn pick_drop(&mut self, which: Drop, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        match self.prefs.drop.lines.get(at).map(|line| line.to.clone()) {
            Some(To::Code(code)) => self.set_look(Type { code, ..Self::t(cx) }, cx),
            Some(To::Ai(pick)) => self.set_for_new_chats(SteerPart::Model, |steer| steer.pick = pick, cx),
            Some(To::Effort(effort)) => self.set_for_new_chats(SteerPart::Effort, |steer| steer.effort = effort, cx),
            Some(To::Folder(folder)) => self.show_permissions_of(folder, cx),
            None => {}
        }
        self.shut_drop(which, window, cx);
    }

    /// A key pressed anywhere in the window. True when it was for the menu or opened it.
    pub(crate) fn drop_key(&mut self, key: &Keystroke, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.centre != Centre::Settings || self.welcome {
            return false;
        }
        let plain = !key.modifiers.modified();
        let key = key.key.as_str();
        let Some(which) = self.dropped() else {
            let on_button = |which: &Drop| self.drop_button(*which).is_some_and(|b| b.is_focused(window));
            let opens = Drop::ALL.into_iter().find(on_button).filter(|_| plain && matches!(key, "up" | "down"));
            if let Some(which) = opens {
                self.open_drop(which, window, cx);
            }
            return opens.is_some();
        };
        if key == "tab" {
            self.shut_drop(which, window, cx);
            return false;
        }
        if !plain {
            return false;
        }
        let last = self.prefs.drop.lines.len().saturating_sub(1);
        if let Some(to) = step(self.prefs.drop.lit, last, key) {
            self.prefs.drop.lit = to;
            self.prefs.drop.scroll.scroll_to_item(to);
            cx.notify();
        } else if !self.steer_view.is_held() {
            match key {
                "enter" | "space" => self.pick_drop(which, self.prefs.drop.lit, window, cx),
                "escape" => self.shut_drop(which, window, cx),
                _ => {}
            }
        }
        true
    }

    /// The button of `which`, saying what is picked.
    pub(super) fn drop_down(&self, which: Drop, t: Type, cx: &mut Context<Self>) -> impl IntoElement {
        let label = match which {
            Drop::Code => t.code.map_or("Same as text".to_owned(), |s| format!("{} \u{b7} {}", s.label(), mono_px(s))),
            Drop::Ai => self.pick_name(&self.for_new_chats().pick),
            Drop::Effort => self.for_new_chats().effort.label().to_owned(),
            Drop::Folder => short_folder(&tilde(self.permissions_of()), LONGEST),
        };
        let lead: AnyElement = match which {
            Drop::Folder => Icon::Folder.view(t.icon(), Palette::muted()).into_any_element(),
            _ => div().into_any_element(),
        };
        let button = Self::trigger_box(which.id(), self.dropped() == Some(which), t);
        self.revealing(button, which.button(), &self.page_scroll(t), cx)
            .max_w_full()
            .text_size(t.body())
            .text_color(Palette::text())
            .border_1()
            .border_color(Palette::line_strong())
            .child(lead)
            .child(div().min_w_0().truncate().child(label))
            .child(Icon::ChevronsUpdown.view(t.icon(), Palette::muted()))
            .child(noted(self.prefs.drop.button(which), px(1.0)))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                if this.dropped() == Some(which) {
                    this.shut_drop(which, window, cx);
                } else {
                    this.open_drop(which, window, cx);
                }
            }))
    }

    /// The menu while it is open, over everything else on the page. A press beside it shuts it, but
    /// for one on its button, whose click does that.
    pub(super) fn drop_menu(&self, t: Type, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let which = self.dropped()?;
        let drop = &self.prefs.drop;
        let mut list = div()
            .id("setting-rows")
            .flex()
            .flex_col()
            .max_h(self.window_height - MARGIN * 2.0 - t.len(10.0))
            .overflow_y_scroll()
            .track_scroll(&drop.scroll);
        for (i, line) in drop.lines.iter().enumerate() {
            let mut row = MenuRow::new(("setting-row", i), line.label.clone()).checked(line.on).lit(drop.lit == i);
            if !line.hint.is_empty() {
                row = row.hint(line.hint.clone());
            }
            list = list.child(
                row.render(t)
                    .on_mouse_move(cx.listener(move |this, _, _, cx| {
                        if this.prefs.drop.lit != i {
                            this.prefs.drop.lit = i;
                            cx.notify();
                        }
                    }))
                    .on_click(cx.listener(move |this, _, window, cx| this.pick_drop(which, i, window, cx))),
            );
        }
        let panel = div()
            .occlude()
            .on_mouse_down_out(cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                if !this.prefs.drop.button(which).get().contains(&e.position) {
                    this.menu = None;
                    cx.notify();
                }
            }))
            .child(enter("setting-menu", menu(t).child(list), 0.0));
        let button = drop.button(which).clone();
        Some(floating(panel, drop.menu.clone(), move |size, window| {
            dropped(button.get(), size, window.viewport_size())
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_keys_stop_at_the_ends_of_the_list() {
        assert_eq!(step(0, 4, "up"), Some(0));
        assert_eq!(step(0, 4, "down"), Some(1));
        assert_eq!(step(4, 4, "down"), Some(4));
        assert_eq!((step(2, 4, "home"), step(2, 4, "end")), (Some(0), Some(4)));
        assert_eq!(step(2, 4, "x"), None);
    }

    #[test]
    fn a_long_path_keeps_its_end() {
        assert_eq!(short_folder("~/code/parser", 44), "~/code/parser");
        let long = short_folder("/srv/a-very-long-name-of-a-folder/another-long-name/code/parser", 30);
        assert_eq!(long, "\u{2026}/code/parser");
        assert_eq!(short_folder("abcdefghij", 5), "\u{2026}ghij");
    }

    #[test]
    fn the_sizes_say_the_px_code_has() {
        for size in TextSize::ALL {
            let mono = Type { code: Some(size), ..Type::default() }.mono();
            assert!((f32::from(mono) - mono_px(size) as f32).abs() < 1.0, "{mono:?}");
        }
    }
}
