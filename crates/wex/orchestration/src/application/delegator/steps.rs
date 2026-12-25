//! The plan beside the chat while workers carry out its steps: a step shows its worker, and is
//! ticked only once the work is in the working tree.

use std::sync::Arc;

use crate::application::ports::{StepBoard, StepEnd};
use crate::domain::delegation::{DelegateResult, Landing};

use super::Delegator;

impl StepEnd {
    /// Where `result` leaves the step of its worker.
    pub(super) fn of(result: &DelegateResult) -> Self {
        match &result.landing {
            _ if !result.ok => StepEnd::Failed(result.error.clone().unwrap_or_else(|| "the worker gave no result".into())),
            Landing::Report { .. } if !result.kept_back.is_empty() => StepEnd::Open,
            Landing::Report { .. } | Landing::AutoMerged { .. } => StepEnd::Done,
            Landing::Review(_) => StepEnd::ToMerge,
            Landing::NoChanges => StepEnd::Open,
        }
    }
}

impl Delegator {
    /// Show on `steps` which worker carries out which step.
    pub fn with_steps(mut self, steps: Option<Arc<dyn StepBoard>>) -> Self {
        self.steps = steps;
        self
    }

    pub(super) async fn step_given(&self, step: Option<&str>, worker: &str) {
        let (Some(steps), Some(step)) = (self.steps.clone(), step) else { return };
        let (step, worker) = (step.to_string(), worker.to_string());
        let _ = Self::off_thread(move || steps.given(&step, &worker)).await;
    }

    pub(super) async fn step_ended(&self, worker: &str, end: StepEnd) {
        let Some(steps) = self.steps.clone().filter(|_| !worker.is_empty()) else { return };
        let worker = worker.to_string();
        let _ = Self::off_thread(move || steps.ended(&worker, &end)).await;
    }
}
