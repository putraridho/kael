//! The plan beside the chat, as the engine keeps it: shown to each model, changed by the
//! person, and put back when a turn is undone.

use kael_approval::domain::mode::Mode;
use kael_backend::{Backend, ProviderId};
use kael_session::domain::turn_record::{TurnRecord, NOTES_END};
use kael_session::domain::work_plan::{PersonChange, StepState, StepStates, WorkPlan};

use crate::application::plan_watch::{PlanTool, PlanWatch};
use crate::application::ports::{PlanNews, Ui};
use crate::domain::go_rule;
use crate::domain::plan_notes::{self, Hand};
use super::Engine;

impl Engine {
    /// Keep a plan with each conversation, which `plans` gives the agents a tool for.
    pub fn with_plans(mut self, plans: Option<PlanTool>) -> Self {
        self.plans = plans;
        self
    }

    /// The plan of this conversation, when it has one with a step.
    pub fn plan(&self) -> Option<WorkPlan> {
        let plans = self.plans.as_ref()?;
        self.persist.as_ref()?;
        plans.store.load(&self.conversation_key()?).ok().flatten().filter(|p| !p.is_empty())
    }

    /// Where the plans are, for a front end that shows them while a turn runs.
    pub fn plan_store(&self) -> Option<std::sync::Arc<dyn kael_session::application::ports::PlanStore>> {
        self.plans.as_ref().filter(|_| self.persist.is_some()).map(|p| p.store.clone())
    }

    /// Whether plans are kept in this session.
    pub fn keeps_plans(&self) -> bool {
        self.plans.is_some() && self.persist.is_some()
    }

    /// Change the plan as the person asked by hand, starting the conversation when it has none.
    pub fn change_plan(&mut self, change: &PersonChange) -> Result<WorkPlan, String> {
        if !self.keeps_plans() {
            return Err("no plan is kept in this session".to_string());
        }
        let conversation = self.start_conversation();
        let plans = self.plans.as_ref().ok_or("no plan is kept in this session")?;
        let mut outcome = Ok(());
        let plan = plans.store.change(&conversation, &mut |plan| outcome = plan.change_by_person(change));
        outcome?;
        plan.map_err(|e| format!("the plan could not be saved: {e}"))
    }

    /// A message of the person's starts a turn: a finished plan makes room, and the front end
    /// learns what the turn begins with. A command that runs in a mode of its own, and the
    /// workers' news, leave the plan alone.
    pub(super) fn begin_plan(&mut self, ui: &mut dyn Ui) {
        if !self.keeps_plans() {
            return;
        }
        let mut plan = self.plan();
        let own = self.lent.is_empty() && self.calling_back.is_none();
        if let Some(how) = plan.as_ref().filter(|_| own && self.sessions.security().is_none()).and_then(go_rule::plan_shows) {
            self.sessions.had_security(how);
        }
        if own && plan.as_ref().is_some_and(WorkPlan::finished) {
            if let Some((plans, conversation)) = self.plans.as_ref().zip(self.conversation_key()) {
                plan = plans.store.change(&conversation, &mut WorkPlan::end).ok();
            }
        }
        if own {
            ui.plan(PlanNews::Begins(&plan.clone().unwrap_or_default()));
        }
        self.plan_starts.push((self.sessions.turns(), plan));
        if let (Some(plans), Some(conversation), Some(asked_ms)) = (&self.plans, self.conversation_key(), self.turn_asked_ms) {
            let _ = plans.store.note_turn(&conversation, asked_ms);
        }
    }

    /// A turn that ended without an answer leaves no step being done: nobody is at it.
    pub(super) fn end_plan(&mut self, answered: bool, ui: &mut dyn Ui) {
        let left = |plan: &WorkPlan| plan.steps.iter().any(|s| s.state == StepState::Doing && s.held_by().is_none());
        if answered || !self.plan().is_some_and(|plan| left(&plan)) {
            return;
        }
        if let Some((plans, conversation)) = self.plans.as_ref().zip(self.conversation_key()) {
            if let Ok(plan) = plans.store.change(&conversation, &mut WorkPlan::nobody_at_it) {
                ui.plan(PlanNews::Is(&plan));
            }
        }
    }

    /// How the turn logged at `turn`, or the next one after notes there, found the plan. `Err`
    /// when no turn follows; a turn from before the conversation was opened here is not known.
    fn start_of(&self, turn: usize) -> Result<(&TurnRecord, Option<&Option<WorkPlan>>), NoTurn> {
        let (at, record) = self.sessions.log().iter().enumerate().skip(turn).find(|(_, r)| !r.is_note()).ok_or(NoTurn)?;
        Ok((record, self.plan_starts.iter().rev().find(|(t, _)| *t <= at).map(|(_, before)| before)))
    }

    /// The plan as it was before logged turn `turn`, for a conversation that goes on from there.
    pub(super) fn plan_at(&self, turn: usize) -> PlanFromThere {
        let conversation = self.conversation_key();
        let stored = |asked_ms| self.plans.as_ref()?.store.at_turn(conversation.as_ref()?, asked_ms).ok()?;
        let plan = match self.start_of(turn) {
            Err(NoTurn) => self.plan(),
            Ok((_, Some(before))) => before.clone(),
            Ok((record, None)) => Some(record.shown.asked_ms).filter(|ms| *ms > 0).and_then(stored),
        };
        PlanFromThere { plan: plan.map(WorkPlan::for_another_conversation), conversation }
    }

