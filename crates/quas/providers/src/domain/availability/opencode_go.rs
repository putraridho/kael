//! OpenCode Go's readiness: the `claude` CLI, OpenCode's key, and whether that key has the plan.

use super::{avail, Availability, State};
use kael_backend::ProviderId;
use kael_catalog::domain::opencode_go::KEY_SETTING;

/// How the states read that OpenCode Go has under another name than the other providers.
pub const NOT_READY: &str = "not ready";
pub const KEY_REFUSED: &str = "key refused";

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

/// The plan as `/providers` shows it.
const FREE: &str = "go";
const AT_LIMIT: &str = "go, at a limit";

/// Whether `answer`, just given, says that the plan is there and nothing of it is used up.
pub fn says_free(answer: &Availability) -> bool {
    answer.provider == ProviderId::OpenCodeGo && answer.verified && answer.plan.as_deref() == Some(FREE)
}

/// `installed` says whether there is a `claude`. `plan` is `None` when OpenCode never said: then a turn finds out. The answer counts as verified
/// when OpenCode said it just `now`, and not some time ago.
pub fn decide_opencode_go(key_set: bool, installed: bool, plan: Option<KeyPlan>, now: bool) -> Availability {
    Availability { verified: now && plan.is_some(), ..decided(key_set, installed, plan) }
}

fn decided(key_set: bool, installed: bool, plan: Option<KeyPlan>) -> Availability {
    let id = ProviderId::OpenCodeGo;
    if !key_set {
        return avail(id, State::NoKey, format!("set {KEY_SETTING} (environment or ~/.kael.env)"));
    }
    match plan {
        Some(KeyPlan::Refused) => return avail(id, State::NotLoggedIn, format!("OpenCode refused {KEY_SETTING}")),
        Some(KeyPlan::NoGo) => return avail(id, State::NoPlan, "this OpenCode key has no Go plan"),
        Some(KeyPlan::Go | KeyPlan::AtLimit) | None => {}
    }
    let (state, detail) = if installed {
        let checked = if plan.is_some() { "" } else { "; OpenCode did not say if it has the Go plan" };
        (State::Ready, format!("{KEY_SETTING} set (via the `claude` CLI){checked}"))
    } else {
        (State::NotInstalled, "needs the `claude` CLI on PATH (no Claude login needed)".to_string())
    };
    let plan = plan.map(|plan| if plan == KeyPlan::AtLimit { AT_LIMIT } else { FREE }.to_string());
    Availability { plan, ..avail(id, state, detail) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ready_only_with_the_key_its_plan_and_the_cli() {
        let decide = |key_set, installed, plan| {
            let a = decide_opencode_go(key_set, installed, plan, true);
            (a.state, a.plan)
        };
        let go = || Some("go".to_string());
        assert_eq!(decide(false, false, None), (State::NoKey, None), "who has no key hears nothing of `claude`");
        assert_eq!(decide(true, false, None), (State::NotInstalled, None));
        assert_eq!(decide(true, true, Some(KeyPlan::Go)), (State::Ready, go()));
        assert_eq!(decide(true, true, None), (State::Ready, None), "a plan nobody confirmed is not shown");
        for (plan, now, free) in [(KeyPlan::Go, true, true), (KeyPlan::Go, false, false), (KeyPlan::AtLimit, true, false)] {
            let found = decide_opencode_go(true, true, Some(plan), now);
            assert_eq!((found.state, says_free(&found)), (State::Ready, free), "{plan:?} {now}");
        }
        assert_eq!(decide(true, true, Some(KeyPlan::NoGo)), (State::NoPlan, None));
        assert_eq!(decide(true, true, Some(KeyPlan::Refused)), (State::NotLoggedIn, None));
        assert!(decide_opencode_go(false, true, None, true).detail.contains("OPENCODE_API_KEY"));
    }
}
