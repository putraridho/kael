//! Giving a turn a planner when the orchestration gate opens.

use kael_backend::{McpAttachment, ProviderId};
use kael_catalog::domain::model_table::{self as catalog, ModelSpec, Tier, Usable};
use kael_approval::domain::mode::Mode;
use kael_orchestration::domain::orchestration_gate as orchestrate;
use kael_orchestration::domain::grilling::GrillMode;
use kael_orchestration::domain::orchestration_gate::{Outcome, Wish};
use kael_routing::domain::decide as routing;
use kael_routing::domain::decide::{Pin, RouteDecision, RouteInput, RoutingState, SignalSource, Signals};
use crate::domain::team_choice::{self, GrillPick, GrillQuestion, TeamWords, Width};
use super::Engine;

impl Engine {
    /// Providers whose CLI can have the delegate tool attached. A backend is cheap to
    /// build and says it itself, so no list of providers is kept here to drift. Without its key
    /// nobody hears of OpenCode Go.
    pub(super) fn mcp_providers(&self) -> Vec<ProviderId> {
        kael_shared::ALL_PROVIDERS.into_iter().filter(|p| *p != ProviderId::OpenCodeGo || self.has_go_key()).filter(|p| (self.backend_factory)(*p).capabilities().mcp.is_supported()).collect()
    }

    /// Whether this turn may have a planner at all. Plan mode changes nothing, and the
    /// planner's `merge` would change the working tree. What the person ruled out reaches
    /// the workers through the delegate tool, so they never pick it either.
    fn may_orchestrate(&self) -> bool {
        self.orchestrate && self.may_swarm()
    }

    /// Whether this engine is running the pinned `Everything` Chief-of-Staff party chat,
    /// which coordinates other party chats via `party_*` rather than spawning worktree workers.
    pub(super) fn is_everything_coordinator(&self) -> bool {
        self.surface == kael_shared::domain::audit::Surface::Party
            && self.conversation_key().as_deref() == Some(crate::domain::party_event::EVERYTHING_KEY)
    }

    /// Whether a message that asks for workers may have a planner: bypasses `/agents off`,
    /// while still respecting Plan mode (no working-tree edits), uncensored routes, and the
    /// `Everything` coordinator chat (which coordinates party chats instead of worktree workers).
    pub(super) fn may_swarm(&self) -> bool {
        self.mode != Mode::Plan && !self.uncensored_asked() && !self.is_everything_coordinator()
    }

    /// What the person's own words ask about workers.
    fn words(&self, prompt: &str) -> TeamWords {
        self.team_words.unwrap_or_else(|| TeamWords::read(prompt))
    }

    /// Whether Jev is asked what only matters to a team: it may start one, or the message does.
    pub(super) fn asks_about_teams(&self, prompt: &str) -> bool {
        self.orchestrate || self.words(prompt).wants_team(false)
    }

    /// Should this turn have a planner, how wide does it work, and is its workers' work grilled?
    /// Jev's pick uses [`orchestrate::choose_planner`]; a message that asks for workers
    /// [`orchestrate::choose_swarm_planner`], past the gate and its sequence veto. The planner is the
    /// normal route's model when it is Top-tier and its CLI can take the tool, else the best Top
    /// model among the providers that can (the same routing, with only those providers usable, so
    /// a `/model` pin is still respected).
    pub(super) fn plan_orchestration(
        &self,
        prompt: &str,
        signals: Option<&Signals>,
        normal: &RouteDecision,
        input: &RouteInput,
        base: &RoutingState,
    ) -> TeamPlan {
        let tool_ready = self.orch_setup.as_ref().is_some_and(|s| s.bin.is_some());
        let words = self.words(prompt);
        let mut plan = TeamPlan { wish: Wish::Unsaid, width: Width::Parts, spared: false, plans_low: false, grill: GrillPick::Off, words, alone: self.persons_mode() == Mode::Auto, outcome: Outcome::Normal };
        if let Some(planner) = &self.calling_back {
            plan.outcome = self.returning_planner(planner, normal, tool_ready, input, base);
            return plan;
        }
        let judged = signals.map(|s| &s.orchestration);
        plan.wish = if words.wants_team(self.orchestrate) {
            Wish::Team
        } else if words.refuses_team() {
            Wish::OneModel
        } else {
            Wish::Unsaid
        };
        if self.may_swarm() {
            plan.plans_low = self.plans_low(input);
            let picks = judged.filter(|_| self.orchestrate);
            plan.width = team_choice::width(&words, picks, plan.plans_low);
            plan.spared = plan.width != team_choice::width(&words, picks, false);
            plan.grill = team_choice::grill(&words, judged, self.grilling, self.calls_back());
        }
        let allowed = match plan.wish {
            Wish::Team => self.may_swarm(),
            Wish::OneModel => false,
            Wish::Unsaid => self.may_orchestrate(),
        };
        let mcp = if allowed { self.mcp_providers() } else { Vec::new() };
        let restricted = |keep: &[ProviderId]| top_route(keep, normal, input, base);
        plan.outcome = if plan.wish == Wish::Team {
            orchestrate::choose_swarm_planner(allowed, normal.spec, tool_ready, &mcp, restricted)
        } else {
            orchestrate::choose_planner(allowed, judged, self.gate(), normal.spec, tool_ready, &mcp, restricted)
        };
        plan
    }

