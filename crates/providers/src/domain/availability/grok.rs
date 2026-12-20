//! The Grok probe, decided from the filesystem alone (see the module docs).

use super::{avail, Availability, State};
use kael_backend::ProviderId;

/// Grok is decided from the filesystem alone (see the module docs).
#[derive(Debug, Clone, Copy, Default)]
pub struct GrokFacts {
    /// A real binary exists, not just the lazy mise command-wrapper.
    pub real_binary: bool,
    /// A saved login exists. Merely having a settings directory proves no authentication.
    pub home_dir: bool,
    /// `XAI_API_KEY` is set in the environment or `~/.kael.env`.
    pub api_key: bool,
}

pub fn decide_grok(f: GrokFacts) -> Availability {
    let id = ProviderId::Grok;
    match (f.real_binary, f.api_key, f.home_dir) {
        (false, _, _) => avail(id, State::NotInstalled, "no installed `grok` (only a lazy mise wrapper, if anything)"),
        (true, true, _) => avail(id, State::Ready, "installed, XAI_API_KEY set"),
        (true, false, true) => avail(id, State::Ready, "installed, saved Grok login present"),
        (true, false, false) => avail(id, State::NotLoggedIn, "installed, but no saved Grok login or XAI_API_KEY: sign in or set the key"),
    }
}

/// The plan a Grok login's `tier` claim names (grok-build's own tier numbers). `None` for a
/// number this build does not know, so an unknown plan is never guessed. A free login is still
/// usable: it gets a free allowance per model, and Kael leaves a model out when it is spent.
pub fn grok_plan_of_tier(tier: u64) -> Option<&'static str> {
    Some(match tier {
        0 => "free",
        1 => "supergrok",
        2 => "x_basic",
        3 => "x_premium",
        4 => "x_premium_plus",
        5 => "supergrok_heavy",
        6 => "supergrok_lite",
        7 => "supergrok_plus",
        _ => return None,
    })
}

/// What `grok models` said, asked only of an installed CLI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GrokListing {
    /// The models this login may use.
    Listed(Vec<String>),
    /// It ran and named no model: a CLI that is not signed in, or another program called
    /// `grok` (a community CLI opens its chat screen instead of listing models).
    Unlisted,
    /// It did not answer in time or could not be started: nothing is learned.
    NoAnswer,
}

/// Fold the model listing into a Ready answer. A saved login or key alone does not prove
/// that this CLI can serve the catalog's models; an unsuccessful probe leaves it out.
pub fn with_listing(found: Availability, api_key: bool, listing: GrokListing) -> Availability {
    if found.state != State::Ready {
        return found;
    }
    match listing {
        GrokListing::Listed(models) => Availability { models: Some(models), ..found },
        GrokListing::Unlisted if !api_key => avail(
            ProviderId::Grok,
            State::NotLoggedIn,
            "`grok models` listed no models: this `grok` is not signed in (sign in, or set XAI_API_KEY)",
        ),
        GrokListing::Unlisted => avail(ProviderId::Grok, State::Unknown, "`grok models` listed no models; this CLI has not proven it can serve them"),
        GrokListing::NoAnswer => avail(ProviderId::Grok, State::Unknown, "`grok models` could not be verified; retry with /providers refresh"),
    }
}
