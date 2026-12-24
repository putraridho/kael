//! Which providers are cooling down and until when, kept in memory and in a shared
//! JSON file.

use std::collections::HashMap;
use super::{parsed_cooldown_ms_in, Resolver, ZoneExists, DEFAULT_MS};
use kael_shared::ProviderId;

/// When each provider's usage limit resets (epoch ms).
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Cooldowns {
    until_ms: HashMap<ProviderId, u64>,
}

impl Cooldowns {
    /// Start (or restart) a cooldown using the supplied wall-clock facts.
    pub fn start_in(&mut self, p: ProviderId, resets_at: Option<&str>, now_ms: u64, resolve: Resolver, zone_exists: ZoneExists) {
        self.start_with_fallback_in(p, resets_at, None, now_ms, resolve, zone_exists);
    }

    /// Start (or restart) a cooldown using `resets_at`, falling back to `fallback_reset_s`
    /// (such as an exhausted plan window's epoch reset) when `resets_at` is absent or
    /// unreadable, and otherwise [`DEFAULT_MS`].
    pub fn start_with_fallback_in(
        &mut self,
        p: ProviderId,
        resets_at: Option<&str>,
        fallback_reset_s: Option<u64>,
        now_ms: u64,
        resolve: Resolver,
        zone_exists: ZoneExists,
    ) {
        let wait = parsed_cooldown_ms_in(resets_at, now_ms, resolve, zone_exists)
            .or_else(|| {
                let epoch = fallback_reset_s?.to_string();
                parsed_cooldown_ms_in(Some(&epoch), now_ms, resolve, zone_exists)
            })
            .unwrap_or(DEFAULT_MS);
        self.until_ms.insert(p, now_ms.saturating_add(wait));
    }

    /// Milliseconds left if the provider is cooling down, else `None`.
    pub fn active(&self, p: ProviderId, now_ms: u64) -> Option<u64> {
        self.until_ms.get(&p).and_then(|u| u.checked_sub(now_ms)).filter(|left| *left > 0)
    }

    /// Forget a cooldown in this copy. To lift a persisted cooldown across runs and
    /// processes, pair this with `ProviderHost::clear_cooldown` via
    /// [`crate::application::provider_registry::Runtime::clear_cooldown`].
    pub fn clear(&mut self, p: ProviderId) -> Option<u64> {
        self.until_ms.remove(&p)
    }

    /// Per provider, the later of the two expiries (expired entries kept).
    pub fn union(&self, other: &Self) -> Self {
        let mut until_ms = self.until_ms.clone();
        for (p, u) in &other.until_ms {
            let e = until_ms.entry(*p).or_insert(*u);
            *e = (*e).max(*u);
        }
        Self { until_ms }
    }

    /// The later expiry per provider across both sets, minus entries already over.
    pub fn merged(&self, other: &Self, now_ms: u64) -> Self {
        let mut m = self.union(other);
        m.until_ms.retain(|_, u| *u > now_ms);
        m
    }

    pub fn entries(&self) -> &HashMap<ProviderId, u64> {
        &self.until_ms
    }
}

impl From<HashMap<ProviderId, u64>> for Cooldowns {
    fn from(until_ms: HashMap<ProviderId, u64>) -> Self {
        Self { until_ms }
    }
}