    /// Whether every provider the turn could use has nearly used up its plan; Go does not say how
    /// much is used, so it does not count.
    fn plans_low(&self, input: &RouteInput) -> bool {
        let mut usable = kael_shared::ALL_PROVIDERS.into_iter().filter(|p| *p != ProviderId::OpenCodeGo && catalog::models().iter().any(|m| m.provider == *p && input.usable.contains(m))).peekable();
        usable.peek().is_some() && usable.all(|p| self.runtime.plan_used_to(p, PLANS_LOW_AT))
    }

    /// Who collects the workers' results: the planner that started them while it can still take
    /// the turn, else a planner chosen as for a swarm.
    fn returning_planner(&self, planner: &str, normal: &RouteDecision, tool_ready: bool, input: &RouteInput, base: &RoutingState) -> Outcome {
        let allowed = self.may_swarm();
        let mcp = if allowed { self.mcp_providers() } else { Vec::new() };
        let same = planner.split_once(':').and_then(|(p, id)| catalog::find(p.parse().ok()?, id)).filter(|s| input.usable.contains(s));
        orchestrate::choose_swarm_planner(allowed, same.unwrap_or(normal.spec), tool_ready, &mcp, |keep| top_route(keep, normal, input, base))
    }

    /// How the gate scored this turn, for `/why`.
    pub(super) fn team_score(&self, signals: Option<&Signals>, normal: &RouteDecision, plan: &TeamPlan) -> Option<orchestrate::TeamScore> {
        let enabled = self.may_orchestrate();
        let judged = signals.filter(|s| s.source == SignalSource::Jev);
        let score = orchestrate::team_score(enabled, plan.wish, judged.map(|s| &s.orchestration), self.gate(), normal.spec, &plan.outcome)?;
        Some(orchestrate::TeamScore { swarm: plan.swarms(), ..score })
    }

    /// The model, the `[route]` line, the tool to attach and what goes with it once orchestration
    /// has had its say. A planner's workers carry `conversation`, the conversation's key, and none
    /// is OpenCode Go's when `without_go`, or one that a privacy rule keeps the conversation's files
    /// from: a brief can have an answer that was made from them.
    pub(super) fn apply_orchestration(&self, plan: TeamPlan, normal: &RouteDecision, conversation: &str, without_go: bool) -> Applied {
        let alone = |reason: String| Applied { spec: normal.spec, reason, mcp: None, planner_note: None, grill: GrillPick::Off };
        let spec = match &plan.outcome {
            Outcome::Normal => return alone(normal.reason.clone()),
            Outcome::Unavailable(why) => return alone(format!("{}; {} skipped: {why}", normal.reason, if plan.width == Width::Swarm { "swarm" } else if plan.asked_for_agents() { "team" } else { "orchestration" })),
            Outcome::Planner(spec) => *spec,
        };
        let mut avoid = self.asked.ruled_out_models();
        let go = catalog::models().iter().filter(|m| without_go && m.provider == ProviderId::OpenCodeGo).map(|m| (m.provider, m.id.to_string()));
        let files = self.guards.verdict_on_files(&self.dir, self.sessions.files_of_turns());
        let kept_from = catalog::models().iter().filter(|m| files.denial(m.provider).is_some()).map(|m| (m.provider, m.id.to_string()));
        for (p, m) in self.runtime.unusable_pairs().into_iter().chain(go).chain(kept_from) {
            let pair = format!("{p}:{m}");
            if !avoid.contains(&pair) {
                avoid.push(pair);
            }
        }
        let key = GrillQuestion::key_of(self.turn_asked_ms.unwrap_or(self.turn_started_ms), plan.plans_low);
        let said = plan.words.ask.grill.map(|yes| if yes { GrillMode::On } else { GrillMode::Off });
        let wanted = plan.grill.mode(&key);
        let grill = said.unwrap_or_else(|| self.work_grill.clone().map_or(wanted.clone(), |earlier| earlier.stricter(wanted.clone())));
        let pick = if grill == wanted { plan.grill } else { GrillPick::of(&grill) };
        let setup = self.orch_setup.as_ref().map(|s| orchestrate::Setup {
            call_back: (s.call_back && !self.waits_for_workers) || self.calling_back.is_some(),
            asked: self.asked.turn_avoids(),
            grill,
            ..s.clone()
        });
        let mcp = setup.and_then(|s| s.attachment(&self.dir, spec, &avoid, Some(conversation), self.host.process_id()));
        self.tell_workers(true);
        let moved = if spec == normal.spec || (self.backend_factory)(normal.spec.provider).capabilities().mcp.is_supported() {
            String::new()
        } else {
            format!(" ({} cannot take the delegate tool)", normal.spec.provider)
        };
        let kind = if plan.swarms() { "swarming" } else if plan.asked_for_agents() { "a team, as asked" } else { "orchestrating" };
        let reason = match self.calling_back {
            Some(_) => format!("workers finished: {} {} collects their results", spec.provider, spec.id),
            None => format!("{}; {kind}: {} {} plans{moved}, Jev picks the workers", normal.reason, spec.provider, spec.id),
        };
        let planner_note = self.calling_back.is_none().then(|| plan.planner_note()).flatten();
        let grill = if mcp.is_some() { pick } else { GrillPick::Off };
        Applied { spec, reason, grill, planner_note: planner_note.filter(|_| mcp.is_some()), mcp }
    }
}

