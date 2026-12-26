//! A chat that was started in a provider's own app (Claude Code, Codex, Antigravity, Grok): Kael
//! reads it as it is, and goes on in a copy of it once the person sends a message.

use std::path::PathBuf;

use super::catch_up::truncate_chars;
use super::files_seen::FilesSeen;
use super::saved_session::SAVED_REPLY_CHARS;
use super::turn_record::TurnRecord;
use kael_shared::ProviderId;

/// Which chat of a provider's own app a session was opened from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OwnChat {
    pub provider: ProviderId,
    /// What the provider's CLI calls it: the id it can copy it by.
    pub thread: String,
    /// Where the provider keeps it.
    pub path: PathBuf,
    /// How many turns it had when it was opened: the first ones of the session.
    pub turns: usize,
}

/// What such a chat holds at some moment.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChatNow {
    pub turns: Vec<TurnRecord>,
    /// The files its tools had to do with, also of what was taken back: a privacy rule goes by all
    /// that a provider would get.
    pub files: FilesSeen,
    /// The folder the app has it under, where its CLI has to be told to copy it.
    pub started_in: Option<PathBuf>,
}

impl ChatNow {
    /// About how much text it has.
    pub fn bytes(&self) -> usize {
        self.turns.iter().map(|t| t.prompt.len() + t.reply.len()).sum::<usize>() + self.files.bytes()
    }
}

/// The app that `provider`'s own chats are started in.
pub fn app_name(provider: ProviderId) -> &'static str {
    match provider {
        ProviderId::Claude => "Claude Code",
        ProviderId::Codex => "Codex",
        ProviderId::Gemini => "Antigravity",
        ProviderId::Grok => "Grok",
        _ => "its own app",
    }
}

impl OwnChat {
    pub fn app(&self) -> &'static str {
        app_name(self.provider)
    }

    /// Whether `now`, the turns its file holds at this moment, are the ones `log` was opened with.
    /// Replies are compared as far as a saved session keeps them.
    pub fn is_as_opened(&self, log: &[TurnRecord], now: &[TurnRecord]) -> bool {
        let same = |a: &TurnRecord, b: &TurnRecord| a.prompt == b.prompt && truncate_chars(&a.reply, SAVED_REPLY_CHARS) == truncate_chars(&b.reply, SAVED_REPLY_CHARS);
        now.len() == self.turns && log.len() >= self.turns && log.iter().zip(now).all(|(a, b)| same(a, b))
    }
}
