//! The readiness ladder on the runtime: what each provider has proven (installed, logged in,
//! entitled, protocol-compatible, validated for this project), what holds it back, and the
//! capability handshake that proves the cheap rungs without a prompt.

use std::path::Path;

use kael_backend::{ErrorKind, ProviderId};
use kael_shared::domain::duration_text::format_left;
use kael_shared::ALL_PROVIDERS;

use crate::domain::availability::State;
use crate::domain::breaker::Admission;
use crate::domain::handshake::{Check, Handshake};
use crate::domain::login_hints::login_again;
use crate::domain::readiness::{classify, needed_rung, Failed, FailureClass, Ladder, ReadinessKey, RetryPolicy, Rung, Scope, NO_GO_PLAN_STEP};
use crate::domain::readiness_view::{describe, ReadinessView};

use super::Runtime;

/// `<state_dir>/provider-readiness.json`.
const FILE: &str = "provider-readiness.json";

/// The rung a provider is held at when its account has no credit left (see
/// [`classify`]: the only failure that holds a whole provider there).
const CREDIT_RUNG: Rung = Rung::Entitled;

/// What a failure kind says went wrong, for the saved hold.
fn failure_text(kind: &ErrorKind) -> &'static str {
    match kind {
        ErrorKind::Auth => "the login failed or expired",
        ErrorKind::Unsupported => "the service no longer accepts this CLI (retired client)",
        ErrorKind::UnusableHere => "the CLI refuses this folder (untrusted, or not a git repository)",
        ErrorKind::NotEntitled => "the model is not on the plan",
        ErrorKind::OutOfCredit => "the account has no credit left",
        ErrorKind::PlanExcluded => "the account's plan does not include this CLI",
        _ => "failed",
    }
}

fn check_text(c: &Check) -> String {
    match c {
        Check::Passed(w) => format!("ok ({w})"),
        Check::Failed(w) => format!("FAILED ({w})"),
        Check::Unverified(w) => format!("unverified ({w})"),
    }
}

impl Runtime {
    /// Tell the runtime which project this session works in: the saved verdicts of this
    /// project are read, and models the account already refused here are not offered again.
    pub fn attach_project(&mut self, dir: &Path) {
        self.project_dir = Some(dir.to_path_buf());
        self.readiness_path = self.host.state_dir().map(|d| d.join(FILE));
        if let Some(path) = &self.readiness_path {
            self.readiness = self.host.load_readiness(path);
        }
        self.rekey();
        for p in ALL_PROVIDERS {
            let (project, key) = self.scope(p);
            let refused: Vec<String> = self.readiness.record(p, &project, &key).map(|r| r.refused.clone()).unwrap_or_default();
            self.unusable_models.extend(refused.into_iter().map(|m| (p, m)));
        }
    }

    /// Recompute what the saved verdicts depend on: a new CLI file, login file, funding or
    /// folder trust makes the old verdicts void.
    pub(super) fn rekey(&mut self) {
        let Some(dir) = self.project_dir.clone() else { return };
        for p in ALL_PROVIDERS {
            let mut key = self.host.readiness_key(p);
            key.backend = self.fundings.identity(p);
            self.keys.insert(p, key);
            self.project_keys.insert(p, self.host.project_key(p, &dir));
        }
    }

    pub(super) fn scope(&self, p: ProviderId) -> (String, ReadinessKey) {
        (self.project_keys.get(&p).cloned().unwrap_or_default(), self.keys.get(&p).cloned().unwrap_or_default())
    }

    /// The lasting failure that holds `p` in this project, if one is in force.
    /// A "no credit" hold ends early when a balance read after it shows credit again.
    pub(super) fn held(&self, p: ProviderId, now_ms: u64) -> Option<Failed> {
        let (project, key) = self.scope(p);
        let hold = self.readiness.holding(p, &project, &key, now_ms)?;
        let topped_up = hold.rung == CREDIT_RUNG && self.credit_reading(p).is_some_and(|r| r.ends_hold(hold.at_ms));
        (!topped_up).then(|| hold.clone())
    }

    /// `p`'s ladder as of now; `None` for a provider that was not probed.
    pub fn ladder(&self, p: ProviderId, now_ms: u64) -> Option<Ladder> {
        let a = self.avail.iter().find(|a| a.provider == p)?;
        let (project, key) = self.scope(p);
        Some(Ladder::build(a, self.probed_ms, self.readiness.record(p, &project, &key), now_ms))
    }