/// How much of a plan's window is used when it counts as nearly used up.
const PLANS_LOW_AT: f64 = 0.80;

/// What orchestration makes of a turn.
pub(super) struct TeamPlan {
    pub(super) outcome: Outcome,
    /// What the message says about having workers.
    wish: Wish,
    width: Width,
    /// Jev would have picked a swarm, had the plans more left.
    spared: bool,
    /// Every plan the turn could use is nearly used up.
    plans_low: bool,
    grill: GrillPick,
    words: TeamWords,
    /// The person is in auto mode, where they are asked nothing.
    alone: bool,
}

impl TeamPlan {
    fn swarms(&self) -> bool {
        self.width == Width::Swarm && matches!(self.outcome, Outcome::Planner(_))
    }

    /// Whether the person asked for more than one agent, and not for a swarm of them.
    fn asked_for_agents(&self) -> bool {
        self.wish == Wish::Team && self.width == Width::Parts && self.words.agents()
    }

    fn planner_note(&self) -> Option<String> {
        team_choice::planner_note(self.width, &self.words, self.grill, self.alone)
    }

    /// What the person is told before the turn starts: what they asked for that cannot be, and
    /// what Kael settled without asking them.
    pub(super) fn notice(&self) -> Option<String> {
        let team = matches!(self.outcome, Outcome::Planner(_));
        let mut said: Vec<String> = Vec::new();
        if self.wish == Wish::Team && self.outcome == Outcome::Normal {
            said.push("No workers start in plan mode or for an uncensored request, so one model answers.".into());
        }
        if self.words.ask.grill == Some(true) && self.wish == Wish::OneModel {
            said.push("This is not grilled: that takes workers, and you asked for none.".into());
        }
        if team && self.spared {
            said.push("Your plans are nearly used up, so Kael starts a few workers instead of a swarm. Say \"swarm this\" for a swarm.".into());
        }
        if team && self.grill == GrillPick::Always {
            said.push(team_choice::GRILLED_WITHOUT_ASKING.into());
        }
        (!said.is_empty()).then(|| said.iter().map(|line| format!("[team] {line}")).collect::<Vec<_>>().join("\n"))
    }
}

/// The turn as orchestration has it start.
pub(super) struct Applied {
    pub(super) spec: &'static ModelSpec,
    pub(super) reason: String,
    pub(super) mcp: Option<McpAttachment>,
    pub(super) planner_note: Option<String>,
    pub(super) grill: GrillPick,
}

/// The top model the turn would go to if only the providers in `keep` could take it.
fn top_route(keep: &[ProviderId], normal: &RouteDecision, input: &RouteInput, base: &RoutingState) -> Option<&'static ModelSpec> {
    let restricted = input.usable.filter(|p, id| keep.contains(&p) && catalog::find(p, id).is_some_and(|s| s.tier == Tier::Top));
    let mut state = base.clone();
    routing::decide(&mut state, &RouteInput { usable: &restricted, ..*input })
        .ok()
        .map(|d| d.spec)
        .or_else(|| top_planner(&restricted, input.pin, normal.spec.provider))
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
