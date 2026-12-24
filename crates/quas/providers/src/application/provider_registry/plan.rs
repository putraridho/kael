//! Plan utilization and prepaid account balances: what each provider reports about how much
//! of its allowance is used.

use std::collections::HashMap;

use kael_backend::{PlanUsage, ProviderId};

use crate::domain::credit::{Credit, CreditReading};

use super::Runtime;

/// Providers paid by the token through a key, with the setting that holds it. Kael can query the
/// prepaid balance of each.
pub const CREDIT_PROVIDERS: [(ProviderId, &str); 3] = [
    (ProviderId::DeepSeek, "DEEPSEEK_API_KEY"),
    (ProviderId::Oathbreaker, "OATHBREAKER_API_KEY"),
    (ProviderId::NanoGpt, "NANOGPT_API_KEY"),
];

fn credit_key_setting(p: ProviderId) -> Option<&'static str> {
    CREDIT_PROVIDERS.iter().find_map(|(provider, setting)| (*provider == p).then_some(*setting))
}

/// Whether a model slug names a Jitera AI Controller route (`jitera`, `jitera-small`, ...).
fn is_jitera_model_id(id: &str) -> bool {
    let lower = id.trim().to_ascii_lowercase();
    lower == "jitera" || lower.starts_with("jitera-")
}

/// The least time between two background quota questions for a provider.
const PLAN_FETCH_EVERY_MS: u64 = 5 * 60 * 1000;

/// How far ahead of this machine's clock a session file's time may be and still be read as
/// now (file systems round, and two clocks rarely agree to the second).
const CLOCK_SLACK_MS: u64 = 60 * 1000;

/// What a background quota fetch has found, when that answer came, and when a fetch was
/// last started.
#[derive(Debug, Clone, Default)]
pub(super) struct PlanSlot {
    pub(super) reading: std::sync::Arc<std::sync::Mutex<Option<PlanUsage>>>,
    /// When the fetch that filled `reading` was asked (unix milliseconds; 0 when unknown):
    /// the answer reflects the allowance at some point after that, so a session file written
    /// while the fetch ran counts as newer. Written and read under `reading`'s lock.
    pub(super) answered_ms: std::sync::Arc<std::sync::atomic::AtomicU64>,
    asked_ms: Option<u64>,
}

impl PlanSlot {
    fn reading(&self) -> Option<PlanUsage> {
        self.reading.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone()
    }

    /// The reading with when it was asked for, read together under the lock so a fetch that
    /// is just answering cannot pair its reading with the previous time.
    fn stamped_reading(&self) -> Option<(PlanUsage, u64)> {
        let reading = self.reading.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        reading.clone().map(|plan| (plan, self.answered_ms.load(std::sync::atomic::Ordering::Relaxed)))
    }

    fn clear(&mut self) {
        *self.reading.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = None;
        self.answered_ms.store(0, std::sync::atomic::Ordering::Relaxed);
        self.asked_ms = None;
    }
}

/// What to do with Codex's plan readings at `now_ms`: the newest of the background fetch's
/// answer and Codex's own session file (each with when it was taken), and whether to ask
/// again. ChatGPT and Codex share one allowance on Plus, Pro and Business (OpenAI's Codex
/// changelog, 2026-12-14), so chats outside Codex use it up without Codex writing a session
/// file: a reading older than [`PLAN_FETCH_EVERY_MS`] is still shown, but asked again.
/// A session file dated more than [`CLOCK_SLACK_MS`] after `now_ms` (a skewed clock, a
/// network folder) has no age that can be trusted, so it counts as old: shown when nothing
/// newer is known, and asked again.
pub(super) fn codex_reading_choice(fetched: Option<(PlanUsage, u64)>, session_file: Option<(PlanUsage, u64)>, now_ms: u64) -> (Option<(PlanUsage, u64)>, bool) {
    let session_file = session_file.map(|(plan, at)| (plan, if at > now_ms.saturating_add(CLOCK_SLACK_MS) { 0 } else { at.min(now_ms) }));
    let newest = [fetched, session_file].into_iter().flatten().max_by_key(|(_, at)| *at);
    let ask = newest.as_ref().is_none_or(|(_, at)| now_ms.saturating_sub(*at) >= PLAN_FETCH_EVERY_MS);
    (newest, ask)
}

