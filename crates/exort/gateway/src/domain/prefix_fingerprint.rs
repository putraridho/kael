//! Cache-break diagnostics: where did this request's prefix first differ from the
//! closest earlier request of the same session and class?
//!
//! Anthropic's prompt cache matches on the request prefix (tools, system, then
//! messages in order). A cache read shorter than the previous request's context
//! means something early in the prefix changed. The usage log has token counts but
//! not content, so each request is fingerprinted and, when the prefix diverges, a
//! description of what kind of block moved is produced. Only hashes are kept in memory
//! and only a short description of the first differing block reaches the log.
//!
//! Reading a request body into a [`RequestFp`] and writing a [`PrefixDiff`] to the log is
//! the infrastructure adapter's job; this module compares fingerprints.

use std::collections::{HashMap, VecDeque};
use std::sync::{Mutex, PoisonError};

/// Earlier requests remembered per session and class. Parallel subagents interleave,
/// so one chain is not enough; more than this and the match gets slow and noisy.
const KEEP: usize = 12;

/// Maximum distinct `session|class` keys retained by a long-lived gateway process.
const MAX_KEYS: usize = 256;

/// One message of a request: its hash and the hash of each of its content blocks.
pub struct MessageFp {
    pub hash: u64,
    pub blocks: Vec<u64>,
}

/// A request reduced to what the comparison needs.
pub struct RequestFp {
    pub system: u64,
    pub tools: u64,
    pub msgs: Vec<MessageFp>,
}

/// The message at the divergence point (its position in the request) and the first
/// block that differs from the earlier request's message at the same position, if any.
/// Describing that message and block for the log is the adapter's job: it has the body.
pub struct Divergence {
    pub message: usize,
    pub blocks: usize,
    pub prev_blocks: Option<usize>,
    pub block_index: Option<usize>,
}

pub struct PrefixDiff {
    pub intact: bool,
    pub tail_only: bool,
    pub system_changed: bool,
    pub tools_changed: bool,
    pub prev_messages: usize,
    pub shared_messages: usize,
    pub first_diff: Option<Divergence>,
}

/// What is kept of an earlier request.
struct Fp {
    system: u64,
    tools: u64,
    msgs: Vec<u64>,
    /// Per message, the hash of each content block (to find the block that changed).
    blocks: Vec<Vec<u64>>,
}

#[derive(Default)]
struct RecentState {
    entries: HashMap<String, VecDeque<Fp>>,
    order: VecDeque<String>,
}

impl RecentState {
    fn touch(&mut self, key: &str) {
        if let Some(pos) = self.order.iter().position(|existing| existing == key) {
            self.order.remove(pos);
        }
        self.order.push_back(key.to_owned());
        while self.entries.len() > MAX_KEYS {
            if let Some(oldest) = self.order.pop_front() {
                self.entries.remove(&oldest);
            } else {
                break;
            }
        }
    }
}

#[derive(Default)]
pub struct PrefixWatch {
    recent: Mutex<RecentState>,
}

fn describe_message(message: usize, blocks: Option<&Vec<u64>>, old_blocks: Option<&Vec<u64>>) -> Option<Divergence> {
    let blocks = blocks?;
    let at = (0..blocks.len()).find(|&j| old_blocks.and_then(|o| o.get(j)) != Some(&blocks[j]));
    Some(Divergence { message, blocks: blocks.len(), prev_blocks: old_blocks.map(Vec::len), block_index: at })
}

impl PrefixWatch {
    pub fn new() -> Self {
        Self::default()
    }

    /// Compare `req` with the earlier request of this session and class that shares
    /// the most prefix, remember it, and describe the difference. Returns `None` for
    /// a request with no comparable predecessor.
    pub fn observe(&self, session: &str, class: &str, req: RequestFp) -> Option<PrefixDiff> {
        let (msgs, blocks) = req.msgs.into_iter().map(|m| (m.hash, m.blocks)).unzip();
        let fp = Fp { system: req.system, tools: req.tools, msgs, blocks };
        let key = format!("{session}|{class}");
        let mut state = self.recent.lock().unwrap_or_else(PoisonError::into_inner);
        let list = state.entries.entry(key.clone()).or_default();

        let common = |p: &Fp| p.msgs.iter().zip(&fp.msgs).take_while(|(a, b)| a == b).count();
        let best = list.iter().enumerate().max_by_key(|(i, p)| ((p.system == fp.system) as u8 + (p.tools == fp.tools) as u8, common(p), *i));
        let out = best.map(|(_, p)| {
            let n = common(p);
            let (sys, tools) = (p.system != fp.system, p.tools != fp.tools);
            let intact = !sys && !tools && n == p.msgs.len();
            let diverged = if !intact && !sys && !tools {
                describe_message(n, fp.blocks.get(n), p.blocks.get(n))
            } else {
                None
            };
            let tail_only = !intact && !sys && !tools && n + 1 == p.msgs.len();
            PrefixDiff {
                intact,
                tail_only,
                system_changed: sys,
                tools_changed: tools,
                prev_messages: p.msgs.len(),
                shared_messages: n,
                first_diff: diverged,
            }
        });

        list.push_back(fp);
        if list.len() > KEEP {
            list.pop_front();
        }
        state.touch(&key);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn req(system: u64) -> RequestFp {
        RequestFp { system, tools: 1, msgs: vec![MessageFp { hash: 10, blocks: vec![1] }] }
    }

    #[test]
    fn evicts_oldest_session_keys_past_max_keys() {
        let watch = PrefixWatch::new();
        for i in 0..(MAX_KEYS + 16) {
            assert!(watch.observe(&format!("s{i}"), "main", req(i as u64)).is_none());
        }
        let state = watch.recent.lock().unwrap_or_else(PoisonError::into_inner);
        assert_eq!(state.entries.len(), MAX_KEYS);
        assert!(!state.entries.contains_key("s0|main"));
        assert!(state.entries.contains_key(&format!("s{}|main", MAX_KEYS + 15)));
    }

    #[test]
    fn poisoned_mutex_recovers_instead_of_panicking() {
        let watch = std::sync::Arc::new(PrefixWatch::new());
        let cloned = watch.clone();
        let _ = std::thread::spawn(move || {
            let _guard = cloned.recent.lock().unwrap();
            panic!("poison lock");
        })
        .join();
        let diff = watch.observe("s1", "main", RequestFp { system: 1, tools: 2, msgs: vec![MessageFp { hash: 3, blocks: vec![4] }] });
        assert!(diff.is_none());
        let diff2 = watch.observe("s1", "main", RequestFp { system: 1, tools: 2, msgs: vec![MessageFp { hash: 3, blocks: vec![4] }] });
        assert!(diff2.is_some_and(|d| d.intact));
    }
}
