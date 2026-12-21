//! Giving a turn a planner when the orchestration gate opens.

use kael_backend::{McpAttachment, ProviderId};
use kael_catalog::domain::model_table::{self as catalog, ModelSpec, Tier, Usable};
use kael_approval::domain::mode::Mode;
use kael_orchestration::domain::orchestration_gate as orchestrate;
use kael_orchestration::domain::orchestration_gate::Outcome;
use kael_routing::domain::decide as routing;
use kael_routing::domain::decide::{Pin, RouteDecision, RouteInput, RoutingState, SignalSource, Signals};
use super::Engine;

impl Engine {
    /// Providers whose CLI can have the delegate tool attached. A backend is cheap to
    /// build and says it itself, so no list of providers is kept here to drift.
    fn mcp_providers(&self) -> Vec<ProviderId> {
        kael_shared::ALL_PROVIDERS.into_iter().filter(|p| (self.backend_factory)(*p).capabilities().mcp.is_supported()).collect()
    }

    /// Whether this turn may have a planner at all. Plan mode changes nothing, and the
    /// planner's `merge` would change the working tree. What the person ruled out reaches
    /// the workers through the delegate tool, so they never pick it either.
    fn may_orchestrate(&self) -> bool {
        self.orchestrate && self.mode != Mode::Plan && !self.uncensored_asked()
    }

    /// Should this turn have a planner? The decision is [`orchestrate::choose_planner`];
    /// this supplies what it reads. The planner is the normal route's model when its CLI
    /// can take the tool, else the best Top model among the providers that can (the same
    /// routing, with only those providers usable, so a `/model` pin is still respected).
    pub(super) fn plan_orchestration(
        &self,
        signals: Option<&Signals>,
        normal: &RouteDecision,
        input: &RouteInput,
        base: &RoutingState,
    ) -> Outcome {
        let tool_ready = self.orch_setup.as_ref().is_some_and(|s| s.bin.is_some());
        let enabled = self.may_orchestrate();
        let mcp = if enabled { self.mcp_providers() } else { Vec::new() };
        let gate = self.gate();
        orchestrate::choose_planner(
            enabled,
            signals.map(|s| &s.orchestration),
            gate,
            normal.spec,
            tool_ready,
            &mcp,
            |keep| {
                let restricted = input.usable.filter(|p, id| keep.contains(&p) && catalog::find(p, id).is_some_and(|s| s.tier == Tier::Top));
                let mut state = base.clone();
                routing::decide(&mut state, &RouteInput { usable: &restricted, ..*input })
                    .ok()
                    .map(|d| d.spec)
                    .or_else(|| top_planner(&restricted, input.pin, normal.spec.provider))
            },
        )
    }

    /// How the gate scored this turn, for `/why`.
    pub(super) fn team_score(&self, signals: Option<&Signals>, normal: &RouteDecision, outcome: &Outcome) -> Option<orchestrate::TeamScore> {
        let enabled = self.may_orchestrate();
        let judged = signals.filter(|s| s.source == SignalSource::Jev);
        orchestrate::team_score(enabled, judged.map(|s| &s.orchestration), self.gate(), normal.spec, outcome)
    }

    /// The model, the `[route]` line and the tool to attach once orchestration has had its
    /// say. A planner's workers carry `conversation`, the conversation's key.
    pub(super) fn apply_orchestration(&self, outcome: Outcome, normal: &RouteDecision, conversation: Option<&str>) -> (&'static ModelSpec, String, Option<McpAttachment>) {
        match outcome {
            Outcome::Normal => (normal.spec, normal.reason.clone(), None),
            Outcome::Unavailable(why) => (normal.spec, format!("{}; orchestration skipped: {why}", normal.reason), None),
            Outcome::Planner(spec) => {
                let mut avoid = self.asked.ruled_out_models();
                for (p, m) in self.runtime.unusable_pairs() {
                    let pair = format!("{p}:{m}");
                    if !avoid.contains(&pair) {
                        avoid.push(pair);
                    }
                }
                let mcp = self.orch_setup.as_ref().and_then(|s| s.attachment(&self.dir, spec, &avoid, conversation, self.host.process_id()));
                let moved = if spec == normal.spec {
                    String::new()
                } else {
                    format!(" ({} cannot take the delegate tool)", normal.spec.provider)
                };
                let reason = format!("{}; orchestrating: {} {} plans{moved}, Jev picks the workers", normal.reason, spec.provider, spec.id);
                (spec, reason, mcp)
            }
        }
    }
}

/// A top model to plan with when the task's own chain has none (an everyday task such as a
/// feature): a top model that is not kept for very hard work first, the normal route's
/// provider first, else the catalog's order. A `/model` pin to one model is never overridden;
/// a provider pin keeps to that provider.
fn top_planner(usable: &Usable, pin: &Pin, normal: ProviderId) -> Option<&'static ModelSpec> {
    let allowed = |p: ProviderId| match pin {
        Pin::Auto => true,
        Pin::Provider(only) => p == *only,
        Pin::Model(..) => false,
    };
    catalog::models()
        .iter()
        .filter(|s| s.tier == Tier::Top && usable.contains(s) && allowed(s.provider))
        .min_by_key(|s| (s.very_hard_only, s.provider != normal))
}
