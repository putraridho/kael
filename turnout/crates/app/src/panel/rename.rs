//! A chat renamed in its own row, whether it's open or not.

use gpui::{px, AppContext, Context, Focusable, Window};
use turnout_core::domain::sidebar::LineId;

use super::{Bar, Rename};
use crate::input::{FieldEvent, Height, TextArea};
use crate::window::Workspace;

impl Workspace {
    /// Turns the title of `line` into a field. Enter or a click elsewhere keeps what is typed,
    /// Esc puts the old title back.
    pub(super) fn start_row_rename(
        &mut self,
        line: &LineId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let LineId::Chat(key) = line else {
            return;
        };
        let Some(chat) = self.panel.chat(key) else {
            return;
        };
        let field = cx.new(|cx| {
            let mut area = TextArea::new("Name this chat", None, cx);
            let height = Height {
                min: px(0.0),
                max_rows: 1,
            };
            area.set_height(height, cx);
            area.set_single_line(cx);
            area.set_history(false);
            area.set_text(&chat.title, cx);
            area.select_all(cx);
            area
        });
        let events = cx.subscribe_in(
            &field,
            window,
            |this, _, event: &FieldEvent, window, cx| match event {
                FieldEvent::Submit => this.end_row_rename(true, window, cx),
                FieldEvent::Escape => this.end_row_rename(false, window, cx),
                FieldEvent::Changed | FieldEvent::Files => {}
            },
        );
        let focus = field.read(cx).focus_handle(cx);
        self.panel.rename = Some(Rename {
            line: line.clone(),
            key: key.clone(),
            field,
            typed_in: false,
            _events: events,
        });
        self.panel.pane_mut().at = Some(line.clone());
        self.panel.pane_mut().reveal = Some(line.clone());
        window.focus(&focus, cx);
        cx.notify();
    }

    /// Shuts the field, keeping a changed title that isn't empty when `keep`. The keyboard goes
    /// back to the list.
    pub(super) fn end_row_rename(&mut self, keep: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(rename) = self.panel.rename.take() else {
            return;
        };
        let field = rename.field.read(cx).focus_handle(cx);
        if field.is_focused(window) {
            window.focus(&self.panel.list, cx);
        }
        cx.notify();
        let name = rename.field.read(cx).text().trim().to_owned();
        let was = self.panel.chat(&rename.key).map(|c| c.title);
        if !keep || name.is_empty() || was.as_deref() == Some(name.as_str()) {
            return;
        }
        match self.rename_chat(&rename.key, name.clone(), cx) {
            Ok(()) => {
                let p = &mut self.panel;
                p.writes += 1;
                p.stale = true;
                let rows = self.saved.iter_mut().chain(&mut self.panel.archived_rows);
                for row in rows.filter(|r| r.key == rename.key) {
                    row.title.clone_from(&name);
                }
                self.reload_saved(cx);
            }
            Err(e) => {
                let e = e.trim_end_matches('.').to_owned();
                self.say(Bar::Problem(format!("Couldn\u{2019}t rename that: {e}.")), cx);
            }
        }
    }

    /// The field shuts once the keyboard has left it, or its row is gone.
    pub(super) fn keep_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(rename) = &mut self.panel.rename else {
            return;
        };
        let focus = rename.field.read(cx).focus_handle(cx);
        if focus.is_focused(window) {
            rename.typed_in = true;
        } else if rename.typed_in {
            self.end_row_rename(true, window, cx);
        }
    }
}