/// Order balance observations by request start, so a slow older response cannot overwrite
/// a newer empty balance or release a hold raised after that request began.
fn store_credit(slot: &std::sync::Mutex<HashMap<ProviderId, CreditReading>>, provider: ProviderId, credit: Credit, at_ms: u64) {
    let mut readings = slot.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if readings.get(&provider).is_none_or(|r| r.at_ms <= at_ms) {
        readings.insert(provider, CreditReading { credit, at_ms });
    }
}

impl Runtime {
    /// Clear cached plan readings and background quota fetch throttles, persisting the empty
    /// map to `plan_path` so stale readings do not survive `/providers refresh`.
    pub(super) fn clear_plans(&mut self) {
        self.plan.clear();
        if let Some(path) = &self.plan_path {
            self.host.save_plans(path, &self.plan);
        }
        self.codex_plan.clear();
        self.codex_noted_ms = 0;
        self.gemini_plan.clear();
        self.gemini_third_party_exhausted.store(false, std::sync::atomic::Ordering::Relaxed);
    }

    /// Codex reports its limits in its session files and through `codex app-server`. The newest
    /// reading counts; one older than a few minutes is asked again in the background (see
    /// [`codex_reading_choice`]). Skipped when Codex is pointed at a non-native controller
    /// (`plan_label` is set), because `app-server` would only report the unused ChatGPT
    /// login's quota.
    pub(super) fn refresh_codex_plan(&mut self) {
        if !self.refresh_accounts || self.plan_label(ProviderId::Codex).is_some() {
            return;
        }
        let now = self.host.now_ms();
        let fetched = self.codex_plan.stamped_reading();
        let session_file = self.host.latest_codex_plan().filter(|(p, _)| self.host.plan_is_current(p, now / 1000));
        let (newest, ask) = codex_reading_choice(fetched, session_file, now);
        if let Some((plan, at)) = newest {
            self.note_plan(ProviderId::Codex, plan);
            self.codex_noted_ms = at;
        }
        if !ask || !self.codex_ready() {
            return;
        }
        if self.codex_plan.asked_ms.is_some_and(|asked| now.saturating_sub(asked) < PLAN_FETCH_EVERY_MS) {
            return;
        }
        let Ok(handle) = tokio::runtime::Handle::try_current() else { return };
        self.codex_plan.asked_ms = Some(now);
        let slot = self.codex_plan.reading.clone();
        let answered = self.codex_plan.answered_ms.clone();
        let host = self.host.clone();
        let plan_path = self.plan_path.clone();
        handle.spawn(async move {
            if let Some(plan) = host.fetch_codex_plan().await {
                let mut reading = slot.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                *reading = Some(plan.clone());
                answered.store(now, std::sync::atomic::Ordering::Relaxed);
                drop(reading);
                if let Some(path) = plan_path {
                    let mut saved = host.load_plans(&path);
                    if saved.get(&ProviderId::Codex) != Some(&plan) {
                        saved.insert(ProviderId::Codex, plan);
                        host.save_plans(&path, &saved);
                    }
                }
            }
        });
    }

    /// Ask for Gemini's quota off the prompt's path, at most every few minutes. On by
    /// default; `JEV_GEMINI_USAGE=off` turns it off. The answer is used whenever it
    /// arrives; until then (or on any failure) the saved reading stands.
    /// Never runs when Gemini is not Ready, so a logged-out `agy` cannot launch OAuth.
    pub(super) fn refresh_gemini_plan(&mut self) {
        if !self.refresh_accounts || !self.gemini_ready() {
            return;
        }
        if self.host.env("JEV_GEMINI_USAGE").is_some_and(|v| v.trim().eq_ignore_ascii_case("off")) {
            return;
        }
        let now = self.host.now_ms();
        if self.gemini_plan.asked_ms.is_some_and(|asked| now.saturating_sub(asked) < PLAN_FETCH_EVERY_MS) {
            return;
        }
        let Ok(handle) = tokio::runtime::Handle::try_current() else { return };
        self.gemini_plan.asked_ms = Some(now);
        let slot = self.gemini_plan.reading.clone();
        let third_party = self.gemini_third_party_exhausted.clone();
        let host = self.host.clone();
        handle.spawn(async move {
            if let Some((plan, exhausted)) = host.fetch_gemini_usage().await {
                *slot.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = Some(plan);
                third_party.store(exhausted, std::sync::atomic::Ordering::Relaxed);
            }
        });
    }

