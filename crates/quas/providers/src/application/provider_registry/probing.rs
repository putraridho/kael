//! Finding out who is available: the startup probe (live or from the cache), `/providers
//! refresh`, and folding the answers of the background retries into the runtime.

use std::sync::Arc;

use kael_backend::ProviderId;
use crate::application::ports::ProviderHost;
use crate::application::probe_runner::{self, StillProbing};
use crate::domain::availability;
use crate::domain::availability::{opencode_go, Availability, State};
use crate::domain::probe_source::ProbeSource;
use crate::domain::usability::allowances_for;
use kael_shared::ALL_PROVIDERS;

use super::{BlockReason, LateMerge, LateProbes, ProbeCache, Runtime};

impl Runtime {
    /// Probe the machine and load persisted cooldowns.
    pub async fn start(host: Arc<dyn ProviderHost>) -> Self {
        Self::start_with_progress(host, |_| {}).await
    }

    /// Probe the machine and load persisted cooldowns, calling `on_probe` the instant each
    /// provider finishes its probe, or is given up on for now.
    pub async fn start_with_progress(host: Arc<dyn ProviderHost>, on_probe: impl FnMut(&Availability)) -> Self {
        let (avail, slow) = probe_runner::probe_all(availability::PROBE_CAP, |p| host.probe(p), on_probe).await;
        let cooldown_path = cooldown_path(&*host);
        let cooldowns = cooldown_path.as_deref().map(|path| host.load_cooldowns(path)).unwrap_or_default();
        let allow = allowances_for(&avail);
        let mut runtime = Self::build(avail, cooldowns, allow, kael_catalog::application::chain_overrides::from_setting(host.env("JEV_CHAINS")), cooldown_path, host);
        runtime.slow = slow;
        runtime.seed_usage();
        runtime.note_go_answers(&runtime.avail.clone());
        runtime.read_credit().await;
        runtime
    }

    /// OpenCode just said that nothing of the Go plan is used up, so a limit that was met before
    /// Kael asked is over: a new month, another key, more allowance.
    fn note_go_answers(&mut self, answers: &[Availability]) {
        if self.probed_ms >= self.go_limited_ms && answers.iter().any(opencode_go::says_free) && self.cooldown_left(ProviderId::OpenCodeGo, self.host.now_ms()).is_some() {
            self.clear_cooldown(ProviderId::OpenCodeGo);
        }
    }

    /// Fill in what is known about each provider's usage before any turn: the readings an
    /// earlier run saved, Codex's own latest reading from its session files (fresher than
    /// anything saved), and DeepSeek's balance in the background. From now on every new
    /// reading is saved to `plan_path`.
    fn seed_usage(&mut self) {
        self.load_health();
        self.attach_switches();
        let plan_path = self.host.plan_path();
        if let Some(path) = &plan_path {
            self.plan = self.host.load_plans(path);
        }
        self.plan_path = plan_path;
        self.refresh_codex_plan();
        self.refresh_gemini_plan();
    }

    /// Like [`Runtime::start`], but a recent probe answer saved by an earlier run is used at
    /// once and the provider CLIs are asked again in the background; [`Runtime::absorb_late`]
    /// then corrects whatever changed. Without a usable cache the probe runs now, as in
    /// `start`, and its answer is saved for the next run. An answer this process got moments
    /// ago is not asked for again. Says where the answer came from.
    pub async fn start_cached(cache: Option<ProbeCache>, host: Arc<dyn ProviderHost>) -> (Self, ProbeSource) {
        Self::start_cached_with_progress(cache, host, |_| {}).await
    }

