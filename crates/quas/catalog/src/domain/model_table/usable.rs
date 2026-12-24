use std::collections::{HashMap, HashSet};

use super::models::models;
use super::ModelSpec;
use kael_shared::ProviderId;

/// The (provider, model id) pairs the user can use. Built by the caller from
/// logins, keys and entitlements; this module does not discover them.
#[derive(Debug, Default, Clone)]
pub struct Usable {
    set: HashSet<(ProviderId, String)>,
    /// Models marked `only_when_listed` that may still be explicitly pinned (when a provider
    /// did not advertise an explicit model list), never auto-routed.
    pin_only: HashSet<(ProviderId, String)>,
    /// Context windows learned from the machine's own backend, which replace the catalog's
    /// for those models (see [`Usable::window_of`]).
    windows: HashMap<(ProviderId, String), u64>,
    /// Tokens a provider's outgoing request holds beyond the shared session size (see
    /// [`Usable::with_reserves`]).
    reserves: HashMap<ProviderId, u64> }

impl Usable {
    pub fn new<S: AsRef<str>>(iter: impl IntoIterator<Item = (ProviderId, S)>) -> Self {
        Self { set: iter.into_iter().map(|(p, id)| (p, id.as_ref().to_string())).collect(), pin_only: HashSet::new(), windows: HashMap::new(),
            reserves: HashMap::new() }
    }

    /// Adds `only_when_listed` models that explicit `/model` pins may still target when a
    /// provider has no advertised model list.
    pub fn with_pin_only<S: AsRef<str>>(mut self, iter: impl IntoIterator<Item = (ProviderId, S)>) -> Self {
        self.pin_only.extend(iter.into_iter().map(|(p, id)| (p, id.as_ref().to_string())));
        self
    }

    /// The same set with these context windows (tokens a session may fill) for the models they
    /// name; a model with none keeps the catalog's.
    pub fn with_windows(mut self, windows: HashMap<(ProviderId, String), u64>) -> Self {
        self.windows = windows;
        self
    }

    /// The same set with, per provider, the tokens its outgoing request adds to the session's
    /// size: the handoff it must be caught up with, the tool definitions, the room for the
    /// answer. A provider with none adds nothing.
    pub fn with_reserves(mut self, reserves: HashMap<ProviderId, u64>) -> Self {
        self.reserves = reserves;
        self
    }

    /// Whether a session of `context_tokens` plus what `spec`'s provider adds to its request
    /// fits `spec`'s window.
    pub fn fits(&self, spec: &ModelSpec, context_tokens: u64) -> bool {
        let reserve = self.reserves.get(&spec.provider).copied().unwrap_or(0);
        self.window_of(spec) >= context_tokens.saturating_add(reserve)
    }

    /// The tokens a session may fill for `spec`: what the backend reported when it did, else
    /// the catalog's.
    pub fn window_of(&self, spec: &ModelSpec) -> u64 {
        self.windows.get(&(spec.provider, spec.id.to_string())).copied().unwrap_or(spec.context_tokens)
    }

    /// Every default catalog model of the given providers, for callers that know only
    /// which providers are logged in. Models marked `only_when_listed` are left out of
    /// auto-routing until a provider's own model list advertises them, but kept for explicit
    /// `/model` pins.
    pub fn all_of(providers: impl IntoIterator<Item = ProviderId>) -> Self {
        let providers: Vec<_> = providers.into_iter().collect();
        Self::new(models().iter().filter(|m| providers.contains(&m.provider) && !m.only_when_listed).map(|m| (m.provider, m.id)))
            .with_pin_only(models().iter().filter(|m| providers.contains(&m.provider) && m.only_when_listed).map(|m| (m.provider, m.id)))
    }

    pub fn contains(&self, spec: &ModelSpec) -> bool {
        self.set.contains(&(spec.provider, spec.id.to_string()))
    }

    /// Whether `spec` may serve an explicit `/model` pin (in `set` or `pin_only`).
    pub fn contains_for_pin(&self, spec: &ModelSpec) -> bool {
        let key = (spec.provider, spec.id.to_string());
        self.set.contains(&key) || self.pin_only.contains(&key)
    }

    /// The models for which `keep(provider, model id)` is true (policy and user rules).
    pub fn filter(&self, keep: impl Fn(ProviderId, &str) -> bool) -> Self {
        Self {
            set: self.set.iter().filter(|(p, id)| keep(*p, id)).cloned().collect(),
            pin_only: self.pin_only.iter().filter(|(p, id)| keep(*p, id)).cloned().collect(),
            windows: self.windows.clone(),
            reserves: self.reserves.clone(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.set.is_empty()
    }

    /// Whether any model of `provider` is in the set.
    pub fn has_provider(&self, provider: ProviderId) -> bool {
        self.set.iter().any(|(p, _)| *p == provider)
    }

    /// Only the models of `keep` (for orchestration: a planner must come from providers
    /// that can have the delegate tool attached).
    pub fn only_providers(&self, keep: &[ProviderId]) -> Self {
        Self {
            set: self.set.iter().filter(|(p, _)| keep.contains(p)).cloned().collect(),
            pin_only: self.pin_only.iter().filter(|(p, _)| keep.contains(p)).cloned().collect(),
            windows: self.windows.clone(),
            reserves: self.reserves.clone(),
        }
    }

    /// The same set minus `excluded` (for one turn's failover: models that just failed).
    pub fn without(&self, excluded: &HashSet<(ProviderId, String)>) -> Self {
        Self {
            set: self.set.difference(excluded).cloned().collect(),
            pin_only: self.pin_only.difference(excluded).cloned().collect(),
            windows: self.windows.clone(),
            reserves: self.reserves.clone(),
        }
    }
}

