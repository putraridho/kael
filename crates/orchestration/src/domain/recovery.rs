//! What startup recovery decides about a saved worker record, from facts the caller
//! gathered off the disk and the process table.

use super::worker::Saved;

/// A worker whose record is older than this is abandoned, its checkout removed: one that was
/// still running when its server died, or that no conversation can come back for.
pub const STALE_AFTER_MS: u64 = 24 * 60 * 60 * 1000;
/// How long a conversation's finished work is kept for it when nobody opens the conversation.
pub const FINISHED_KEPT_MS: u64 = 30 * STALE_AFTER_MS;
/// A directory under the worktrees root that no record names is removed once it is this
/// old; younger ones may belong to a server that is creating them right now.
pub const ORPHAN_GRACE_MS: u64 = 10 * 60 * 1000;

/// Whether `name` is a worker checkout's folder name, as the delegator makes them
/// (`w<pid>_<time>_<instance>-<n>`, hex then decimal). The worktrees root is shared: Flashboard
/// keeps its sessions' worktrees there too (`<repo>/<branch>`), so recovery removes an unlisted
/// folder only when it has this shape. Cleanup touches only the work it made.
pub fn is_worker_checkout(name: &str) -> bool {
    let Some((tag, n)) = name.strip_prefix('w').and_then(|rest| rest.rsplit_once('-')) else { return false };
    let parts: Vec<&str> = tag.split('_').collect();
    parts.len() == 3
        && parts.iter().all(|part| !part.is_empty() && part.chars().all(|c| c.is_ascii_hexdigit()))
        && !n.is_empty()
        && n.chars().all(|c| c.is_ascii_digit())
}

/// A saved record and what recovery learned about it from the disk and the process table.
pub struct Found {
    pub saved: Saved,
    /// The checkout directory is still there.
    pub exists: bool,
    /// The owner is this process or another one still running.
    pub owner_alive: bool,
}

/// What recovery does with a record.
#[derive(Debug, PartialEq, Eq)]
pub enum Fate {
    /// Reload it, so merge and discard still work after a restart.
    Adopt,
    /// Remove its checkout and record.
    Drop,
    /// Leave it alone.
    Keep,
}

impl Found {
    /// A record whose owner is alive is never touched, however old: it is in use. Of a
    /// dead owner's: a finished worker is adopted; one that was still running when its
    /// server died is not reloaded (no planner was ever told its id) and waits to age out;
    /// and old or checkout-less ones are dropped, though finished work never by the server of
    /// its own conversation, for the person was told that it is kept. Only a worker of `conversation`, the key of the
    /// conversation this server plans for, is adopted: another conversation's waits for
    /// that conversation's next server.
    pub fn fate(&self, now_ms: u64, conversation: Option<&str>) -> Fate {
        let s = &self.saved;
        let own = !s.running && s.conversation.is_some() && s.conversation.as_deref() == conversation;
        let kept_ms = if s.running || s.conversation.is_none() { STALE_AFTER_MS } else { FINISHED_KEPT_MS };
        if self.owner_alive {
            Fate::Keep
        } else if (!own && now_ms.saturating_sub(s.created_ms) > kept_ms) || (!s.running && !self.exists) {
            Fate::Drop
        } else if s.running || s.conversation.as_deref() != conversation {
            Fate::Keep
        } else {
            Fate::Adopt
        }
    }
}

/// Everything recovery reads from disk, gathered in one blocking step.
pub struct Scan {
    pub records: Vec<Found>,
    /// Directories under the worktrees root, with their modification time.
    pub dirs: Vec<(std::path::PathBuf, Option<u64>)>,
}

#[cfg(test)]
mod checkout_name_tests {
    use super::is_worker_checkout;

    #[test]
    fn only_a_workers_own_checkout_name_counts() {
        assert!(is_worker_checkout("w3f2a_1b9c0d_0-12"));
        for other in ["jev-switch", "feat-fade-in", "w1-running", "web", "w", "w1_2-3", "wz_1_2-3", "w1_2_3-", "w1_2_3-x"] {
            assert!(!is_worker_checkout(other), "{other}");
        }
    }
}