    /// Why routing leaves `p` out, in words that name the rung; `None` when it may be used.
    /// A pinned provider gets this text as its error. For OpenCode Go its probe says what is missing:
    /// the key, `claude`, or a newer `claude`.
    pub fn exclusion(&self, p: ProviderId, now_ms: u64) -> Option<String> {
        if self.switched_off(p) {
            return Some(format!("you turned it off; /providers {p} on turns it back on"));
        }
        if self.credit_unverified(p) {
            return Some("the account balance could not be verified; check the API key and connection, then /providers refresh".into());
        }
        if let Some(reading) = self.credit_reading(p).filter(|r| r.empty()) {
            return Some(format!("the account has no credit left ({}). Top it up, then /providers refresh", reading.credit.text));
        }
        if let Some(f) = self.held(p, now_ms) {
            if f.rung == Rung::Authenticated && self.grok_uses_api_key(p) {
                return Some(self.auth_failure_hint(p));
            }
            let first_fix = crate::domain::readiness::fix_steps(p, f.rung).into_iter().next().unwrap_or_default();
            return Some(format!(
                "held at the {} rung: {} (until the CLI, login, backend or folder changes, or {}). {first_fix}",
                f.rung.label(),
                f.what,
                format_left(f.until_ms.saturating_sub(now_ms))
            ));
        }
        if let Some(left) = self.network_cooldown_left(p, now_ms) {
            return Some(format!("transient network error (retrying in {})", format_left(left)));
        }
        match self.breakers.admission(p, now_ms) {
            Admission::Open { until_ms } => {
                return Some(format!("paused after repeated errors (retrying in {})", format_left(until_ms.saturating_sub(now_ms))))
            }
            Admission::Trial { .. } => return Some("being tried after a pause; wait for that attempt".to_string()),
            Admission::Closed | Admission::HalfOpen => {}
        }
        let ladder = self.ladder(p, now_ms)?;
        if ladder.ready_for(needed_rung(p)) {
            return self.no_model_left(p, now_ms);
        }
        let missing = self.avail.iter().find(|a| a.provider == p && p == ProviderId::OpenCodeGo && a.state != State::Ready);
        let step = match missing.map(|a| a.state) {
            Some(State::NotLoggedIn) => format!(". To fix it, {}. Then `/providers refresh`", login_again(p)),
            Some(State::NoPlan) => format!(". {NO_GO_PLAN_STEP}, then `/providers refresh`"),
            _ => String::new(),
        };
        Some(missing.map_or_else(|| format!("below the {} rung it needs", needed_rung(p).label()), |a| format!("{}{step}", a.detail)))
    }

    /// Why OpenCode Go, which is ready, has no model to run.
    fn no_model_left(&self, p: ProviderId, now_ms: u64) -> Option<String> {
        let go = self.avail.iter().find(|a| a.provider == p && p == ProviderId::OpenCodeGo)?;
        if go.models.as_ref().is_some_and(Vec::is_empty) {
            return Some("its service lists no model that Kael can use now".to_string());
        }
        let refused = self.cooldown_left(p, now_ms).is_none() && !self.blocked.contains_key(&p) && !self.usable_ignoring_switches(now_ms).has_provider(p);
        refused.then(|| "OpenCode refused each of its models in this session; `/providers refresh` tries them again".to_string())
    }

    /// Why a `/model` pin on `p` cannot run right now: a usage-limit cooldown, a session
    /// block, or the readiness exclusion. Separate from [`Self::exclusion`] so status views
    /// that show cooldowns and blocks in their own sections do not repeat them.
    pub fn pin_exclusion(&self, p: ProviderId, now_ms: u64) -> Option<String> {
        if let Some(left) = self.cooldown_left(p, now_ms) {
            let again = if p == ProviderId::OpenCodeGo { "; `/providers refresh` tries it again now" } else { "" };
            return Some(format!("hit its usage limit (cooling down for {}){again}", format_left(left)));
        }
        if let Some(reason) = self.blocked.get(&p) {
            return Some(match reason {
                super::BlockReason::Auth => self.auth_failure_hint(p),
                super::BlockReason::UnusableHere => crate::domain::login_hints::unusable_here_hint(p).to_string(),
                super::BlockReason::Unsupported => crate::domain::login_hints::unsupported_hint(p).to_string(),
            });
        }
        self.exclusion(p, now_ms)
    }

    /// One view per provider that is ready by its probe: the rung reached, when it was last
    /// proven, when it is tried again, and what to do about a failed rung.
    pub fn readiness_views(&self, now_ms: u64) -> Vec<ReadinessView> {
        self.avail
            .iter()
            .filter(|a| a.state == State::Ready)
            .filter_map(|a| Some(describe(a.provider, &self.ladder(a.provider, now_ms)?, self.breakers.admission(a.provider, now_ms), now_ms)))
            .collect()
    }

    pub(super) fn readiness_lines(&self, now_ms: u64) -> Vec<String> {
        self.readiness_views(now_ms).into_iter().map(|v| format!("readiness: {}", v.line)).collect()
    }

