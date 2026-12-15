//! Picking a worker model for a brief. Pure: by default, the only inputs are Jev's signals
//! and the live view of what is usable, enforcing hard safety rules (never Top tier, never
//! Fable/Astra/Carbon, security work never to DeepSeek/Grok, code-writing work never below
//! Everyday). When the caller explicitly names a provider or model ([`pick_worker_for`]), it
//! still enforces readiness, spent-plan exclusion, and task safety rules.

use jev_backend::ProviderId;
use jev_catalog::domain::model_table::{allowed_for, chain_with, models, pick, Allowances, ModelSpec, Overrides, TaskType, Tier, Usable};

use super::brief_signals::{worker_floor, worker_task, BriefSignals};

/// A provider whose plan is this much busier than the least busy candidate is passed
/// over for the next in Jev's chain: within the margin chain order wins (it is Jev's
/// quality judgment), beyond it the work is spread to protect the busy plan.
const SPREAD_SLACK: f64 = 0.10;
/// How much one worker already running counts as plan usage when spreading, so parallel
/// workers fan out across providers even before any provider reports its usage.
const LIVE_WORKER_LOAD: f64 = 0.15;
/// A plan used this much is spent until its window resets: a worker sent there only comes
/// back with the usage limit, so it is not a candidate at all. (The planner's own turns are
/// steered off a nearly spent plan by routing; a worker has no person to fall back on.)
const PLAN_SPENT_AT: f64 = 1.0;

/// Workers are never Top tier (that is the planner's), and never the models kept for
/// very hard work (Fable, Astra, Carbon) whatever their tier says.
fn worker_eligible(spec: &ModelSpec, floor: Tier) -> bool {
    spec.tier != Tier::Top && !spec.very_hard_only && spec.tier >= floor
}

/// Why no worker can take a brief; the caller says so instead of guessing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoWorker {
    pub task: TaskType,
    pub floor: Tier,
}

impl std::fmt::Display for NoWorker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let security = if self.task == TaskType::Security { " (security work never goes to deepseek or grok)" } else { "" };
        write!(
            f,
            "no usable worker model for {} work at {:?} tier or above{security}; workers are never top-tier models. \
             Do this piece yourself.",
            self.task, self.floor
        )
    }
}

impl std::error::Error for NoWorker {}

/// Everything [`pick_worker`] reads about the world; the caller owns the IO.
pub struct WorkerView<'a> {
    pub usable: &'a Usable,
    pub allow: &'a Allowances,
    pub overrides: &'a Overrides,
    /// Fraction of the plan used, as the provider last reported it.
    pub plan_utilization: &'a dyn Fn(ProviderId) -> Option<f64>,
    /// Workers currently running on the provider.
    pub live: &'a dyn Fn(ProviderId) -> usize,
    /// Rough size of the brief, so a model whose window is too small is skipped.
    pub context_tokens: u64,
}

/// Models Jev's chain for the task lists that may be workers, then every other eligible
/// model, strongest tier first. The tail is only used when the chain has no usable
/// worker (the Security and Review chains are all Top tier).
fn candidate_lists(task: TaskType, floor: Tier, overrides: &Overrides) -> [Vec<&'static ModelSpec>; 2] {
    let ok = |s: &&'static ModelSpec| worker_eligible(s, floor) && allowed_for(task, s);
    let chain: Vec<_> = chain_with(task, false, overrides).into_iter().filter(ok).collect();
    let mut rest: Vec<_> = models().iter().filter(ok).collect();
    rest.sort_by_key(|s| std::cmp::Reverse(s.tier));
    [chain, rest]
}

