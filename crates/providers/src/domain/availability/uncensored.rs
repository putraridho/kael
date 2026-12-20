//! Uncensored mode's readiness: the `claude` CLI plus the key of at least one built-in host.
//! Decided from facts on this machine alone; no host is called.

use super::{avail, Availability, State};
use kael_backend::ProviderId;
use kael_catalog::domain::uncensored::{key_settings, Host};

/// Ready when the `claude` CLI is installed and `keyed` names at least one host whose key is set.
pub fn decide_uncensored(claude_installed: bool, keyed: Vec<Host>) -> Availability {
    let id = ProviderId::Uncensored;
    if !claude_installed {
        return avail(id, State::NotInstalled, "needs the `claude` CLI on PATH (no Claude login needed)");
    }
    if keyed.is_empty() {
        return avail(id, State::NoKey, format!("set {} (environment or ~/.kael.env)", key_settings()));
    }
    let names = keyed.iter().map(|h| h.label).collect::<Vec<_>>().join(", ");
    Availability { plan: Some("pay-per-token".into()), ..avail(id, State::Ready, format!("key set for {names} (via the `claude` CLI)")) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kael_catalog::domain::uncensored::HOSTS;

    #[test]
    fn ready_only_with_the_cli_and_a_hosts_key() {
        assert_eq!(decide_uncensored(false, vec![HOSTS[1]]).state, State::NotInstalled);
        let none = decide_uncensored(true, vec![]);
        assert_eq!(none.state, State::NoKey);
        assert!(none.detail.contains("OATHBREAKER_API_KEY or NANOGPT_API_KEY"), "{}", none.detail);
        let ready = decide_uncensored(true, vec![HOSTS[1]]);
        assert_eq!(ready.state, State::Ready);
        assert!(ready.detail.contains("NanoGPT"), "{}", ready.detail);
    }
}
