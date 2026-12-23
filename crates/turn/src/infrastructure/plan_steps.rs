//! The plan beside the chat, as the workers' server marks it: [`StepBoard`] over where plans
//! are kept.

use std::path::Path;

use kael_orchestration::application::ports::{StepBoard, StepEnd};
use kael_session::application::ports::PlanStore;
use kael_session::domain::work_plan::{id_of, StepState, WorkPlan};
use kael_session::infrastructure::plan_db::DbPlans;

/// The plan of one conversation. A plan that cannot be saved stops no worker.
pub struct PlanSteps {
    plans: DbPlans,
    conversation: String,
}

impl PlanSteps {
    pub fn new(state_dir: &Path, conversation: &str) -> Self {
        Self { plans: DbPlans::new(state_dir.to_path_buf()), conversation: conversation.to_string() }
    }

    fn change(&self, edit: &mut dyn FnMut(&mut WorkPlan)) {
        let _ = self.plans.change(&self.conversation, edit);
    }
}

impl StepBoard for PlanSteps {
    fn given(&self, step: &str, worker: &str) {
        let Some(id) = id_of(step) else { return };
        self.change(&mut |plan| plan.give_to_worker(id, worker));
    }

    fn ended(&self, worker: &str, end: &StepEnd) {
        let (state, note) = match end {
            StepEnd::Done => (StepState::Done, None),
            StepEnd::ToMerge => (StepState::Doing, None),
            StepEnd::Failed(why) => (StepState::Failed, why.lines().find(|l| !l.trim().is_empty())),
            StepEnd::Open => (StepState::Todo, None),
        };
        self.change(&mut |plan| plan.worker_ended(worker, state, note));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kael_session::domain::work_plan::PersonChange;

    #[test]
    fn a_step_follows_its_workers_work_to_the_merge_and_back() {
        let dir = kael_testkit::scratch_dir::scratch_dir("turn", "plan-steps");
        let steps = PlanSteps::new(&dir, "170-1");
        steps.given("s1", "wa-1");
        assert!(steps.plans.load("170-1").unwrap().is_none(), "without a plan nothing is kept");
        steps.change(&mut |plan| plan.change_by_person(&PersonChange::Add { after: None, text: "one".into() }).unwrap());
        let now = || steps.plans.load("170-1").unwrap().unwrap().steps[0].clone();
        steps.given("s1", "wa-1");
        steps.ended("wa-1", &StepEnd::Failed("\nno login\nmore".into()));
        assert_eq!((now().state, now().note.as_deref()), (StepState::Failed, Some("no login")));
        steps.given("s1", "wa-2");
        steps.ended("wa-1", &StepEnd::Done);
        assert_eq!(now().state, StepState::Doing, "the worker before it has no say any more");
        steps.ended("wa-2", &StepEnd::ToMerge);
        assert!(now().held_by().is_some_and(|w| w.ended));
        steps.ended("wa-2", &StepEnd::Done);
        assert_eq!(now().state, StepState::Done);
        steps.ended("wa-2", &StepEnd::Open);
        assert_eq!(now().state, StepState::Todo);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
