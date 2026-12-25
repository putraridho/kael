//! OpenCode Go's readiness: the `claude` CLI, OpenCode's key, and whether that key has the plan.

use super::{avail, Availability, State};
use kael_backend::{ErrorKind, ProviderId, TurnError};
use kael_catalog::domain::opencode_go::KEY_SETTING;

/// The first `claude` that Go turns may run on. Older ones hand the plan's key to an MCP server
/// that is set up with `ANTHROPIC_AUTH_TOKEN` (2.1.220), or send OpenCode the Anthropic key saved
/// in Claude Code or one that a company sets (2.1.150, 2.1.170). VERIFIED 2026-12-25.
const FIRST_CLAUDE: [u32; 3] = [2, 1, 260];

/// How the states read that OpenCode Go has under another name than the other providers.
pub const NOT_READY: &str = "not ready";
pub const KEY_REFUSED: &str = "key refused";

/// What Kael found of the `claude` CLI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Claude {
    Missing,
    /// What it printed for `--version`.
    Printed(String),
}

/// What OpenCode says of the key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyPlan {
    Go,
    /// It has the plan, and one of the plan's allowances is used up.
    AtLimit,
    /// The key works, and its workspace has no Go plan: OpenCode's pay-as-you-go keys look the same.
    NoGo,
    /// OpenCode does not take the key.
    Refused,
}

/// The version in what `claude --version` printed (`2.1.358 (Claude Code)`).
fn version_in(printed: &str) -> Option<Vec<u32>> {
    let words: Vec<&str> = printed.split_whitespace().collect();
    let named = words.windows(2).find(|w| w[1].starts_with("(Claude"))?[0];
    named.split('.').map(|n| n.parse().ok()).collect()
}

/// `2.1.260`, for a message.
pub fn first_claude() -> String {
    FIRST_CLAUDE.map(|n| n.to_string()).join(".")
}

/// Why a `claude` that printed this may not run Go turns: it is too old, or it did not say its
/// version, so it may be.
fn version_problem(printed: &str) -> Option<(State, String)> {
    match version_in(printed) {
        Some(version) if version.as_slice() >= FIRST_CLAUDE.as_slice() => None,
        Some(_) => Some((State::NotInstalled, format!("needs `claude` {} or newer; run `claude update`", first_claude()))),
        None => {
            let said: String = printed.trim().lines().next().unwrap_or("nothing").chars().take(120).collect();
            Some((State::Unknown, format!("could not read the version of `claude` (`claude --version` printed: {said})")))
        }
    }
}

/// The [`kael_backend::VersionRule`] of Go turns.
pub fn version_rule(printed: &str) -> Result<(), TurnError> {
    let Some((state, why)) = version_problem(printed) else { return Ok(()) };
    let kind = if state == State::NotInstalled { ErrorKind::UnusableHere } else { ErrorKind::Other };
    Err(TurnError::new(kind, format!("{} {why}", ProviderId::OpenCodeGo)))
}

/// The plan as `/providers` shows it.
const FREE: &str = "go";
const AT_LIMIT: &str = "go, at a limit";

/// Whether `answer`, just given, says that the plan is there and nothing of it is used up.
pub fn says_free(answer: &Availability) -> bool {
    answer.provider == ProviderId::OpenCodeGo && answer.verified && answer.plan.as_deref() == Some(FREE)
}

/// `plan` is `None` when OpenCode never said: then a turn finds out. The answer counts as verified
/// when OpenCode said it just `now`, and not some time ago.
pub fn decide_opencode_go(key_set: bool, claude: &Claude, plan: Option<KeyPlan>, now: bool) -> Availability {
    Availability { verified: now && plan.is_some(), ..decided(key_set, claude, plan) }
}

