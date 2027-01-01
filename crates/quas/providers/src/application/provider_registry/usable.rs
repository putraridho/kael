//! What routing may pick right now, and the cooldowns and refusals behind it.

use std::borrow::Cow;
use std::sync::PoisonError;

use kael_backend::ProviderId;
use kael_catalog::domain::model_table::Usable;
use crate::domain::availability::Availability;
use crate::domain::reset_time::cooldowns::Cooldowns;
use crate::domain::usability::usable_from;

use super::{BlockReason, Runtime};

impl Runtime {
    /// This process's cooldowns plus whatever other processes saved to the file. The
    /// file is only re-read when it changed (one `stat` otherwise); with no file this
    /// is just the in-memory set.
    pub(super) fn current_cooldowns(&self) -> Cow<'_, Cooldowns> {
        let Some(path) = &self.cooldown_path else { return Cow::Borrowed(&self.cooldowns) };
        let mut disk = self.disk.lock().unwrap_or_else(PoisonError::into_inner);
        Cow::Owned(self.cooldowns.union(disk.refresh(path, &*self.host)))
    }

    /// All `(provider, model)` pairs currently ruled unusable: explicit session refusals plus
    /// Antigravity third-party models when `agy /usage` reports `3p-*` at 0%.
    pub fn unusable_pairs(&self) -> std::collections::HashSet<(ProviderId, String)> {
        let mut unusable = self.unusable_models.clone();
        if self.gemini_third_party_exhausted.load(std::sync::atomic::Ordering::Relaxed) {
            for (p, id) in kael_catalog::domain::model_table::every_model_of(ProviderId::Gemini) {
                if !id.starts_with("gemini-") {
                    unusable.insert((p, id));
                }
            }
        }
        unusable
    }

    /// The (provider, model) pairs routing may pick right now: none of a provider or model
    /// the person turned off.
    pub fn usable(&self, now_ms: u64) -> Usable {
        let switches = self.switches();
        let model_switches = self.model_switches();
        self.usable_unless(now_ms, |p| switches.is_off(p))
            .filter(|p, id| !model_switches.is_off(p, id))
    }

    /// What [`Runtime::usable`] would be with every provider switched on.
    pub(super) fn usable_ignoring_switches(&self, now_ms: u64) -> Usable {
        self.usable_unless(now_ms, |_| false)
    }

    fn usable_unless(&self, now_ms: u64, off: impl Fn(ProviderId) -> bool) -> Usable {
        let cooldowns = self.current_cooldowns();
        let unusable = self.unusable_pairs();
        let skipped = |p: ProviderId| {
            off(p)
                || self.blocked.contains_key(&p)
                || self.breaker_blocks(p, now_ms)
                || self.network_cooldown_left(p, now_ms).is_some()
                || self.held(p, now_ms).is_some()
                || self.out_of_credit(p)
                || self.credit_unverified(p)
        };
        if !self.avail.iter().any(|a| skipped(a.provider)) {
            return usable_from(&self.avail, &cooldowns, &unusable, now_ms).with_windows(self.windows_in_force());
        }
        let unblocked: Vec<Availability> = self.avail.iter().filter(|a| !skipped(a.provider)).cloned().collect();
        usable_from(&unblocked, &cooldowns, &unusable, now_ms).with_windows(self.windows_in_force())
    }

    /// The tokens a session may fill for `spec`: the window its backend reported, else the catalog's.
    pub fn window_of(&self, spec: &kael_catalog::domain::model_table::ModelSpec) -> u64 {
        self.windows.get(spec.provider, spec.id, &self.fundings.identity(spec.provider)).unwrap_or(spec.context_tokens)
    }

    /// What a CLI reported about the window of the model that just ran, filed under the backend
    /// in force; ignored when the number is not believable.
    pub fn observe_window(&mut self, provider: ProviderId, model: &str, tokens: u64) {
        let backend = self.fundings.identity(provider);
        self.windows.record(provider, model, &backend, tokens);
    }

    fn windows_in_force(&self) -> std::collections::HashMap<(ProviderId, String), u64> {
        self.windows.in_force(|p| self.fundings.identity(p))
    }

    /// How long `p` is still cooling down after a usage limit, in ms; `None` when it is not.
    pub fn cooldown_left(&self, p: ProviderId, now_ms: u64) -> Option<u64> {
        self.current_cooldowns().active(p, now_ms)
    }

    /// Skip `p` until its limit resets, and remember that across runs and processes:
    /// the save merges with the file, and the merged result (which includes limits
    /// other processes saved) becomes this process's set. A failed save costs only the
    /// persistence, so it is reported and otherwise ignored.
    pub fn cool_down(&mut self, p: ProviderId, resets_at: Option<&str>, now_ms: u64) {
        let fallback_reset_s = self.exhausted_plan_reset_s(p, now_ms);
        self.cooldowns.start_with_fallback_in(
            p,
            resets_at,
            fallback_reset_s,
            now_ms,
            &|text, zone| self.host.resolve_reset_time(text, zone),
            &|zone| self.host.reset_zone_exists(zone),
        );
        let Some(path) = &self.cooldown_path else { return };
        match self.host.save_cooldowns(path, &self.cooldowns, now_ms) {
            Ok(merged) => self.cooldowns = merged,
            Err(e) => eprintln!("could not save cooldowns to {}: {e}", path.display()),
        }
    }

    fn exhausted_plan_reset_s(&self, p: ProviderId, now_ms: u64) -> Option<u64> {
        let now_s = now_ms / 1000;
        let plan = self.plan_reading_at(p, now_s)?;
        std::iter::once((plan.utilization, plan.resets_at))
            .chain(plan.other.iter().map(|o| (o.utilization, o.resets_at)))
            .filter(|(u, _)| *u >= 1.0)
            .filter_map(|(_, ts)| ts.filter(|&t| t > now_s))
            .max()
    }

    /// Lift a usage-limit cooldown for `p` in memory and on disk (preserving other
    /// providers' cooldowns).
    pub fn clear_cooldown(&mut self, p: ProviderId) {
        self.cooldowns.clear(p);
        let Some(path) = &self.cooldown_path else { return };
        let now_ms = self.host.now_ms();
        match self.host.clear_cooldown(path, p, now_ms) {
            Ok(remaining) => {
                let mut disk = self.disk.lock().unwrap_or_else(PoisonError::into_inner);
                disk.replace(remaining, self.host.file_stamp(path));
            }
            Err(e) => eprintln!("could not clear cooldowns in {}: {e}", path.display()),
        }
    }

    /// Stop offering `model` of `p` for the rest of this run.
    pub fn mark_unusable(&mut self, p: ProviderId, model: &str) {
        self.unusable_models.insert((p, model.to_string()));
    }

    /// `/new`: the directory-dependent blocks end with the session they were learned in.
    pub fn forget_unusable_here(&mut self) {
        self.blocked.retain(|_, reason| *reason != BlockReason::UnusableHere);
        self.forgive_folders(self.host.now_ms());
    }
}
