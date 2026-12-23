//! The plan beside the chat, as the engine keeps it: shown to each model, changed by the
//! person, and put back when a turn is undone.

use kael_approval::domain::mode::Mode;
use kael_backend::{Backend, ProviderId};
use kael_session::domain::turn_record::NOTES_END;
use kael_session::domain::work_plan::{PersonChange, StepStates, WorkPlan};

use crate::application::plan_watch::{PlanTool, PlanWatch};
use crate::application::ports::{PlanNews, Ui};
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
        self.plan_before = self.plan();
        if !self.lent.is_empty() || self.calling_back.is_some() {
            return;
        }
        if self.plan_before.as_ref().is_some_and(WorkPlan::finished) {
            if let Some((plans, conversation)) = self.plans.as_ref().zip(self.conversation_key()) {
                self.plan_before = plans.store.change(&conversation, &mut WorkPlan::end).ok();
            }
        }
        if self.keeps_plans() {
            ui.plan(PlanNews::Begins(&self.plan_before.clone().unwrap_or_default()));
        }
    }

    /// The states this turn moved, for its undo.
    pub(super) fn plan_moves(&self) -> StepStates {
        self.plan().map(|plan| plan.states_moved_since(self.plan_before.as_ref())).unwrap_or_default()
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
    pub(super) fn mount_plan(&self, provider: ProviderId, backend: &mut dyn Backend, sent: &mut String) -> Option<PlanWatch> {
        let plans = self.plans.as_ref().filter(|_| self.persist.is_some() && !self.copied)?;
        let conversation = self.conversation_key()?;
        let mut plan = plans.store.load(&conversation).ok()?.unwrap_or_default();
        if !self.guards.text_permitted(&self.dir, &plan_notes_text(&plan), provider) {
            return None;
        }
        let server = (plans.server)(&conversation);
        let mounted = backend.capabilities().mcp.is_supported() && (self.write_mcp)(&server).is_ok();
        let hand = if mounted {
            backend.attach_mcp(&server);
            Hand::Tool
        } else {
            Hand::Block
        };
        if self.lent.is_empty() {
            let untold = plan.take_untold();
            if !untold.is_empty() {
                let _ = plans.store.change(&conversation, &mut |plan| drop(plan.take_untold()));
            }
            if let Some(note) = plan_notes::note(&plan, &untold, self.mode == Mode::Plan, hand) {
                *sent = format!("{note}{NOTES_END}{sent}");
            }
        }
        Some(PlanWatch::new(plans.store.clone(), conversation, server.name, hand))
    }
}

/// Every word of the plan that a model would read.
fn plan_notes_text(plan: &WorkPlan) -> String {
    kael_session::domain::plan_text::for_agent(plan)
}
