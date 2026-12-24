//! What Enter or a click in Cmd-K does: a chat opens, a command runs. The panel is shut by then,
//! and typing goes to the message box unless the command opens something of its own.

use gpui::{Context, Window};
use turnout_core::domain::palette::rank::Found;
use turnout_core::domain::palette::{unavailable, Action, Arg, Group, Row};

use crate::transcript::goal::Goal;
use crate::window::{Centre, Workspace};

impl Workspace {
    /// Shuts Cmd-K and opens or runs `row`.
    pub(super) fn run_row(&mut self, row: Row, window: &mut Window, cx: &mut Context<Self>) {
        let now = self.state_now(cx);
        let can = |action| unavailable(action, &now).is_none();
        match row {
            Row::Chat(found) => {
                let query = self.leave_palette(window, cx);
                self.open_found(&found, &query, cx);
            }
            Row::Name(title) if can(Action::Rename) => {
                self.leave_palette(window, cx);
                self.centre = Centre::Conversation;
                self.run_command(Action::Rename, Arg::Text(title), window, cx);
            }
            Row::Command(entry) if can(entry.action) => {
                self.leave_palette(window, cx);
                if entry.group != Group::App {
                    // It is about the chat, or says something in it.
                    self.centre = Centre::Conversation;
                }
                self.run_command(entry.action, Arg::None, window, cx);
            }
            Row::Name(_) | Row::Command(_) => {}
        }
    }

    /// Shuts Cmd-K for something else to come: typing goes to the message box, and a name that
    /// was being given is kept, as after a click elsewhere. Returns what was typed.
    fn leave_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) -> String {
        let open = self.palette.take();
        self.preview = None;
        self.keep_title(cx);
        self.keep_step(true, cx);
        self.end_row_rename(true, window, cx);
        self.type_message(window, cx);
        open.map(|open| open.finder.text().to_owned()).unwrap_or_default()
    }

    /// Opens a chat found by `query`: where its words were said, when that is what found it.
    fn open_found(&mut self, found: &Found, query: &str, cx: &mut Context<Self>) {
        self.back_to_chats(cx);
        match (&found.said, &found.chat.key) {
            (Some(said), Some(key)) => {
                let goal = Goal::new(query, said);
                self.open_to(found.chat.folder.clone(), Some(key.clone()), Some(goal), cx);
            }
            _ => self.open_line(&found.chat, cx),
        }
    }
}
