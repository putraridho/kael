//! OpenCode Go's readiness: the `claude` CLI plus the plan's key.

use super::{avail, Availability, State};
use kael_backend::ProviderId;
use kael_catalog::domain::opencode_go::KEY_SETTING;

pub fn decide_opencode_go(claude_installed: bool, key_set: bool) -> Availability {
    let id = ProviderId::OpenCodeGo;
    if !claude_installed {
        return avail(id, State::NotInstalled, "needs the `claude` CLI on PATH (no Claude login needed)");
    }
    if !key_set {
        return avail(id, State::NoKey, format!("set {KEY_SETTING} (environment or ~/.kael.env)"));
    }
    Availability { plan: Some("go".into()), ..avail(id, State::Ready, format!("{KEY_SETTING} set (via the `claude` CLI)")) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ready_only_with_the_cli_and_the_key() {
        assert_eq!(decide_opencode_go(false, true).state, State::NotInstalled);
        let no_key = decide_opencode_go(true, false);
        assert_eq!(no_key.state, State::NoKey);
        assert!(no_key.detail.contains("OPENCODE_API_KEY"), "{}", no_key.detail);
        let ready = decide_opencode_go(true, true);
        assert_eq!((ready.state, ready.plan.as_deref(), ready.verified), (State::Ready, Some("go"), false));
    }
}
