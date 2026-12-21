//! A Jev-gated LLM router for Claude models.
//!
//! Two problems a naive router hits, both solved here:
//! 1. **Lost memory on switch** — the model has no memory; the *transcript* does.
//!    [`transcript::Transcript`] is one canonical history that is sent in full to
//!    whichever model a turn routes to, so continuity survives every switch.
//! 2. **Guessed thresholds** — the route-to-cheap confidence cutoff is not guessed;
//!    the `tune` binary sweeps it over a labeled set and reports the savings/miss
//!    curve so you read the number off your own data.

/// mimalloc instead of the system allocator, for every binary. Kael and the gateway
/// allocate heavily and briefly (JSON trees of multi-megabyte request bodies and of every
/// audit line, rows of every frame): on those patterns it measured 1.6-2x faster than
/// glibc malloc (a 1.3 MB request body parsed and dropped, 30k audit lines parsed).
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

pub use kael_shared as shared;
pub use kael_catalog as catalog;
pub use kael_approval as approval;
pub use kael_changes as changes;
pub use kael_checks as checks;
pub use kael_judgment as judgment;
pub use kael_backend as backend;
pub use kael_routing as routing;
pub use kael_providers as providers;
pub use kael_session as session;
pub use kael_orchestration as orchestration;
pub use kael_doctor as doctor;
pub use kael_chat as chat;
pub use kael_turn as turn;
pub use kael_gateway as gateway;
pub use kael_tui as tui;
pub use kael_calibration as calibration;
pub use kael_acp as acp;