/// Among serving models (best first), one per provider at its best, prefer the least
/// busy provider; but a provider within [`SPREAD_SLACK`] of the least busy keeps its
/// chain position.
fn spread(serving: &[&'static ModelSpec], view: &WorkerView) -> &'static ModelSpec {
    let mut firsts: Vec<&'static ModelSpec> = Vec::new();
    for s in serving {
        if !firsts.iter().any(|f| f.provider == s.provider) {
            firsts.push(s);
        }
    }
    let load = |s: &ModelSpec| (view.plan_utilization)(s.provider).unwrap_or(0.0) + LIVE_WORKER_LOAD * (view.live)(s.provider) as f64;
    let least = firsts.iter().map(|s| load(s)).fold(f64::INFINITY, f64::min);
    firsts.iter().copied().find(|s| load(s) <= least + SPREAD_SLACK).unwrap_or(firsts[0])
}

/// The worker model for a brief. The only inputs are Jev's signals and the live view of
/// what is usable: auto-routing never picks Top tier or very-hard-only models.
pub fn pick_worker(signals: &BriefSignals, view: &WorkerView) -> Result<&'static ModelSpec, NoWorker> {
    let task = worker_task(signals);
    let floor = worker_floor(signals);
    let plan_left = |s: &ModelSpec| (view.plan_utilization)(s.provider).is_none_or(|used| used < PLAN_SPENT_AT);
    for list in candidate_lists(task, floor, view.overrides) {
        let serving: Vec<_> = list
            .into_iter()
            .filter(|s| plan_left(s) && pick(&[*s], task, view.usable, view.allow, view.context_tokens).is_some())
            .collect();
        if !serving.is_empty() {
            return Ok(spread(&serving, view));
        }
    }
    Err(NoWorker { task, floor })
}

/// Why an explicit or automatic worker pick could not find a model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkerPickError {
    Auto(NoWorker),
    UnknownModel { model: String },
    ProviderMismatch { provider: ProviderId, model: String, actual: ProviderId },
    Unavailable { provider: ProviderId, model: Option<String>, reason: &'static str },
}

impl std::fmt::Display for WorkerPickError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Auto(e) => write!(f, "{e}"),
            Self::UnknownModel { model } => write!(f, "unknown model `{model}`: call list_models to see available models"),
            Self::ProviderMismatch { provider, model, actual } => {
                write!(f, "model `{model}` belongs to {actual}, not {provider}")
            }
            Self::Unavailable { provider, model: Some(model), reason } => {
                write!(f, "requested model `{provider} {model}` is unavailable: {reason}")
            }
            Self::Unavailable { provider, model: None, reason } => {
                write!(f, "requested provider `{provider}` is unavailable: {reason}")
            }
        }
    }
}

impl std::error::Error for WorkerPickError {}

/// Pick a worker model, honoring an optional explicit `provider` and/or `model` while still
/// enforcing readiness, spent-plan exclusion, and task safety rules. When both are `None`,
/// falls through to [`pick_worker`].
pub fn pick_worker_for(
    provider: Option<ProviderId>,
    model: Option<&str>,
    signals: &BriefSignals,
    view: &WorkerView,
) -> Result<&'static ModelSpec, WorkerPickError> {
    let task = worker_task(signals);
    let plan_left = |s: &ModelSpec| (view.plan_utilization)(s.provider).is_none_or(|used| used < PLAN_SPENT_AT);
    match (provider, model) {
        (None, None) => pick_worker(signals, view).map_err(WorkerPickError::Auto),
        (opt_provider, Some(model_id)) => {
            let Some(spec) = models().iter().find(|s| s.id == model_id) else {
                return Err(WorkerPickError::UnknownModel { model: model_id.to_string() });
            };
            if let Some(p) = opt_provider {
                if spec.provider != p {
                    return Err(WorkerPickError::ProviderMismatch { provider: p, model: model_id.to_string(), actual: spec.provider });
                }
            }
            if !allowed_for(task, spec) {
                return Err(WorkerPickError::Unavailable {
                    provider: spec.provider,
                    model: Some(spec.id.to_string()),
                    reason: "not allowed for this task (security work never goes to deepseek or grok)",
                });
            }
            if !plan_left(spec) {
                return Err(WorkerPickError::Unavailable {
                    provider: spec.provider,
                    model: Some(spec.id.to_string()),
                    reason: "provider plan is spent",
                });
            }
            if pick(&[spec], task, view.usable, view.allow, view.context_tokens).is_none() {
                return Err(WorkerPickError::Unavailable {
                    provider: spec.provider,
                    model: Some(spec.id.to_string()),
                    reason: "not usable right now (not logged in, cooling down, excluded, or billing not allowed)",
                });
            }
            Ok(spec)
        }
        (Some(p), None) => {
            let floor = worker_floor(signals);
            for list in candidate_lists(task, floor, view.overrides) {
                if let Some(spec) = list
                    .into_iter()
                    .find(|s| s.provider == p && plan_left(s) && pick(&[*s], task, view.usable, view.allow, view.context_tokens).is_some())
                {
                    return Ok(spec);
                }
            }
            Err(WorkerPickError::Unavailable {
                provider: p,
                model: None,
                reason: "no usable worker model on this provider right now",
            })
        }
    }
}

