//! The search of Settings: its field, and what answers. A setting that is one row shows with its
//! control, to be changed right there; a list shows as a row that leads to it.

use gpui::{div, prelude::*, Context, Div, Entity, Focusable, Subscription, Window};
use turnout_core::domain::settings::{found, said_as, Page, Setting};

use super::parts::{group, one_line, small};
use super::shortcuts;
use crate::icon::Icon;
use crate::input::{FieldEvent, TextArea};
use crate::theme::Type;
use crate::ui::kbd;
use crate::window::{Centre, Menu, Workspace};

pub(crate) struct Find {
    field: Entity<TextArea>,
    _events: Subscription,
    /// What is typed.
    pub(super) query: String,
}

/// How many keys show among what was found.
const KEYS: usize = 8;

/// From this wide on, in px at the default text size, the list of pages has room for the field's
/// key.
const ROOM_FOR_KEY: f32 = 210.0;

impl Workspace {
    /// Makes the field once: a search is typed into it.
    pub(super) fn find_frame(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.prefs.find.is_some() {
            return;
        }
        let field = one_line("Search settings", cx);
        let events = cx.subscribe_in(&field, window, |this, field, event: &FieldEvent, window, cx| match event {
            FieldEvent::Changed => {
                let query = field.read(cx).text().trim().to_owned();
                // It was emptied from here when it says what is known already.
                let Some(find) = this.prefs.find.as_mut().filter(|find| find.query != query) else { return };
                find.query = query;
                this.prefs.goal.set(None);
                this.prefs.hold.let_go();
                this.settings_scroll.set_offset(gpui::Point::default());
                cx.notify();
            }
            // What was found first.
            FieldEvent::Submit => {
                let first = this.prefs.find.as_ref().and_then(|find| found(&find.query).first().copied());
                if let Some(setting) = first {
                    this.show_setting(setting, window, cx);
                }
            }
            FieldEvent::Escape if this.prefs.finding() => this.stop_finding(cx),
            FieldEvent::Escape => this.press_escape(window, cx),
            FieldEvent::Files => {}
        });
        self.prefs.find = Some(Find { field, _events: events, query: String::new() });
    }

    /// Empties the field.
    pub(crate) fn stop_finding(&mut self, cx: &mut Context<Self>) {
        if let Some(find) = &mut self.prefs.find {
            find.query.clear();
            find.field.update(cx, |area, cx| area.set_text("", cx));
        }
        cx.notify();
    }

    /// Puts the keyboard in the field, with what is there selected.
    pub(crate) fn find_setting(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.welcome || self.centre != Centre::Settings {
            return;
        }
        self.find_frame(window, cx);
        if matches!(self.menu, Some(Menu::Setting(_))) {
            // It would take the letters that are typed.
            self.menu = None;
        }
        if let Some(find) = &self.prefs.find {
            find.field.update(cx, |area, cx| area.select_all(cx));
            window.focus(&find.field.read(cx).focus_handle(cx), cx);
        }
        cx.notify();
    }

    /// Opens Settings at `setting`.
    pub(crate) fn show_setting(&mut self, setting: Setting, window: &mut Window, cx: &mut Context<Self>) {
        self.open_settings_at(setting, cx);
        // What was pressed goes away with the results.
        window.focus(&self.focus_handle(cx), cx);
        cx.notify();
    }

    pub(super) fn find_field(&self, wide: f32, t: Type, cx: &Context<Self>) -> Option<Div> {
        let find = self.prefs.find.as_ref()?;
        let room = wide >= f32::from(t.len(ROOM_FOR_KEY)) && find.query.is_empty();
        let field = self.field(&find.field, Some(Icon::Search), t, cx).my(t.len(6.0));
        let keys = room.then(|| div().flex().flex_none().gap(t.len(3.0)).child(kbd(crate::ui::cmd(), t)).child(kbd("F", t)));
        Some(div().flex_none().child(field.children(keys)))
    }