    /// This conversation, just begun as a copy, goes on with `from`.
    pub(super) fn adopt_plan(&mut self, from: PlanFromThere) {
        let plan = from.plan.filter(|p| !p.is_empty());
        let copy = if plan.is_some() { Some(self.start_conversation()) } else { self.conversation_key() };
        let last_ms = self.sessions.log().iter().map(|r| r.shown.asked_ms).max().unwrap_or(0);
        let (Some(plans), Some(copy)) = (&self.plans, copy) else { return };
        if let Some(plan) = plan {
            let _ = plans.store.change(&copy, &mut |new| new.clone_from(&plan));
        }
        if let Some(conversation) = from.conversation {
            let _ = plans.store.copy_turns(&conversation, &copy, last_ms);
        }
    }

    /// Where the steps the plan moved since logged turn `turn` began had stood then. Within a turn
    /// of several attempts it is the next one's beginning: the work of this one stays.
    pub(super) fn plan_before_turn(&self, turn: usize) -> StepStates {
        let from = self.plan_starts.iter().map(|(t, _)| *t).find(|t| *t >= turn);
        let start = self.plan_starts.iter().rev().find(|(t, _)| Some(*t) == from).map(|(_, before)| before);
        start.zip(self.plan()).map(|(before, plan)| plan.states_moved_since(before.as_ref())).unwrap_or_default()
    }

    /// The work behind `states` was undone or came back: so do the steps. Returns the way back.
    pub(super) fn put_plan_back(&self, states: &StepStates) -> StepStates {
        let mut back = StepStates::default();
        if states.states.is_empty() || !self.keeps_plans() {
            return back;
        }
        if let Some((plans, conversation)) = self.plans.as_ref().zip(self.conversation_key()) {
            let _ = plans.store.change(&conversation, &mut |plan| back = plan.put_back(states));
        }
        back
    }

    /// Give the attempt on `provider` its plan: mounts the tool on `backend` when it takes one,
    /// puts the note in front of `sent`, and returns the watch over what the agent does. `None`
    /// when no plan is kept, or the privacy rules keep its words from this provider.
    ///
    /// With privacy rules the agent gets no tool: its answers would show the agent what the
    /// person writes into the plan meanwhile, which nothing checks.
    pub(super) fn mount_plan(&self, provider: ProviderId, backend: &mut dyn Backend, sent: &mut String) -> Option<PlanWatch> {
        let plans = self.plans.as_ref().filter(|_| self.persist.is_some() && !self.copied)?;
        let conversation = self.conversation_key()?;
        let now = plans.store.load(&conversation).ok()?.unwrap_or_default();
        if !self.guards.text_permitted(&self.dir, &plan_words(&now), provider) {
            return None;
        }
        let server = (plans.server)(&conversation);
        let takes_it = !self.guards.may_refuse_text() && backend.capabilities().mcp.is_supported();
        let server = Some(server).filter(|server| takes_it && (self.write_mcp)(server).is_ok());
        let hand = if server.is_some() { Hand::Tool } else { Hand::Block };
        let mut told = false;
        if self.lent.is_empty() {
            let mut untold = Vec::new();
            let mut plan = now;
            if !plan.is_empty() || plan.news().next().is_some() {
                plan = plans.store.change(&conversation, &mut |plan| untold = plan.tell_again()).ok()?;
                if !self.guards.text_permitted(&self.dir, &format!("{}\n{}", plan_words(&plan), untold.join("\n")), provider) {
                    return None;
                }
            }
            if let Some(note) = plan_notes::note(&plan, &untold, self.mode == Mode::Plan, hand) {
                *sent = format!("{note}{NOTES_END}{sent}");
                told = true;
            }
        }
        if let Some(server) = &server {
            backend.attach_mcp(server);
        }
        Some(PlanWatch::new(plans.store.clone(), conversation, server.as_ref(), told))
    }

    /// Put the steps of the plan back as they stood before logged turn `turn`, and forget how
    /// the turns from there on found them. Returned: what brings both back.
    pub(super) fn rewind_plan(&mut self, turn: usize) -> PlanWayBack {
        let steps = self.put_plan_back(&self.plan_before_turn(turn));
        let at = self.plan_starts.iter().position(|(t, _)| *t >= turn).unwrap_or(self.plan_starts.len());
        PlanWayBack { steps, starts: self.plan_starts.split_off(at) }
    }

    /// Undo [`Engine::rewind_plan`].
    pub(super) fn restore_plan(&mut self, back: PlanWayBack) {
        self.put_plan_back(&back.steps);
        self.plan_starts.extend(back.starts);
    }

    /// The words of the plan and of what the person changed in it, which go with every message:
    /// where it may go depends on them too.
    pub(super) fn plan_text(&self) -> String {
        self.plan().filter(|_| self.lent.is_empty() && !self.copied).map(|plan| plan_words(&plan)).unwrap_or_default()
    }
}

/// The plan a copy of a conversation begins with.
pub(super) struct PlanFromThere {
    pub(super) plan: Option<WorkPlan>,
    /// The conversation it is a copy of.
    pub(super) conversation: Option<String>,
}

/// No turn is logged there or after it.
struct NoTurn;

/// What a rewind changed in the plan.
#[derive(Default)]
pub(super) struct PlanWayBack {
    steps: StepStates,
    /// How the turns it took away had found the plan.
    starts: Vec<(usize, Option<WorkPlan>)>,
}

impl PlanWayBack {
    /// Put the steps of `plan` as they stood before the rewind.
    pub(super) fn redo(&self, plan: &mut WorkPlan) {
        plan.put_back(&self.steps);
    }
}

/// Every word of the plan that a model would read, with what it was not told yet.
fn plan_words(plan: &WorkPlan) -> String {
    let news: Vec<&str> = plan.news().collect();
    format!("{}\n{}", kael_session::domain::plan_text::for_agent(plan), news.join("\n"))
}
