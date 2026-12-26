//! A chat that was started in a provider's own app (Claude Code, Codex, Antigravity, Grok): Kael
//! reads it as it is, and goes on in a copy of it once the person sends a message.

use std::path::PathBuf;

use super::catch_up::truncate_chars;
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

impl OwnChat {
    /// Whether `now`, the turns its file holds at this moment, are the ones `log` was opened with.
    /// Replies are compared as far as a saved session keeps them.
    pub fn is_as_opened(&self, log: &[TurnRecord], now: &[TurnRecord]) -> bool {
        let same = |a: &TurnRecord, b: &TurnRecord| a.prompt == b.prompt && truncate_chars(&a.reply, SAVED_REPLY_CHARS) == truncate_chars(&b.reply, SAVED_REPLY_CHARS);
        now.len() == self.turns && log.len() >= self.turns && log.iter().zip(now).all(|(a, b)| same(a, b))
    }
}
