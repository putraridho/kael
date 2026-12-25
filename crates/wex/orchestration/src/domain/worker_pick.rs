//! Picking a worker model for a brief. Pure: by default, the only inputs are Jev's signals
//! and the live view of what is usable, enforcing hard safety rules (never Top tier, never
//! Fable/Astra/Carbon, security work never to DeepSeek, Grok or OpenCode Go, code-writing work never below
//! Everyday). The planner never names the worker's provider or model: no client picks its own.

use kael_backend::ProviderId;
use kael_catalog::domain::model_table::{allowed_for, chain_with, models, pick, Allowances, ModelSpec, Overrides, TaskType, Tier, Usable};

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
    /// OpenCode Go could work now, so its own rules may be why.
    pub go: bool,
}

impl std::fmt::Display for NoWorker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let barred = match self.task {
            TaskType::Security if self.go => " (security work never goes to deepseek, grok or opencode-go)",
            TaskType::Security => " (security work never goes to deepseek or grok)",
            TaskType::Review if self.go => " (opencode-go reviews no other model's work)",
            _ => "",
        };
        write!(
            f,
            "no usable worker model for {} work at {:?} tier or above{barred}; workers are never top-tier models. \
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
/// model, strongest tier first. OpenCode Go is nobody's second opinion, so it gets no review. The tail is only used when the chain has no usable
/// worker (the Security and Review chains are all Top tier).
fn candidate_lists(task: TaskType, floor: Tier, overrides: &Overrides) -> [Vec<&'static ModelSpec>; 2] {
    let ok = |s: &&'static ModelSpec| worker_eligible(s, floor) && allowed_for(task, s) && !(task == TaskType::Review && s.provider == ProviderId::OpenCodeGo);
    let chain: Vec<_> = chain_with(task, false, overrides).into_iter().filter(ok).collect();
    let mut rest: Vec<_> = models().iter().filter(ok).collect();
    rest.sort_by_key(|s| std::cmp::Reverse(s.tier));
    [chain, rest]
}

/// Among serving models (best first), one per provider at its best, prefer the least
/// busy provider; but a provider within [`SPREAD_SLACK`] of the least busy keeps its
/// chain position. Go does not say how much of its plan is used: it counts as used as the others
/// are, or every worker would go there first.
fn spread(serving: &[&'static ModelSpec], view: &WorkerView) -> &'static ModelSpec {
    let mut firsts: Vec<&'static ModelSpec> = Vec::new();
    for s in serving {
        if !firsts.iter().any(|f| f.provider == s.provider) {
            firsts.push(s);
        }
    }
    let known: Vec<f64> = firsts.iter().filter_map(|s| (view.plan_utilization)(s.provider)).collect();
    let usual = known.iter().sum::<f64>() / known.len().max(1) as f64;
    let unsaid = |p: ProviderId| if p == ProviderId::OpenCodeGo { usual } else { 0.0 };
    let load = |s: &ModelSpec| (view.plan_utilization)(s.provider).unwrap_or_else(|| unsaid(s.provider)) + LIVE_WORKER_LOAD * (view.live)(s.provider) as f64;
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
    Err(NoWorker { task, floor, go: view.usable.has_provider(ProviderId::OpenCodeGo) })
}

/// One usable model entry returned by [`available_models`].
#[derive(Debug, Clone, PartialEq)]
pub struct AvailableModel {
    pub spec: &'static ModelSpec,
    pub plan_utilization: Option<f64>,
    pub live_workers: usize,
}

/// Every catalog model Kael may pick as a worker that is currently usable (ready, not spent,
/// not excluded, billing allowed). Top-tier and very-hard-only models are never listed.
pub fn available_models(view: &WorkerView) -> Vec<AvailableModel> {
    let plan_left = |s: &ModelSpec| (view.plan_utilization)(s.provider).is_none_or(|used| used < PLAN_SPENT_AT);
    models()
        .iter()
        .filter(|s| worker_eligible(s, Tier::Light) && plan_left(s) && pick(&[*s], TaskType::Feature, view.usable, view.allow, view.context_tokens).is_some())
        .map(|spec| AvailableModel {
            spec,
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
        "Models Kael can pick a worker from right now. Kael picks each worker's model; `delegate` takes no provider or model:".to_string(),
    ];
    for m in list {
        let tier = format!("{:?}", m.spec.tier).to_lowercase();
        let mut meta = vec![tier];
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
    use kael_backend::ProviderId::{Claude, Codex, DeepSeek, Gemini, Grok};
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
    fn a_plan_that_does_not_say_how_much_is_used_gets_no_more_than_its_share() {
        let mut world = World::new(&[Claude, ProviderId::OpenCodeGo]);
        world.util.insert(Claude, 0.6);
        let brief = BriefSignals::editing(TaskType::Feature);
        assert_eq!(world.pick(&brief).unwrap().provider, Claude, "the chain's first keeps its place");
        world.live.insert(Claude, 3);
        assert_eq!(world.pick(&brief).unwrap().provider, ProviderId::OpenCodeGo);
    }

    #[test]
    fn opencode_go_gets_no_review_of_anothers_work_and_the_refusal_says_so() {
        let review = BriefSignals::editing(TaskType::Review);
        let refused = World::new(&[ProviderId::OpenCodeGo]).pick(&review).unwrap_err().to_string();
        assert!(refused.contains("opencode-go reviews no other model's work"), "{refused}");
        assert!(!World::new(&[]).pick(&review).unwrap_err().to_string().contains("opencode"));
        assert_eq!(World::new(&[ProviderId::OpenCodeGo, Grok]).pick(&review).unwrap().provider, Grok);
        assert_eq!(World::new(&[ProviderId::OpenCodeGo]).pick(&BriefSignals::editing(TaskType::HardDebug)).unwrap().provider, ProviderId::OpenCodeGo);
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
        assert_eq!(only_barred.pick(&BriefSignals::editing(TaskType::Security)), Err(NoWorker { task: TaskType::Security, floor: Tier::Everyday, go: false }));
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
        assert_eq!(world.pick(&BriefSignals::editing(TaskType::Review)).unwrap().id, "claude-sonnet-5-6");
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
    fn list_models_shows_only_what_kael_may_pick_as_a_worker() {
        let mut world = World::new(&[Claude, Codex, DeepSeek]);
        world.util.insert(Claude, 1.0);
        let util = |p: ProviderId| world.util.get(&p).copied();
        let live = |p: ProviderId| world.live.get(&p).copied().unwrap_or(0);
        let view = WorkerView { usable: &world.usable, allow: &world.allow, overrides: &world.overrides, plan_utilization: &util, live: &live, context_tokens: 0 };

        let list = available_models(&view);
        assert!(!list.is_empty());
        assert!(list.iter().all(|m| m.spec.tier != Tier::Top), "a top-tier model is never offered as a worker");
        assert!(!list.iter().any(|m| m.spec.provider == Claude), "spent claude excluded from list_models");
        assert!(list.iter().any(|m| m.spec.provider == Codex));
        let rendered = render_available_models(&list);
        assert!(rendered.contains("codex ") && !rendered.contains("claude "));
        assert!(rendered.contains("Kael picks each worker's model"));
        assert!(!rendered.contains("explicit-only"));
    }
}