    /// What a failed attempt says about the ladder: a lasting failure holds the provider (until
    /// a fact changes), a model refusal is remembered for the project, a transient one is the
    /// breaker's business. OpenCode Go is not held: OpenCode is asked about its key at each provider
    /// check, and `claude` about its version before each turn.
    pub(super) fn note_readiness_failure(&mut self, p: ProviderId, model: &str, kind: &ErrorKind, now_ms: u64) {
        let Some(class) = classify(kind).filter(|class| p != ProviderId::OpenCodeGo || class.scope == Scope::Model) else { return };
        let (project, key) = self.scope(p);
        let changed = match class.scope {
            Scope::Provider => {
                let what = if *kind == ErrorKind::Auth && self.grok_uses_api_key(p) {
                    "API key authentication failed"
                } else {
                    failure_text(kind)
                };
                self.readiness.fail(p, &project, &key, class, what, now_ms)
            }
            Scope::Model => {
                self.readiness.refuse_model(p, &project, &key, model, now_ms);
                true
            }
        };
        if changed {
            self.save_readiness();
        }
    }

    /// The provider said it does not know `model`: it is not offered again in this session,
    /// and the refusal is saved for this project, so the next session skips it too (until the
    /// CLI or the login changes).
    pub fn refuse_model(&mut self, p: ProviderId, model: &str, now_ms: u64) {
        self.mark_unusable(p, model);
        self.note_readiness_failure(p, model, &ErrorKind::NotEntitled, now_ms);
    }

    pub(super) fn note_readiness_success(&mut self, p: ProviderId, now_ms: u64) {
        let (project, key) = self.scope(p);
        if self.readiness.verify_through(p, &project, &key, Rung::ValidatedForProject, "answered a turn", now_ms) {
            self.save_readiness();
        }
    }

    /// `/providers refresh` saw a login again: holds on the login end.
    pub(super) fn forgive_logins(&mut self, now_ms: u64) {
        let ready: Vec<ProviderId> = self.avail.iter().filter(|a| a.state == State::Ready).map(|a| a.provider).collect();
        let mut changed = false;
        for p in ready {
            changed |= self.readiness.forgive(p, Rung::Authenticated, now_ms);
        }
        if changed {
            self.save_readiness();
        }
    }

    /// `/providers refresh`: the account may have been topped up, so "no credit" holds end and
    /// the balance is read again. An account that still cannot pay stays out by that reading.
    pub(super) fn forgive_credit(&mut self, now_ms: u64) {
        let mut changed = false;
        for p in ALL_PROVIDERS {
            changed |= self.readiness.forgive(p, CREDIT_RUNG, now_ms);
        }
        if changed {
            self.save_readiness();
        }
    }

    /// `/new`: the folder may have been fixed (trusted, made a repository), so folder holds end
    /// and the folder's key is read again.
    pub(super) fn forgive_folders(&mut self, now_ms: u64) {
        self.rekey();
        let mut changed = false;
        for p in ALL_PROVIDERS {
            changed |= self.readiness.forgive(p, Rung::ValidatedForProject, now_ms);
        }
        if changed {
            self.save_readiness();
        }
    }

    /// Save, merging with what other processes saved; a failed save costs only the persistence.
    fn save_readiness(&mut self) {
        let Some(path) = &self.readiness_path else { return };
        match self.host.save_readiness(path, &self.readiness) {
            Ok(merged) => self.readiness = merged,
            Err(e) => eprintln!("could not save provider readiness to {}: {e}", path.display()),
        }
    }

    /// The capability handshake for every provider that is ready by its probe: proves the
    /// protocol and the folder without a prompt, so it spends no quota. A recent answer under
    /// the same key is reused unless `force`. Returns one line per provider it ran.
    pub async fn handshake(&mut self, force: bool) -> Vec<String> {
        let Some(dir) = self.project_dir.clone() else { return Vec::new() };
        let now = self.host.now_ms();
        let ready: Vec<ProviderId> = self.avail.iter().filter(|a| a.state == State::Ready).map(|a| a.provider).collect();
        let mut lines = Vec::new();
        for p in ready {
            let (project, key) = self.scope(p);
            if !force && self.readiness.record(p, &project, &key).is_some_and(|r| r.handshake_fresh(now)) {
                continue;
            }
            let found = self.host.handshake(p, dir.clone()).await;
            lines.push(format!("{p}: protocol {}; folder {}", check_text(&found.protocol), check_text(&found.project)));
            self.apply_handshake(p, &found, now);
        }
        self.save_readiness();
        lines
    }

    pub(super) fn apply_handshake(&mut self, p: ProviderId, found: &Handshake, now_ms: u64) {
        let (project, key) = self.scope(p);
        for (rung, check) in [(Rung::ProtocolCompatible, &found.protocol), (Rung::ValidatedForProject, &found.project)] {
            match check {
                Check::Passed(what) => {
                    self.readiness.verify(p, &project, &key, rung, what, now_ms);
                }
                Check::Failed(what) => {
                    let class = FailureClass { rung, policy: RetryPolicy::UntilChanged, scope: Scope::Provider };
                    self.readiness.fail(p, &project, &key, class, what, now_ms);
                }
                Check::Unverified(_) => {}
            }
        }
    }
}
