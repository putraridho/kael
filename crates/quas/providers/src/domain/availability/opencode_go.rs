//! OpenCode Go's readiness: the `claude` CLI plus the plan's key.

use super::{avail, Availability, State};
use kael_backend::ProviderId;
use kael_catalog::domain::opencode_go::KEY_SETTING;

/// The first `claude` that lets nothing from settings a company manages on the machine into the turn:
/// 2.1.150 and 2.1.170 send a key or a header named there to the plan (VERIFIED 2026-12-25).
const FIRST_CLAUDE: [u32; 3] = [2, 1, 200];

/// Whether what `claude --version` printed (`2.1.358 (Claude Code)`) says it is new enough. Text
/// that does not say is not: such a `claude` may be any version.
pub fn new_enough(printed: &str) -> bool {
    let words: Vec<&str> = printed.split_whitespace().collect();
    let named = words.windows(2).find(|w| w[1].starts_with("(Claude")).map(|w| w[0].split('.').map(|n| n.parse().ok()).collect::<Option<Vec<u32>>>());
    named.flatten().is_some_and(|version| version.as_slice() >= FIRST_CLAUDE.as_slice())
}

/// `claude` says whether it is [`new_enough`]; `None` without one.
pub fn decide_opencode_go(claude: Option<bool>, key_set: bool) -> Availability {
    let id = ProviderId::OpenCodeGo;
    let Some(new_enough) = claude else {
        return avail(id, State::NotInstalled, "needs the `claude` CLI on PATH (no Claude login needed)");
    };
    if !key_set {
        return avail(id, State::NoKey, format!("set {KEY_SETTING} (environment or ~/.kael.env)"));
    }
    if !new_enough {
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
        let no_key = decide_opencode_go(Some(true), false);
        assert_eq!(no_key.state, State::NoKey);
        assert!(no_key.detail.contains("OPENCODE_API_KEY"), "{}", no_key.detail);
        let ready = decide_opencode_go(Some(true), true);
        assert_eq!((ready.state, ready.plan.as_deref(), ready.verified), (State::Ready, Some("go"), false));
    }

    #[test]
    fn a_claude_that_may_send_a_company_key_is_not_used() {
        let old = decide_opencode_go(Some(false), true);
        assert_eq!(old.state, State::NotInstalled);
        assert!(old.detail.contains("claude update"), "{}", old.detail);
        for (printed, want) in [
            ("2.1.170 (Claude Code)", false),
            ("1.9.300 (Claude Code)", false),
            ("2.1.200 (Claude Code)\n", true),
            ("2.2.0 (Claude Code)", true),
            ("using node 22.1.0\n2.1.150 (Claude Code)", false),
            ("using node 22.1.0\n2.1.358 (Claude Code)", true),
            ("", false),
            ("dev build", false),
        ] {
            assert_eq!(new_enough(printed), want, "{printed:?}");
        }
    }
}
