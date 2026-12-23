//! A chat renamed in its own row, whether it's open or not.

use gpui::{px, AppContext, Context, Focusable, Window};
use turnout_core::domain::live::ChatId;
use turnout_core::domain::sidebar::{ChatLine, LineId};

use super::{Named, Panel, Rename};
use crate::input::{FieldEvent, Height, TextArea};
use crate::window::Workspace;

impl Panel {
    /// The chat `of` names, as the list shows it.
    pub(super) fn named(&self, of: &Named) -> Option<ChatLine> {
        match of {
            Named::Saved(key) => self.chat(key),
            Named::Loaded(id) => self.loaded(*id).cloned(),
        }
    }

    /// The chat `id` of this window.
    pub(super) fn loaded(&self, id: ChatId) -> Option<&ChatLine> {
        self.all.iter().find(|c| c.live == Some(id))
    }
}

impl Workspace {
    /// Turns the title of `line` into a field. Enter or a click elsewhere keeps what is typed,
    /// Esc puts the old title back.
    pub(super) fn start_row_rename(
        &mut self,
        line: &LineId,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let of = match line {
            LineId::Chat(key) => Named::Saved(key.clone()),
            LineId::Unsaved(id) => Named::Loaded(*id),
            _ => return,
        };
        let Some(chat) = self.panel.named(&of).filter(|c| !c.draft) else {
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
            of,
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
    pub(crate) fn end_row_rename(&mut self, keep: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(rename) = self.panel.rename.take() else {
            return;
        };
        let field = rename.field.read(cx).focus_handle(cx);
        if field.is_focused(window) {
            window.focus(&self.panel.list, cx);
        }
        cx.notify();
        let name = rename.field.read(cx).text().trim().to_owned();
        let was = self.panel.named(&rename.of).map(|c| c.title);
        if !keep || name.is_empty() || was.as_deref() == Some(name.as_str()) {
            return;
        }
        let loaded = match &rename.of {
            Named::Saved(key) => self.chat_of(key),
            Named::Loaded(id) => Some(*id),
        };
        if let Some(id) = loaded {
            if let Err(e) = self.rename_loaded(id, name.clone(), cx) {
                self.couldnt("rename", &e, cx);
                return;
            }
        }
        let Named::Saved(key) = rename.of else {
            return;
        };
        for row in self.saved.iter_mut().chain(&mut self.panel.archived_rows) {
            if row.key == key {
                row.title.clone_from(&name);
            }
        }
        self.panel.stale = true;
        if loaded.is_some() {
            // Its engine saves the name; rows read before it did are not shown.
            self.panel.writes.count += 1;
            self.reload_saved(cx);
            return;
        }
        self.write_store(
            move |store| store.rename(&key, &name),
            |this, did, cx| {
                if let Err(e) = did {
                    this.couldnt("rename", &e, cx);
                }
            },
            cx,
        );
    }

    /// The field shuts once the keyboard has left it, other than to Cmd-K, which gives it back.
    pub(super) fn keep_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let borrowed = self.palette.is_some();
        let Some(rename) = self.panel.rename.as_mut().filter(|_| !borrowed) else {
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