fn decided(key_set: bool, claude: &Claude, plan: Option<KeyPlan>) -> Availability {
    let id = ProviderId::OpenCodeGo;
    if !key_set {
        return avail(id, State::NoKey, format!("set {KEY_SETTING} (environment or ~/.kael.env)"));
    }
    match plan {
        Some(KeyPlan::Refused) => return avail(id, State::NotLoggedIn, format!("OpenCode refused {KEY_SETTING}")),
        Some(KeyPlan::NoGo) => return avail(id, State::NoPlan, "this OpenCode key has no Go plan"),
        Some(KeyPlan::Go | KeyPlan::AtLimit) | None => {}
    }
    let (state, detail) = match claude {
        Claude::Missing => (State::NotInstalled, "needs the `claude` CLI on PATH (no Claude login needed)".to_string()),
        Claude::Printed(text) => version_problem(text).unwrap_or_else(|| {
            let checked = if plan.is_some() { "" } else { "; OpenCode did not say if it has the Go plan" };
            (State::Ready, format!("{KEY_SETTING} set (via the `claude` CLI){checked}"))
        }),
    };
    let plan = plan.map(|plan| if plan == KeyPlan::AtLimit { AT_LIMIT } else { FREE }.to_string());
    Availability { plan, ..avail(id, state, detail) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn new() -> Claude {
        Claude::Printed("2.1.358 (Claude Code)".into())
    }

    #[test]
    fn ready_only_with_the_key_its_plan_and_the_cli() {
        let decide = |key_set, claude: &Claude, plan| {
            let a = decide_opencode_go(key_set, claude, plan, true);
            (a.state, a.plan)
        };
        let go = || Some("go".to_string());
        assert_eq!(decide(false, &Claude::Missing, None), (State::NoKey, None), "who has no key hears nothing of `claude`");
        assert_eq!(decide(true, &Claude::Missing, None), (State::NotInstalled, None));
        assert_eq!(decide(true, &new(), Some(KeyPlan::Go)), (State::Ready, go()));
        assert_eq!(decide(true, &new(), None), (State::Ready, None), "a plan nobody confirmed is not shown");
        for (plan, now, free) in [(KeyPlan::Go, true, true), (KeyPlan::Go, false, false), (KeyPlan::AtLimit, true, false)] {
            let found = decide_opencode_go(true, &new(), Some(plan), now);
            assert_eq!((found.state, says_free(&found)), (State::Ready, free), "{plan:?} {now}");
        }
        assert_eq!(decide(true, &new(), Some(KeyPlan::NoGo)), (State::NoPlan, None));
        assert_eq!(decide(true, &new(), Some(KeyPlan::Refused)), (State::NotLoggedIn, None));
        assert_eq!(decide(true, &Claude::Printed("2.1.259 (Claude Code)".into()), Some(KeyPlan::Go)), (State::NotInstalled, go()));
        assert_eq!(decide(true, &Claude::Printed(String::new()), Some(KeyPlan::Go)), (State::Unknown, go()));
        assert!(decide_opencode_go(false, &new(), None, true).detail.contains("OPENCODE_API_KEY"));
    }

    #[test]
    fn only_a_claude_that_says_it_is_new_enough_runs() {
        for ok in ["2.1.260 (Claude Code)\n", "2.2.0 (Claude Code)", "using node 22.1.0\n2.1.358 (Claude Code)"] {
            assert_eq!(version_rule(ok), Ok(()), "{ok}");
        }
        for old in ["2.1.259 (Claude Code)", "1.9.300 (Claude Code)", "using node 22.1.0\n2.1.150 (Claude Code)"] {
            let error = version_rule(old).unwrap_err();
            assert_eq!(error.kind, ErrorKind::UnusableHere, "{old}");
            assert!(error.message.contains("needs `claude` 2.1.260 or newer; run `claude update`"), "{}", error.message);
        }
        for unclear in ["", "dev build", "no space left on device\n"] {
            let error = version_rule(unclear).unwrap_err();
            assert_eq!(error.kind, ErrorKind::Other, "{unclear}");
            assert!(!error.message.contains("claude update"), "{}", error.message);
        }
        assert!(version_rule("\nno space left on device\n").unwrap_err().message.contains("no space left on device"));
    }
}
