//! The Claude probe: `claude auth status`.

use super::{avail, Availability, State};
use kael_backend::ProviderId;

/// What `claude auth status` said.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaudeLogin {
    pub logged_in: bool,
    pub plan: Option<String>,
}

pub fn decide_claude(installed: bool, login: Option<ClaudeLogin>) -> Availability {
    let id = ProviderId::Claude;
    if !installed {
        return avail(id, State::NotInstalled, "`claude` not found on PATH");
    }
    match login {
        None => avail(id, State::Unknown, "could not read `claude auth status`"),
        Some(l) if !l.logged_in => avail(id, State::NotLoggedIn, "run `claude auth login`"),
        Some(l) if l.plan.as_deref().is_some_and(is_free_plan) => Availability {
            plan: l.plan,
            ..avail(id, State::NoPlan, "a Claude Free account cannot use Claude Code: it needs Pro or higher, or an API key")
        },
        Some(l) => Availability { plan: l.plan, ..avail(id, State::Ready, "logged in") },
    }
}

/// Claude Code is not part of the Free plan and gives it no free use (Claude Code's
/// authentication docs list Pro, Max, Ultra, Team, Enterprise and API keys only).
fn is_free_plan(plan: &str) -> bool {
    plan.trim().eq_ignore_ascii_case("free")
}

#[cfg(test)]
mod free_plan_tests {
    use super::*;

    #[test]
    fn a_free_claude_login_has_no_plan_for_claude_code_and_paid_ones_are_ready() {
        let login = |plan: &str| Some(ClaudeLogin { logged_in: true, plan: Some(plan.into()) });
        let free = decide_claude(true, login("free"));
        assert_eq!((free.state, free.plan.as_deref()), (State::NoPlan, Some("free")));
        assert!(free.detail.contains("Pro or higher"));
        for paid in ["pro", "max_5x", "team", "enterprise"] {
            assert_eq!(decide_claude(true, login(paid)).state, State::Ready, "{paid}");
        }
        assert_eq!(decide_claude(true, Some(ClaudeLogin { logged_in: true, plan: None })).state, State::Ready, "an unknown plan is not refused");
    }
}
