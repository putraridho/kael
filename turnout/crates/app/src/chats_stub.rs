//! Stand-ins, for one open chat, for what the window will do with several loaded at once. This
//! file goes when that lands: every method here is one it brings.

use std::hash::{Hash, Hasher};

use gpui::Context;
use turnout_core::domain::live::{ChatId, LiveChat};
use turnout_core::domain::session::Status;
use turnout_core::domain::sidebar::chat::DRAFT;

use crate::drafts::first_line;
use crate::window::Workspace;

/// A chat's number: made from when it was first asked something, or from its folder before
/// that, so it is the same each time and stays when the chat is saved.
fn number(first_ms: u64, folder: &str) -> ChatId {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (first_ms, if first_ms > 0 { "" } else { folder }).hash(&mut h);
    ChatId(h.finish())
}

impl Workspace {
    /// The chats this window holds: the one on screen, and new ones left with a draft.
    pub(crate) fn live_chats(&self) -> Vec<LiveChat> {
        let s = &self.session;
        let status = s.status();
        let line = match status {
            Status::Working => self.working_line(),
            Status::NeedsYou => self.needs_line(),
            Status::Failed => "Stopped with an error".into(),
            Status::Idle => String::new(),
        };
        let mut chats = vec![LiveChat {
            id: number(s.turns.first().map_or(0, |t| t.asked_ms), &s.folder),
            key: s.key.clone(),
            title: s.title.clone(),
            folder: s.folder.clone(),
            status,
            line,
            on_screen: true,
            unseen: false,
            since_ms: s.turns.last().map_or(0, |t| t.asked_ms.max(1)),
        }];
        for (folder, draft) in self.drafts.new_sessions() {
            chats.push(LiveChat {
                id: number(0, folder),
                key: None,
                title: "New session".into(),
                folder: folder.to_owned(),
                status: Status::Idle,
                line: format!("{DRAFT}{}", first_line(draft)),
                on_screen: false,
                unseen: false,
                since_ms: 0,
            });
        }
        chats
    }

    pub(crate) fn show_chat(&mut self, id: ChatId, cx: &mut Context<Self>) {
        if let Some(chat) = self.live_chats().into_iter().find(|c| c.id == id) {
            self.open(chat.folder, chat.key, cx);
        }
    }

    pub(crate) fn chat_busy(&self, key: &str) -> bool {
        self.session.key.as_deref() == Some(key) && self.session.busy()
    }

    pub(crate) fn forget_chat(&mut self, _key: &str, _cx: &mut Context<Self>) {}

    pub(crate) fn rename_chat(
        &mut self,
        key: &str,
        name: &str,
        cx: &mut Context<Self>,
    ) -> Result<(), String> {
        if self.session.key.as_deref() == Some(key) {
            self.rename(name.to_owned(), cx);
            return Ok(());
        }
        self.history.rename(key, name)
    }
}
