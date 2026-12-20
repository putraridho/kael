//! An uncensored host's readiness: the `claude` CLI plus the host's key. The word `uncensored`
//! is ready when any host is.
//! Decided from facts on this machine alone; no host is called.

use super::{avail, Availability, State};
use kael_backend::ProviderId;
use kael_catalog::domain::uncensored::{key_settings, Host};

/// Ready when the `claude` CLI is installed and `keyed` names at least one of `provider`'s hosts
/// (the host itself, or any host for the word `uncensored`) whose key is set.
pub fn decide_uncensored(provider: ProviderId, claude_installed: bool, keyed: Vec<Host>) -> Availability {
    let id = provider;
    let settings = match crate::domain::login_hints::host_key(provider) {
        Some(key) => key.to_string(),
        None => key_settings(),
    };
    if !claude_installed {
        return avail(id, State::NotInstalled, "needs the `claude` CLI on PATH (no Claude login needed)");
    }
    if keyed.is_empty() {
        return avail(id, State::NoKey, format!("set {settings} (environment or ~/.kael.env)"));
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
        let nano = ProviderId::NanoGpt;
        assert_eq!(decide_uncensored(nano, false, vec![HOSTS[1]]).state, State::NotInstalled);
        let none = decide_uncensored(nano, true, vec![]);
        assert_eq!(none.state, State::NoKey);
        assert!(none.detail.contains("NANOGPT_API_KEY") && !none.detail.contains("OATHBREAKER"), "{}", none.detail);
        let word = decide_uncensored(ProviderId::Uncensored, true, vec![]);
        assert!(word.detail.contains("OATHBREAKER_API_KEY or NANOGPT_API_KEY"), "{}", word.detail);
        let ready = decide_uncensored(nano, true, vec![HOSTS[1]]);
        assert_eq!(ready.provider, nano);
        assert_eq!(ready.state, State::Ready);
        assert!(ready.detail.contains("NanoGPT"), "{}", ready.detail);
    }
}
