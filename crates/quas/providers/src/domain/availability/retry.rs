//! The slow-probe retry policy and the merging of late or refreshed answers.

use std::time::Duration;

use super::{Availability, State};
use kael_backend::ProviderId;

/// A probe that ended [`State::Unknown`] is tried once more, in the background, with this
/// longer cap. `codex` and `claude` are often lazy wrappers (mise) whose first run can take
/// longer than [`super::PROBE_CAP`] while they install or warm up; waiting that long at startup
/// would stall the banner, and never asking again would leave the provider unused all session.
pub const RETRY_CAP: Duration = Duration::from_secs(20);

/// The providers whose first probe could not tell, and so deserve the retry.
pub fn retry_candidates(first: &[Availability]) -> Vec<ProviderId> {
    first.iter().filter(|a| a.state == State::Unknown).map(|a| a.provider).collect()
}

/// Fold a late answer into `current`: it only fills in a provider that is still
/// [`State::Unknown`] (a `/providers refresh` may have found a definite answer since), and an
/// answer that is itself Unknown teaches nothing. True when something changed.
pub fn merge_late(current: &mut [Availability], late: Availability) -> bool {
    if late.state == State::Unknown {
        return false;
    }
    match current.iter_mut().find(|a| a.provider == late.provider && a.state == State::Unknown) {
        Some(slot) => {
            *slot = late;
            true
        }
        None => false,
    }
}

/// Fold a fresh answer into `current` (which came from the cache): it replaces the provider's
/// entry when it says something different. An Unknown answer teaches nothing and is dropped.
/// A Go answer whose model list could not be read keeps the list from before, so a model that
/// left the plan does not come back. True when something changed.
pub fn merge_refresh(current: &mut [Availability], mut fresh: Availability) -> bool {
    if fresh.state == State::Unknown {
        return false;
    }
    if fresh.provider == ProviderId::OpenCodeGo && fresh.state == State::Ready && fresh.models.is_none() {
        fresh.models = current.iter().find(|a| a.provider == fresh.provider).and_then(|a| a.models.clone());
    }
    match current.iter_mut().find(|a| a.provider == fresh.provider) {
        Some(slot) if *slot != fresh => {
            *slot = fresh;
            true
        }
        _ => false,
    }
}