    /// Like [`Runtime::start_cached`], calling `on_probe` as each provider answers when a
    /// live probe runs (cache hits invoke it zero times).
    pub async fn start_cached_with_progress(
        cache: Option<ProbeCache>,
        host: Arc<dyn ProviderHost>,
        on_probe: impl FnMut(&Availability),
    ) -> (Self, ProbeSource) {
        let now = host.now_ms();
        let hit = cache.as_ref().and_then(|c| host.load_probe_cache(&c.path, now, c.fingerprint));
        let Some(cached) = hit else {
            let runtime = Self::start_with_progress(host, on_probe).await;
            if let Some(c) = &cache {
                runtime.host.save_probe_cache(&c.path, runtime.host.now_ms(), c.fingerprint, &runtime.avail);
            }
            return (runtime, ProbeSource::Live);
        };
        let cooldown_path = cooldown_path(&*host);
        let cooldowns = cooldown_path.as_deref().map(|path| host.load_cooldowns(path)).unwrap_or_default();
        let allow = allowances_for(&cached);
        let mut runtime = Self::build(cached.clone(), cooldowns, allow, kael_catalog::application::chain_overrides::from_setting(host.env("JEV_CHAINS")), cooldown_path, host);
        let just_asked = runtime.host.asked_just_now(now);
        runtime.gemini_live_confirmed = just_asked;
        runtime.seed_usage();
        runtime.read_credit().await;
        if !just_asked {
            runtime.refresh_in_background(cached, cache);
        }
        (runtime, ProbeSource::Cache)
    }

    /// Ask every provider again, off the prompt's path. Each answer reaches
    /// [`Runtime::absorb_late`] as it arrives; the cache is rewritten when all are in.
    fn refresh_in_background(&mut self, cached: Vec<Availability>, cache: Option<ProbeCache>) {
        let host = self.host.clone();
        let (tx, answers) = tokio::sync::mpsc::unbounded_channel();
        self.late = Some(LateProbes { answers, merge: LateMerge::Refresh, on_ready: Box::new(|_| {}) });
        tokio::spawn(async move {
            let mut latest = cached;
            probe_runner::retry_unknown(ALL_PROVIDERS.to_vec(), StillProbing::default(), availability::PROBE_CAP, {
                let host = host.clone();
                move |p| host.probe(p)
            }, |answer| {
                availability::retry::merge_refresh(&mut latest, answer.clone());
                let _ = tx.send(answer);
            })
            .await;
            if let Some(c) = cache {
                host.save_probe_cache(&c.path, host.now_ms(), c.fingerprint, &latest);
            }
        });
    }

    /// Probe again (for `/providers refresh`). Unusable models are kept; cached plan readings
    /// and quota fetch throttles are cleared so fresh readings are fetched; cooldowns are kept
    /// unless current plan usage shows headroom. A provider that failed its login is offered again
    /// once the probe sees it logged in. The per-token allowance is recomputed because a key may
    /// have been added.
    pub async fn refresh(&mut self) {
        let host = self.host.clone();
        self.clear_plans();
        let (avail, slow) = probe_runner::probe_all(availability::PROBE_CAP, |p| host.probe(p), |_| {}).await;
        self.gemini_live_confirmed = true;
        self.apply_probe(avail);
        self.slow = slow;
        self.refresh_codex_plan();
        self.refresh_gemini_plan();
        let now_ms = self.host.now_ms();
        self.forget_pauses(now_ms);
        self.forgive_logins(now_ms);
        self.forgive_credit(now_ms);
        self.forgive_cooldowns_with_headroom(now_ms);
        self.forgive_go();
        self.read_credit().await;
    }

    /// `/providers refresh` gives OpenCode Go another try, whatever held it: "Use balance" may be on
    /// now, which OpenCode does not say. At worst one turn meets the limit again.
    pub(super) fn forgive_go(&mut self) {
        self.unusable_models.retain(|(p, _)| *p != ProviderId::OpenCodeGo);
        self.blocked.remove(&ProviderId::OpenCodeGo);
        self.clear_cooldown(ProviderId::OpenCodeGo);
    }

    /// The pure half of [`Runtime::refresh`].
    pub(super) fn apply_probe(&mut self, avail: Vec<Availability>) {
        self.avail = avail;
        self.fundings = self.host.fundings();
        self.windows.absorb(self.host.reported_windows());
        self.probed_ms = self.host.now_ms();
        self.rekey();
        self.allow = allowances_for(&self.avail);
        let avail = &self.avail;
        self.blocked.retain(|p, reason| {
            *reason != BlockReason::Auth || !avail.iter().any(|a| a.provider == *p && a.state == State::Ready)
        });
    }

