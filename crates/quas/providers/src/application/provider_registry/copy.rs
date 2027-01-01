//! A copy of the runtime for looking at it, and probing again, while the original serves a turn.

use std::sync::{Mutex, PoisonError};

use kael_backend::ProviderId;

use super::Runtime;

impl Runtime {
    /// A copy with what is known now. Both go on reading and saving the same files; the answers
    /// of the background retry stay with the original.
    pub fn copy(&self) -> Self {
        Self {
            avail: self.avail.clone(),
            cooldowns: self.cooldowns.clone(),
            allow: self.allow,
            fundings: self.fundings.clone(),
            overrides: self.overrides.clone(),
            cooldown_path: self.cooldown_path.clone(),
            disk: Mutex::new(self.disk.lock().unwrap_or_else(PoisonError::into_inner).clone()),
            unusable_models: self.unusable_models.clone(),
            plan: self.plan.clone(),
            plan_path: self.plan_path.clone(),
            refresh_accounts: self.refresh_accounts,
            balances: self.balances.clone(),
            codex_plan: self.codex_plan.clone(),
            codex_noted_ms: self.codex_noted_ms,
            gemini_plan: self.gemini_plan.clone(),
            gemini_third_party_exhausted: self.gemini_third_party_exhausted.clone(),
            gemini_live_confirmed: self.gemini_live_confirmed,
            blocked: self.blocked.clone(),
            breakers: self.breakers.clone(),
            network_cooldowns: self.network_cooldowns.clone(),
            breaker_path: self.breaker_path.clone(),
            readiness: self.readiness.clone(),
            readiness_path: self.readiness_path.clone(),
            project_dir: self.project_dir.clone(),
            keys: self.keys.clone(),
            project_keys: self.project_keys.clone(),
            probed_ms: self.probed_ms,
            go_limited_ms: self.go_limited_ms,
            windows: self.windows.clone(),
            late: None,
            switch_watch: Mutex::new(self.switch_watch.lock().unwrap_or_else(PoisonError::into_inner).clone()),
            switches_path: self.switches_path.clone(),
            model_switch_watch: Mutex::new(self.model_switch_watch.lock().unwrap_or_else(PoisonError::into_inner).clone()),
            model_switches_path: self.model_switches_path.clone(),
            host: self.host.clone(),
        }
    }

    /// Take in what a [`Runtime::copy`] found when it probed the providers after this one did.
    pub fn take_probe(&mut self, copy: &Self) {
        if copy.probed_ms > self.probed_ms {
            self.gemini_live_confirmed |= copy.gemini_live_confirmed;
            self.apply_probe(copy.avail.clone());
            self.forgive_logins(copy.probed_ms);
            self.forgive_credit(copy.probed_ms);
            if copy.cooldown_left(ProviderId::OpenCodeGo, copy.probed_ms).is_none() {
                self.forgive_go();
            }
        }
        self.readiness = copy.readiness.merged(&self.readiness);
    }
}