/// One usable model entry returned by [`available_models`].
#[derive(Debug, Clone, PartialEq)]
pub struct AvailableModel {
    pub spec: &'static ModelSpec,
    /// True when eligible for automatic worker picking (non-top, non-very-hard-only).
    pub auto_worker: bool,
    pub plan_utilization: Option<f64>,
    pub live_workers: usize,
}

/// Every catalog model that is currently usable (ready, not spent, not excluded, billing allowed).
pub fn available_models(view: &WorkerView) -> Vec<AvailableModel> {
    let plan_left = |s: &ModelSpec| (view.plan_utilization)(s.provider).is_none_or(|used| used < PLAN_SPENT_AT);
    models()
        .iter()
        .filter(|s| plan_left(s) && pick(&[*s], TaskType::Feature, view.usable, view.allow, view.context_tokens).is_some())
        .map(|spec| AvailableModel {
            spec,
            auto_worker: worker_eligible(spec, Tier::Light),
            plan_utilization: (view.plan_utilization)(spec.provider),
            live_workers: (view.live)(spec.provider),
        })
        .collect()
}

/// Human- and planner-readable catalog text for the `list_models` MCP tool.
pub fn render_available_models(list: &[AvailableModel]) -> String {
    if list.is_empty() {
        return "No usable models are available right now (check provider logins, cooldowns, or plan limits).".into();
    }
    let mut lines = vec![
        "Usable models (pass optional `provider`, `model`, and/or `effort` [low|medium|high] to `delegate`, or omit them for automatic worker selection):".to_string(),
    ];
    for m in list {
        let tier = format!("{:?}", m.spec.tier).to_lowercase();
        let mode = if m.auto_worker { "auto" } else { "explicit-only" };
        let mut meta = vec![tier, mode.to_string()];
        if let Some(u) = m.plan_utilization {
            meta.push(format!("plan {:.0}%", u * 100.0));
        }
        if m.live_workers > 0 {
            meta.push(format!("{} live", m.live_workers));
        }
        lines.push(format!("- {} {} ({})", m.spec.provider, m.spec.id, meta.join(", ")));
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use jev_backend::ProviderId::{Claude, Codex, DeepSeek, Gemini, Grok};
    use std::collections::HashMap;

    const PROVIDERS: [ProviderId; 5] = [Claude, DeepSeek, Codex, Gemini, Grok];

    fn providers_in(mask: u32) -> Vec<ProviderId> {
        PROVIDERS.iter().enumerate().filter(|(i, _)| mask & (1 << i) != 0).map(|(_, p)| *p).collect()
    }

    struct World {
        usable: Usable,
        allow: Allowances,
        overrides: Overrides,
        util: HashMap<ProviderId, f64>,
        live: HashMap<ProviderId, usize>,
    }

    impl World {
        fn new(ready: &[ProviderId]) -> Self {
            Self {
                usable: Usable::all_of(ready.iter().copied()),
                allow: Allowances { credits: true, per_token: true },
                overrides: Overrides::default(),
                util: HashMap::new(),
                live: HashMap::new(),
            }
        }

        fn pick(&self, s: &BriefSignals) -> Result<&'static ModelSpec, NoWorker> {
            let util = |p: ProviderId| self.util.get(&p).copied();
            let live = |p: ProviderId| self.live.get(&p).copied().unwrap_or(0);
            pick_worker(
                s,
                &WorkerView {
                    usable: &self.usable,
                    allow: &self.allow,
                    overrides: &self.overrides,
                    plan_utilization: &util,
                    live: &live,
                    context_tokens: 0,
                },
            )
        }
    }

    #[test]
    fn a_worker_is_never_top_tier_never_a_very_hard_model_and_always_usable() {
        for mask in 0..(1u32 << PROVIDERS.len()) {
            let ready = providers_in(mask);
            let world = World::new(&ready);
            for task in TaskType::ALL {
                for read_only in [false, true] {
                    let s = BriefSignals { task, security_p: 0.1, edit_p: 0.1, read_only };
                    if let Ok(spec) = world.pick(&s) {
                        assert_ne!(spec.tier, Tier::Top, "{task} {ready:?}: {}", spec.id);
                        assert!(!spec.very_hard_only, "{}", spec.id);
                        assert!(ready.contains(&spec.provider), "unusable provider {} for {ready:?}", spec.provider);
                    }
                }
            }
        }
    }

    #[test]
    fn every_ready_provider_can_be_picked_as_a_worker_by_default() {
        let mut world = World::new(&[Claude, Gemini]);
        world.util.insert(Claude, 0.3);
        assert_eq!(world.pick(&BriefSignals::editing(TaskType::Review)).map(|s| s.provider), Ok(Gemini), "least busy provider is eligible without opt-in");
        let only_grok = World::new(&[Grok]);
        assert_eq!(only_grok.pick(&BriefSignals::editing(TaskType::Feature)).map(|s| s.provider), Ok(Grok));
    }

    #[test]
    fn security_briefs_never_go_to_deepseek_or_grok() {
        for mask in 0..(1u32 << PROVIDERS.len()) {
            let world = World::new(&providers_in(mask));
            for s in [
                BriefSignals::editing(TaskType::Security),
                BriefSignals { security_p: 0.95, ..BriefSignals::editing(TaskType::Feature) },
                BriefSignals { security_p: 0.95, read_only: true, edit_p: 0.0, ..BriefSignals::editing(TaskType::Explain) },
                BriefSignals::unjudged(),
            ] {
                if let Ok(spec) = world.pick(&s) {
                    assert!(!matches!(spec.provider, DeepSeek | Grok), "{:?} -> {} {}", s, spec.provider, spec.id);
                }
            }
        }
        let only_barred = World::new(&[DeepSeek, Grok]);
        assert_eq!(only_barred.pick(&BriefSignals::editing(TaskType::Security)), Err(NoWorker { task: TaskType::Security, floor: Tier::Everyday }));
    }

    #[test]
    fn code_never_drops_below_everyday_but_a_read_only_lookup_may_use_light() {
        let world = World::new(&PROVIDERS);
        for task in TaskType::ALL {
            let writes = world.pick(&BriefSignals::editing(task)).unwrap();
            assert!(writes.tier >= Tier::Everyday, "{task}: {}", writes.id);
            let claims = BriefSignals { read_only: true, edit_p: 0.9, ..BriefSignals::editing(task) };
            assert!(world.pick(&claims).unwrap().tier >= Tier::Everyday, "{task}");
        }
        let lookup = BriefSignals { read_only: true, edit_p: 0.05, ..BriefSignals::editing(TaskType::Explain) };
        assert_eq!(world.pick(&lookup).unwrap().id, "gpt-6.1-terra", "the cheapest good-enough model for Explain");
        let mut light_only = World::new(&PROVIDERS);
        light_only.usable = light_only.usable.filter(|_, id| models().iter().any(|m| m.id == id && m.tier == Tier::Light));
        assert_eq!(light_only.pick(&lookup).unwrap().tier, Tier::Light, "a lookup may use a Light model");
        assert!(light_only.pick(&BriefSignals::editing(TaskType::Explain)).is_err(), "code may not");
    }

    #[test]
    fn an_all_top_chain_falls_back_to_the_next_best_worker() {
        let world = World::new(&[Claude]);
        assert_eq!(world.pick(&BriefSignals::editing(TaskType::Review)).unwrap().id, "claude-sonnet-5-5");
    }

    #[test]
    fn chain_order_wins_until_a_provider_is_much_busier() {
        let mut world = World::new(&[Claude, Codex]);
        let first = world.pick(&BriefSignals::editing(TaskType::Feature)).unwrap();
        assert_eq!(first.provider, Claude, "Feature's chain starts with Sonnet");
        world.util.insert(Claude, 0.05);
        assert_eq!(world.pick(&BriefSignals::editing(TaskType::Feature)).unwrap().provider, Claude, "within the margin");
        world.util.insert(Claude, 0.60);
        assert_eq!(world.pick(&BriefSignals::editing(TaskType::Feature)).unwrap().provider, Codex, "claude's plan is much busier");
    }

    #[test]
    fn parallel_workers_fan_out_across_providers() {
        let mut world = World::new(&[Claude, Codex]);
        world.live.insert(Claude, 1);
        assert_eq!(world.pick(&BriefSignals::editing(TaskType::Feature)).unwrap().provider, Codex, "one worker already on claude");
        world.live.insert(Codex, 1);
        assert_eq!(world.pick(&BriefSignals::editing(TaskType::Feature)).unwrap().provider, Claude, "tied: chain order again");
    }

    #[test]
    fn spreading_never_picks_a_model_the_rules_bar() {
        let mut world = World::new(&[Claude, DeepSeek]);
        world.util.insert(Claude, 0.95);
        assert_eq!(world.pick(&BriefSignals::editing(TaskType::Security)).unwrap().provider, Claude);
    }

    #[test]
    fn a_spent_plan_is_never_a_worker_option() {
        let mut world = World::new(&[Claude, Codex]);
        world.util.insert(Claude, 1.0);
        for _ in 0..3 {
            assert_eq!(world.pick(&BriefSignals::editing(TaskType::Feature)).unwrap().provider, Codex, "claude's plan is spent");
        }
        world.util.insert(Codex, 1.0);
        assert!(world.pick(&BriefSignals::editing(TaskType::Feature)).is_err(), "every plan spent: the planner does the piece");
        world.util.insert(Claude, 0.99);
        assert_eq!(world.pick(&BriefSignals::editing(TaskType::Feature)).unwrap().provider, Claude, "a plan with something left stays an option");
    }

    #[test]
    fn a_spent_plan_is_not_used_even_when_the_rules_leave_nothing_else() {
        let mut world = World::new(&[Claude, DeepSeek]);
        world.util.insert(Claude, 1.0);
        assert!(world.pick(&BriefSignals::editing(TaskType::Security)).is_err(), "security never goes to deepseek, and claude is spent");
    }

    #[test]
    fn explicit_model_and_provider_targeting_respects_readiness_and_safety() {
        let mut world = World::new(&[Claude, Codex, DeepSeek]);
        let util = |p: ProviderId| world.util.get(&p).copied();
        let live = |p: ProviderId| world.live.get(&p).copied().unwrap_or(0);
        let view = WorkerView { usable: &world.usable, allow: &world.allow, overrides: &world.overrides, plan_utilization: &util, live: &live, context_tokens: 0 };

        // Explicit top-tier model is allowed when named directly.
        let spec = pick_worker_for(Some(Claude), Some("claude-opus-5-5"), &BriefSignals::editing(TaskType::Review), &view).unwrap();
        assert_eq!(spec.id, "claude-opus-5-5");

        // Explicit provider without model picks its best worker-eligible model.
        let spec = pick_worker_for(Some(Codex), None, &BriefSignals::editing(TaskType::Feature), &view).unwrap();
        assert_eq!(spec.provider, Codex);
        assert_ne!(spec.tier, Tier::Top);

        // Provider/model mismatch and unknown model fail clearly.
        assert!(matches!(
            pick_worker_for(Some(Codex), Some("claude-opus-5-5"), &BriefSignals::editing(TaskType::Feature), &view),
            Err(WorkerPickError::ProviderMismatch { .. })
        ));
        assert!(matches!(
            pick_worker_for(None, Some("no-such-model"), &BriefSignals::editing(TaskType::Feature), &view),
            Err(WorkerPickError::UnknownModel { .. })
        ));

        // Security still blocks DeepSeek even when explicitly requested.
        assert!(matches!(
            pick_worker_for(Some(DeepSeek), None, &BriefSignals::editing(TaskType::Security), &view),
            Err(WorkerPickError::Unavailable { .. })
        ));

        // Spent plan blocks explicit targeting too.
        world.util.insert(Claude, 1.0);
        let util2 = |p: ProviderId| world.util.get(&p).copied();
        let view2 = WorkerView { usable: &world.usable, allow: &world.allow, overrides: &world.overrides, plan_utilization: &util2, live: &live, context_tokens: 0 };
        assert!(matches!(
            pick_worker_for(Some(Claude), Some("claude-opus-5-5"), &BriefSignals::editing(TaskType::Review), &view2),
            Err(WorkerPickError::Unavailable { .. })
        ));

        // available_models excludes spent providers and renders readable output.
        let list = available_models(&view2);
        assert!(!list.iter().any(|m| m.spec.provider == Claude), "spent claude excluded from list_models");
        assert!(list.iter().any(|m| m.spec.provider == Codex));
        let rendered = render_available_models(&list);
        assert!(rendered.contains("codex ") && !rendered.contains("claude "));
    }
}
