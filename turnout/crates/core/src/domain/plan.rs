//! The plan beside a chat: the steps of the work at hand, which the AI and the person both
//! change. The engine keeps it; this is what the window shows of it.

/// Where a step stands.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum StepState {
    #[default]
    Todo,
    Doing,
    Done,
    Failed,
    Skipped,
}

/// What the AI did to a step since the person's last message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    New,
    Changed,
}

/// The worker that has a step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StepWorker {
    pub id: String,
    /// It ended, and its work waits to be merged.
    pub ended: bool,
}

/// One step.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PlanStep {
    /// Never given to another step of the same plan.
    pub id: u32,
    pub text: String,
    pub state: StepState,
    /// Why it failed or was skipped.
    pub note: Option<String>,
    /// The worker whose work on it isn't in yet.
    pub worker: Option<StepWorker>,
    pub mark: Option<Mark>,
}

/// The plan of a chat; one without steps is no plan.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Plan {
    pub title: String,
    pub steps: Vec<PlanStep>,
    /// The steps the AI took out since the person's last message.
    pub removed: Vec<String>,
}

/// One change by hand.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlanChange {
    /// A new step at the end.
    Add(String),
    Edit { id: u32, text: String },
    Remove(u32),
    Set { id: u32, state: StepState },
    /// A step one place towards the start or the end.
    Move { id: u32, up: bool },
}

impl Plan {
    pub fn is_empty(&self) -> bool {
        self.steps.is_empty()
    }

    pub fn step(&self, id: u32) -> Option<&PlanStep> {
        self.steps.iter().find(|s| s.id == id)
    }

    /// Every step is done or skipped.
    pub fn finished(&self) -> bool {
        let settled = |s: &PlanStep| matches!(s.state, StepState::Done | StepState::Skipped);
        !self.is_empty() && self.steps.iter().all(settled)
    }

    /// Whether any step was begun.
    pub fn begun(&self) -> bool {
        self.steps.iter().any(|s| s.state != StepState::Todo)
    }

    /// The place of the step to keep in view: the one being done, else one that failed, else the
    /// next.
    pub fn current(&self) -> Option<usize> {
        let first = |state| self.steps.iter().position(|s| s.state == state);
        first(StepState::Doing)
            .or_else(|| first(StepState::Failed))
            .or_else(|| first(StepState::Todo))
    }

    /// "2 of 5 done, 1 failed, 1 skipped".
    pub fn tally(&self) -> String {
        let count = |state| self.steps.iter().filter(|s| s.state == state).count();
        let mut out = format!("{} of {} done", count(StepState::Done), self.steps.len());
        for (state, word) in [(StepState::Failed, "failed"), (StepState::Skipped, "skipped")] {
            let n = count(state);
            if n > 0 {
                out.push_str(&format!(", {n} {word}"));
            }
        }
        out
    }
}

impl PlanStep {
    /// Where a press on its mark takes it: a step that is over in any way is to do again, any
    /// other is done.
    pub fn pressed(&self) -> StepState {
        match self.state {
            StepState::Todo | StepState::Doing => StepState::Done,
            StepState::Done | StepState::Failed | StepState::Skipped => StepState::Todo,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan(states: &[StepState]) -> Plan {
        let step = |(i, state): (usize, &StepState)| PlanStep {
            id: i as u32 + 1,
            text: format!("step {i}"),
            state: *state,
            ..PlanStep::default()
        };
        Plan {
            steps: states.iter().enumerate().map(step).collect(),
            ..Plan::default()
        }
    }

    #[test]
    fn a_failed_step_is_counted_and_never_finishes_a_plan() {
        use StepState::{Done, Failed, Skipped};
        let failed = plan(&[Done, Failed, Skipped]);
        assert_eq!(failed.tally(), "1 of 3 done, 1 failed, 1 skipped");
        assert!(!failed.finished());
        assert!(plan(&[Done, Skipped]).finished());
        assert!(!Plan::default().finished());
    }

    #[test]
    fn the_step_at_work_is_kept_in_view() {
        use StepState::{Doing, Done, Failed, Todo};
        assert_eq!(plan(&[Done, Todo, Doing]).current(), Some(2));
        assert_eq!(plan(&[Done, Todo, Failed]).current(), Some(2));
        assert_eq!(plan(&[Done, Todo, Todo]).current(), Some(1));
        assert_eq!(plan(&[Done]).current(), None);
    }

    #[test]
    fn a_press_on_a_mark_ticks_it_or_puts_it_back() {
        use StepState::{Doing, Done, Failed, Skipped, Todo};
        let after = |state| plan(&[state]).steps[0].pressed();
        assert_eq!([after(Todo), after(Doing)], [Done; 2]);
        assert_eq!([after(Done), after(Failed), after(Skipped)], [Todo; 3]);
    }
}
