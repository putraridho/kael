//! OpenCode Go's readiness: the `claude` CLI plus the plan's key.

use super::{avail, Availability, State};
use kael_backend::ProviderId;
use kael_catalog::domain::opencode_go::KEY_SETTING;

/// The first `claude` that lets nothing from settings a company manages on the machine into the turn:
/// 2.1.150 and 2.1.170 send a key or a header named there to the plan (VERIFIED 2026-12-25).
const FIRST_CLAUDE: [u32; 3] = [2, 1, 200];

/// Whether what `claude --version` printed (`2.1.358 (Claude Code)`) is too old; text without a
/// version is not.
pub fn too_old(printed: &str) -> bool {
    let numbers = printed.split_whitespace().next().unwrap_or_default().split('.').map(|n| n.parse().ok()).collect::<Option<Vec<u32>>>();
    numbers.is_some_and(|v| v.len() == 3 && v.as_slice() < FIRST_CLAUDE.as_slice())
}

/// `claude_too_old` is `None` without a `claude`.
pub fn decide_opencode_go(claude_too_old: Option<bool>, key_set: bool) -> Availability {
    let id = ProviderId::OpenCodeGo;
    let Some(too_old) = claude_too_old else {
        return avail(id, State::NotInstalled, "needs the `claude` CLI on PATH (no Claude login needed)");
    };
    if !key_set {
        return avail(id, State::NoKey, format!("set {KEY_SETTING} (environment or ~/.kael.env)"));
    }
    if too_old {
        let [a, b, c] = FIRST_CLAUDE;
        return avail(id, State::NotInstalled, format!("needs `claude` {a}.{b}.{c} or newer; run `claude update`"));
    }
    Availability { plan: Some("go".into()), ..avail(id, State::Ready, format!("{KEY_SETTING} set (via the `claude` CLI)")) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ready_only_with_the_cli_and_the_key() {
        assert_eq!(decide_opencode_go(None, true).state, State::NotInstalled);
        let no_key = decide_opencode_go(Some(false), false);
        assert_eq!(no_key.state, State::NoKey);
        assert!(no_key.detail.contains("OPENCODE_API_KEY"), "{}", no_key.detail);
        let ready = decide_opencode_go(Some(false), true);
        assert_eq!((ready.state, ready.plan.as_deref(), ready.verified), (State::Ready, Some("go"), false));
    }

    #[test]
    fn a_claude_that_may_send_a_company_key_is_not_used() {
        let old = decide_opencode_go(Some(true), true);
        assert_eq!(old.state, State::NotInstalled);
        assert!(old.detail.contains("claude update"), "{}", old.detail);
        for (printed, want) in [("2.1.170 (Claude Code)", true), ("1.9.300", true), ("2.1.200 (Claude Code)", false), ("2.2.0", false), ("3.0.0", false), ("", false), ("dev build", false)] {
            assert_eq!(too_old(printed), want, "{printed:?}");
        }
    }
}