    /// Fetch a prepaid provider's balance off the prompt's path when it has a key. The answer
    /// lands in `balances` whenever it arrives; until then (or on any failure) any prior reading
    /// stands.
    pub(super) fn refresh_balance(&self, provider: ProviderId) {
        if !self.refresh_accounts {
            return;
        }
        let Some(setting) = credit_key_setting(provider) else { return };
        let Some(key) = self.host.env(setting).filter(|k| !k.trim().is_empty()) else { return };
        let Ok(handle) = tokio::runtime::Handle::try_current() else { return };
        let slot = self.balances.clone();
        let host = self.host.clone();
        handle.spawn(async move {
            let asked_ms = host.now_ms();
            if let Some(credit) = host.fetch_credit(provider, key).await {
                store_credit(&slot, provider, credit, asked_ms);
            }
        });
    }

    /// Read prepaid account balances now and wait for the answers (each fetch has its own short
    /// timeout, and they run concurrently). For a process whose first routing decision comes right
    /// after its start (the delegate server), where a background fetch would not have answered yet.
    pub async fn read_credit(&self) {
        let read_one = |provider: ProviderId, setting: &'static str| async move {
            let Some(key) = self.host.env(setting).filter(|k| !k.trim().is_empty()) else {
                self.clear_credit(provider);
                return;
            };
            let asked_ms = self.host.now_ms();
            match self.host.fetch_credit(provider, key).await {
                Some(credit) => self.note_credit(provider, credit, asked_ms),
                None => self.clear_credit(provider),
            }
        };
        tokio::join!(
            read_one(ProviderId::DeepSeek, "DEEPSEEK_API_KEY"),
            read_one(ProviderId::Oathbreaker, "OATHBREAKER_API_KEY"),
            read_one(ProviderId::NanoGpt, "NANOGPT_API_KEY"),
        );
    }

    fn clear_credit(&self, provider: ProviderId) {
        self.balances.lock().unwrap_or_else(std::sync::PoisonError::into_inner).remove(&provider);
    }

    /// Record a balance reading for `provider` taken at `at_ms`.
    pub fn note_credit(&self, provider: ProviderId, credit: Credit, at_ms: u64) {
        store_credit(&self.balances, provider, credit, at_ms);
    }

    pub(super) fn credit_reading(&self, p: ProviderId) -> Option<CreditReading> {
        self.balances.lock().unwrap_or_else(std::sync::PoisonError::into_inner).get(&p).cloned()
    }

    /// Whether the latest balance reading says `p`'s account cannot pay: routing leaves it out
    /// until a reading shows credit again.
    pub fn out_of_credit(&self, p: ProviderId) -> bool {
        self.credit_reading(p).is_some_and(|r| r.empty())
    }

    /// A configured native DeepSeek API account must prove spendable credit before its first
    /// route. A failed balance lookup is uncertainty, not permission to spend. Custom backends
    /// use their own billing policy rather than the public DeepSeek account's balance.
    pub fn credit_unverified(&self, p: ProviderId) -> bool {
        p == ProviderId::DeepSeek
            && self.avail.iter().any(|a| a.provider == p && a.state == crate::domain::availability::State::Ready)
            && self.fundings.of(p) == crate::domain::funding::Funding::ApiKey
            && self.credit_reading(p).is_none()
    }

    /// Update what a finished turn may have changed: Codex's and Gemini's plan readings,
    /// DeepSeek's, Oathbreaker's and NanoGPT's balances. When Codex is set up, its reading is
    /// looked at after every turn, whichever provider took it, since ChatGPT can use up the
    /// allowance Codex shares with it at any time; for someone without Codex, its session folder
    /// is not walked.
    pub fn after_turn(&mut self, provider: ProviderId) {
        if provider == ProviderId::Codex || self.codex_ready() {
            self.refresh_codex_plan();
        }
        match provider {
            ProviderId::DeepSeek | ProviderId::Oathbreaker | ProviderId::NanoGpt => self.refresh_balance(provider),
            ProviderId::Gemini => {
                if let Some(plan) = self.gemini_plan.reading() {
                    self.note_plan(ProviderId::Gemini, plan);
                }
                self.refresh_gemini_plan();
            }
            _ => {}
        }
    }

    /// Whether Codex is installed and signed in, so its plan is worth reading.
    fn codex_ready(&self) -> bool {
        self.avail.iter().any(|a| a.provider == ProviderId::Codex && a.state == crate::domain::availability::State::Ready)
    }

    /// Whether Gemini is live-confirmed Ready with `agy` OAuth credentials (not merely an API key
    /// or Gemini CLI login, and not an unverified stale cache hit), so `agy -p /usage` may run
    /// without triggering an OAuth popup.
    fn gemini_ready(&self) -> bool {
        self.gemini_live_confirmed
            && self.fundings.of(ProviderId::Gemini).is_native()
            && self.avail.iter().any(|a| {
                a.provider == ProviderId::Gemini
                    && a.state == crate::domain::availability::State::Ready
                    && (a.detail == "agy login" || a.detail.is_empty())
            })
    }

    /// Prepaid provider's remaining balance for display, `$12.34 left`, once the fetch has answered.
    pub fn credit_left(&self, p: ProviderId) -> Option<String> {
        self.credit_reading(p).map(|r| r.credit.text)
    }

    /// A short label for `PLANS` when `p` uses Jitera models (instead of a native subscription
    /// meter): `"jitera"` when Codex's advertised model list includes a `jitera` model or the
    /// host reports a Jitera configuration for Claude/Codex. For pay-per-token uncensored hosts,
    /// returns `"pay per token"` until a live balance reading arrives.
    pub fn plan_label(&self, p: ProviderId) -> Option<String> {
        if p == ProviderId::Codex
            && self.avail.iter().any(|a| {
                a.provider == ProviderId::Codex
                    && a.models.as_ref().is_some_and(|ms| ms.iter().any(|m| is_jitera_model_id(m)))
            })
        {
            return Some("jitera".to_string());
        }
        if p.is_uncensored_host() {
            return self.credit_reading(p).is_none().then(|| "pay per token".to_string());
        }
        self.host.plan_label(p)
    }

    pub fn note_plan(&mut self, p: ProviderId, plan: PlanUsage) {
        let headroom = plan_has_headroom(&plan);
        if self.plan.get(&p) != Some(&plan) {
            self.plan.insert(p, plan);
            if let Some(path) = &self.plan_path {
                self.host.save_plans(path, &self.plan);
            }
        }
        if headroom && self.current_cooldowns().entries().contains_key(&p) {
            self.clear_cooldown(p);
        }
    }

    pub(super) fn forgive_cooldowns_with_headroom(&mut self, now_ms: u64) {
        let to_clear: Vec<ProviderId> = kael_shared::ALL_PROVIDERS
            .iter()
            .copied()
            .filter(|p| self.cooldown_left(*p, now_ms).is_some() && self.plan_usage(*p).is_some_and(|u| plan_has_headroom(&u)))
            .collect();
        for p in to_clear {
            self.clear_cooldown(p);
        }
    }

    /// Fraction of the plan window used (as the CLI reported it), if a reading exists and
    /// its window has not reset since.
    pub fn plan_utilization(&self, p: ProviderId) -> Option<f64> {
        self.plan_usage(p).map(|u| u.utilization)
    }

    /// Whether a window of `p`'s own plan is used up to `share` (0 to 1) or more. `false` for a
    /// provider paid per use, and while no reading says so.
    pub fn plan_used_to(&self, p: ProviderId, share: f64) -> bool {
        self.fundings.of(p).is_native() && self.plan_usage(p).is_some_and(|plan| plan.utilization >= share || plan.other.as_ref().is_some_and(|o| o.utilization >= share))
    }

    /// Unused allowance about to reset can buy more reasoning on a native subscription.
    /// Keys, custom endpoints and unknown funding never acquire a quota boost.
    pub fn expiring_headroom(&self, p: ProviderId) -> bool {
        self.fundings.of(p).is_native() && self.plan_usage(p).is_some_and(|plan| {
            crate::domain::plan_headroom::expiring_headroom(&plan, self.host.now_ms() / 1000)
        })
    }

    /// The plan window's reading (which window, how much is used), if one exists and its
    /// window has not reset since.
    pub fn plan_usage(&self, p: ProviderId) -> Option<PlanUsage> {
        self.plan_reading_at(p, self.host.now_ms() / 1000)
    }

    pub(super) fn plan_reading_at(&self, p: ProviderId, now_s: u64) -> Option<PlanUsage> {
        let fresh = match p {
            ProviderId::Gemini => self.gemini_plan.reading(),
            ProviderId::Codex => self.codex_plan.stamped_reading().filter(|(_, at)| *at >= self.codex_noted_ms).map(|(plan, _)| plan),
            _ => None,
        };
        fresh.or_else(|| self.plan.get(&p).cloned()).filter(|u| self.host.plan_is_current(u, now_s))
    }
}

fn plan_has_headroom(plan: &PlanUsage) -> bool {
    plan.utilization < 1.0 && plan.other.as_ref().is_none_or(|o| o.utilization < 1.0)
}