    /// The row of `setting` as its page has it, or one that leads there.
    fn found_row(&self, setting: Setting, query: &str, t: Type, cx: &mut Context<Self>) -> Div {
        let row = match setting {
            Setting::Paid => self.paid_row(t, cx),
            Setting::StartIn => self.start_in_row(t, cx),
            Setting::Ai => self.ai_choice_row(t, cx),
            Setting::Effort => self.effort_row(t, cx),
            Setting::Helpers => self.helpers_row(t, cx),
            Setting::Check => self.check_setting(t, cx),
            Setting::Reasoning => self.reasoning_row(t, cx),
            Setting::TextSize => self.text_size_row(t, cx),
            Setting::CodeSize => self.code_size_row(t, cx),
            Setting::Theme => self.theme_row(t, cx),
            Setting::Spacing => self.spacing_row(t, cx),
            Setting::Motion => self.motion_row(t, cx),
            Setting::Versions => self.versions_row(t, cx),
            Setting::Setup => self.setup_row(t, cx),
            Setting::Files => self.files_row(t, cx),
            Setting::Ais | Setting::Rules | Setting::Folders | Setting::Limit | Setting::LocalOnly | Setting::Servers | Setting::Skills | Setting::Keys | Setting::Commands | Setting::News => {
                return div().child(self.leads_to(setting, about(setting), t, cx));
            }
        };
        // Full auto is what "yolo" finds, and the row shows neither word.
        let called = said_as(setting, query).filter(|_| setting == Setting::StartIn);
        let called = called.filter(|word| ["yolo", "autonomous", "permission", "approve"].contains(word));
        row.when_some(called, |d, word| {
            let says = format!("\u{201c}{word}\u{201d}: Full auto is the mode that asks only about protected files.");
            d.child(small(says, t).w_full())
        })
    }

    pub(super) fn results(&self, query: &str, t: Type, cx: &mut Context<Self>) -> Div {
        let all = found(query);
        let keys = shortcuts::found(query);
        let ais = self.ais_called(query);
        let mut page = div().flex().flex_col().gap(t.len(20.0));
        if all.is_empty() && keys.is_empty() && ais.is_empty() {
            return page.child(small(format!("Nothing in Settings is called \u{201c}{query}\u{201d}. Another word for it may find it."), t));
        }
        for of in Page::ALL {
            let mut rows: Vec<Div> = Vec::new();
            if of == Page::Models {
                rows.extend(ais.iter().map(|p| self.ai_row(p, t, cx)));
            }
            // An AI that is called by its name is there itself.
            let shows = |setting: &&Setting| setting.page() == of && (**setting != Setting::Ais || ais.is_empty());
            for setting in all.iter().filter(shows) {
                rows.push(self.found_row(*setting, query, t, cx));
            }
            if of == Page::Shortcuts {
                rows.extend(keys.iter().take(KEYS).map(|key| shortcuts::key_row(key, t, cx)));
            }
            if !rows.is_empty() {
                page = page.child(group(of.label(), None, rows, t));
            }
        }
        page
    }
}

/// What a list holds, in the row that leads to it.
fn about(setting: Setting) -> &'static str {
    match setting {
        Setting::Ais => "Turn one on or off, sign in, or add a key.",
        Setting::Rules => "What you picked \u{201c}Always allow\u{201d} for, folder by folder.",
        Setting::Folders => "Folders outside the project that the AI may work in.",
        Setting::Limit => "The most a project lets the AI do unasked.",
        Setting::LocalOnly => "Keeps every message on this computer.",
        Setting::Servers => "What the AIs can use besides their own tools.",
        Setting::Skills => "Know-how you call by its name.",
        Setting::Keys => "Every key Turnout hears.",
        Setting::Commands => "What you can type after / in the message box.",
        Setting::News => "What changed in Turnout and in Kael.",
        _ => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_row_that_leads_to_a_list_says_what_is_there() {
        for setting in [Setting::Ais, Setting::Rules, Setting::Servers, Setting::Keys, Setting::News] {
            assert!(!about(setting).is_empty(), "{setting:?}");
        }
    }
}
