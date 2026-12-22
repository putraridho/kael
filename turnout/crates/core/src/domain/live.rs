//! A chat this window holds loaded, as the sessions list sees it: the one on screen and those
//! still running, waiting or not yet looked at behind it.

use super::session::Status;

/// Which chat of this window: stable from the moment it opens, before it is ever saved.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub struct ChatId(pub u64);

/// One loaded chat.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveChat {
    pub id: ChatId,
    /// The engine's key, once saved.
    pub key: Option<String>,
    pub title: String,
    pub folder: String,
    pub status: Status,
    /// What it is doing or waits for, in a few words ("Step 4", "Wants to run a command").
    pub line: String,
    /// It is the one on screen.
    pub on_screen: bool,
    /// Its last turn ended while another chat was on screen, and it hasn't been looked at.
    pub unseen: bool,
    /// When its running turn was asked, or its last one ended, in ms since the epoch.
    pub since_ms: u64,
}