    /// Re-check once, in the background, the providers whose startup probe could not tell, with
    /// a longer cap; one that only needs more time (a lazy wrapper's first run can outlast the
    /// startup cap) goes on where it was. Startup does not wait for it. The answers reach this runtime through [`Runtime::absorb_late`],
    /// where the caller holds `&mut self`, so a running turn never sees routing change under it.
    /// `on_ready` runs there too, once per provider that was Unknown and is now Ready: a
    /// late answer a `/providers refresh` already settled is refused, and so is not announced.
    pub fn retry_slow_probes(&mut self, on_ready: impl Fn(&Availability) + Send + Sync + 'static) {
        let host = self.host.clone();
        self.retry_slow_probes_with(availability::retry::RETRY_CAP, move |p| host.probe(p), on_ready);
    }

    pub(super) fn retry_slow_probes_with<P, Fut>(&mut self, cap: std::time::Duration, probe: P, on_ready: impl Fn(&Availability) + Send + Sync + 'static)
    where
        P: Fn(ProviderId) -> Fut + Send + 'static,
        Fut: std::future::Future<Output = Availability> + Send + 'static,
    {
        let (providers, still) = (availability::retry::retry_candidates(&self.avail), std::mem::take(&mut self.slow));
        if providers.is_empty() {
            if let Some(late) = self.late.as_mut() {
                late.on_ready = Box::new(on_ready);
            }
            return;
        }
        let (tx, answers) = tokio::sync::mpsc::unbounded_channel();
        self.late = Some(LateProbes { answers, merge: LateMerge::FillUnknown, on_ready: Box::new(on_ready) });
        tokio::spawn(probe_runner::retry_unknown(providers, still, cap, probe, move |answer| {
            let _ = tx.send(answer);
        }));
    }

    /// Whether answers of the background retry or refresh are still to come.
    pub fn still_asking(&self) -> bool {
        self.late.is_some()
    }

    /// Apply what the background retry has found so far, announce (through the `on_ready`
    /// given to [`Runtime::retry_slow_probes`]) each provider that became Ready by it, and
    /// return whether anything changed. Call it where no turn is running (before a command
    /// or a turn starts).
    pub fn absorb_late(&mut self) -> bool {
        use tokio::sync::mpsc::error::TryRecvError;
        let Some(late) = self.late.as_mut() else { return false };
        let merge = late.merge;
        let mut merged = self.avail.clone();
        let mut applied = false;
        let mut now_ready = Vec::new();
        let mut gemini_confirmed_ready = false;
        let mut answers = Vec::new();
        let finished = loop {
            match late.answers.try_recv() {
                Ok(answer) => {
                    let was_ready = merged.iter().any(|a| a.provider == answer.provider && a.state == State::Ready);
                    let changed = match merge {
                        LateMerge::FillUnknown => availability::retry::merge_late(&mut merged, answer.clone()),
                        LateMerge::Refresh => availability::retry::merge_refresh(&mut merged, answer.clone()),
                    };
                    applied |= changed;
                    if changed {
                        self.host.note_late(&answer);
                    }
                    if answer.provider == ProviderId::Gemini && answer.state != State::Unknown {
                        self.gemini_live_confirmed = true;
                        if answer.state == State::Ready && (merge == LateMerge::Refresh || (changed && !was_ready)) {
                            gemini_confirmed_ready = true;
                        }
                    }
                    if changed && answer.state == State::Ready && !was_ready {
                        now_ready.push(answer.clone());
                    }
                    answers.push(answer);
                }
                Err(TryRecvError::Empty) => break false,
                Err(TryRecvError::Disconnected) => break true,
            }
        };
        self.note_go_answers(&answers);
        if applied {
            self.apply_probe(merged);
            if now_ready.iter().any(|a| a.provider == ProviderId::Codex) {
                self.refresh_codex_plan();
            }
        }
        if gemini_confirmed_ready {
            self.refresh_gemini_plan();
        }
        if let Some(late) = &self.late {
            now_ready.iter().for_each(|a| (late.on_ready)(a));
        }
        if finished {
            self.late = None;
        }
        applied
    }
}

/// `<state_dir>/cooldowns.json`, or `None` if there is no state directory.
pub fn cooldown_path(host: &dyn ProviderHost) -> Option<std::path::PathBuf> {
    Some(host.state_dir()?.join("cooldowns.json"))
}
