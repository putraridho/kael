//! Tests of the status facts by subject, with the shared fixtures here.

use kael_backend::ProviderId;
use kael_backend::ProviderId::{Claude, Codex, DeepSeek, Gemini, Grok};
use kael_providers::application::provider_registry::Runtime;
use kael_providers::domain::availability::{Availability, State};
use kael_turn::application::engine::Engine;
use std::path::PathBuf;

mod doctor;
mod pager;
mod prompt;
mod providers;
mod startup;
mod turns;

pub(super) const NOW: u64 = 1_760_000_000_000;

pub(super) fn av(provider: ProviderId, state: State) -> Availability {
    Availability { provider, state, plan: None, models: None, detail: String::new(), verified: true }
}

pub(super) fn runtime() -> Runtime {
    Runtime::for_tests(vec![
        av(Claude, State::Ready),
        av(DeepSeek, State::NoKey),
        av(Codex, State::Ready),
        av(Gemini, State::NotInstalled),
        av(Grok, State::NotLoggedIn),
    ])
}

pub(super) fn engine(rt: Runtime) -> Engine {
    use kael_judgment::application::judge::Router;
    use kael_judgment::infrastructure::typesafe_http::TypeSafe;
    Engine::new(rt, Router::new(TypeSafe::with_url("k", "http://127.0.0.1:1"), 1.0), PathBuf::from("/home/me/proj"), kael_turn::infrastructure::engine_adapters::real())
        .with_turn_log(None)
}
