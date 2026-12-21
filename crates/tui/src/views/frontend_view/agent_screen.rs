//! Agent View on the full screen: the list of agents (with the selected row's digest under
//! it) in place of the chat, or beside it. Pure rows, like the rest of the frame.

use super::side_panel;
use crate::app::screen_state::App;
use crate::render::look::Look;
use crate::views::agent_view::{self, Layout};
use crate::views::screen_selection::Pane;

/// The widest the list gets beside the chat.
const LIST_MAX: usize = 46;
/// The narrowest the chat is left beside the list: under it the list has the whole screen.
const CHAT_MIN: usize = 40;

/// The list column `width` wide and `height` rows tall: the list, a rule, the digest.
fn column(app: &App, width: usize, height: usize, lk: &Look) -> Vec<String> {
    let Some(state) = app.agent_view.as_ref() else { return Vec::new() };
    let rows = app.agent_rows();
    let digest = state.current(&rows).map(|row| agent_view::digest_rows(row, width, app.agent_preview_text(), lk)).unwrap_or_default();
    let digest_h = if digest.is_empty() { 0 } else { (digest.len() + 1).min(height / 2) };
    let mut out = agent_view::list_rows(&rows, state, width, height - digest_h, lk);
    out.resize(height - digest_h, String::new());
    if digest_h > 0 {
        out.push(lk.faint(&"─".repeat(width.min(40))));
        out.extend(digest.into_iter().take(digest_h - 1));
    }
    out
}

/// The body of the screen (`h` rows, `cols` wide) while Agent View is open, with the panes
/// the mouse selects within; `None` in the chat-only layout, where the chat draws as usual.
/// `chat` draws the conversation (or the watched worker) at the width it is given.
pub(super) fn body(app: &App, cols: usize, top: usize, h: usize, lk: &Look, chat: &dyn Fn(usize) -> Vec<String>) -> Option<(Vec<String>, Vec<Pane>)> {
    let state = app.agent_view.as_ref()?;
    match state.layout {
        Layout::Chat => None,
        Layout::List => Some((column(app, cols, h, lk), Vec::new())),
        Layout::SplitList | Layout::SplitChat => {
            let list_w = (cols / 3).clamp(24, LIST_MAX);
            let chat_w = cols.saturating_sub(list_w + side_panel::GAP);
            if chat_w < CHAT_MIN {
                return Some((column(app, cols, h, lk), Vec::new()));
            }
            let mut right = chat(chat_w);
            right.resize(h, String::new());
            let left = column(app, list_w, h, lk);
            Some((side_panel::beside(left, &right, list_w, lk), side_panel::panes(top, h, list_w).into()))
        }
    }
}
