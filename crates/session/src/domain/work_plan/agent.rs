//! What the agent's tool does to a plan.

use super::{clean, plain, PlanStep, StepState, WorkPlan, MOST_STEPS, NOTE_CHARS, STEP_CHARS};

/// A step the agent adds.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NewStep {
    pub text: String,
    pub state: StepState,
}

/// A step's new state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetStep {
    pub id: u32,
    pub state: StepState,
    pub note: Option<String>,
}

/// One call of the agent's tool. Its parts are done in this order.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AgentChange {
    /// Begin another plan with this title.
    pub start: Option<String>,
    pub remove: Vec<u32>,
    pub edit: Vec<(u32, String)>,
    pub add: Vec<NewStep>,
    /// Add after this step instead of at the end; 0 is before the first.
    pub after: Option<u32>,
    pub set: Vec<SetStep>,
    /// The person's message asks for this, so it may take back what they did by hand.
    pub user_asked: bool,
}

/// What came of a call.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Outcome {
    /// What was not done, and why, in words for the agent.
    pub refused: Vec<String>,
    /// Something was done.
    pub changed: bool,
}

const ASK_FIRST: &str = "Leave it, or repeat with user_asked: true if the user's message asks for this.";

impl WorkPlan {
    /// Do what the agent asks, but for what would take back the person's own changes or hide
    /// work that failed or is not merged.
    pub fn change_by_agent(&mut self, change: &AgentChange) -> Outcome {
        let before = self.clone();
        let mut refused = Vec::new();
        let asked = change.user_asked;
        if let Some(title) = &change.start {
            if let Err(why) = self.start(title, asked) {
                return Outcome { refused: vec![why], changed: false };
            }
        }
        for id in &change.remove {
            refused.extend(self.remove_by_agent(*id, asked).err());
        }
        for (id, text) in &change.edit {
            refused.extend(self.edit_by_agent(*id, text, asked).err());
        }
        let mut at = self.place_after(change.after, &mut refused);
        for new in &change.add {
            match self.add_by_agent(new, at, asked) {
                Ok(()) => at += 1,
                Err(why) => refused.push(why),
            }
        }
        for set in &change.set {
            refused.extend(self.set_by_agent(set, asked).err());
        }
        let changed = (&before.steps, &before.title, before.number) != (&self.steps, &self.title, self.number);
        Outcome { refused, changed }
    }

    fn start(&mut self, title: &str, asked: bool) -> Result<(), String> {
        if let Some(step) = self.steps.iter().find(|s| s.held_by().is_some()).filter(|_| !asked) {
            return Err(format!("no new plan yet: a worker still has step s{}. Collect its work first.", step.id));
        }
        let matters = |s: &&PlanStep| s.text_by_person || s.state_by_person || s.state == StepState::Failed;
        if let Some(step) = self.steps.iter().find(matters).filter(|_| !asked) {
            let why = if step.state == StepState::Failed { "it failed, and the user should see that" } else { "the user changed it by hand" };
            return Err(format!("no new plan: step s{} would go, and {why}. Change this plan instead, or repeat with user_asked: true if the user's message moves on to another job.", step.id));
        }
        let dropped = if asked { Vec::new() } else { std::mem::take(&mut self.dropped) };
        *self = WorkPlan { title: clean(title, STEP_CHARS).unwrap_or_default(), dropped, ..self.next() };
        Ok(())
    }

    fn found(&self, id: u32) -> Result<&PlanStep, String> {
        self.step(id).ok_or_else(|| match self.dropped.iter().find(|d| d.id == id) {
            Some(d) => format!("step s{id} ({}) is gone: the user removed it, so don't do it.", d.text),
            None => format!("there is no step s{id}."),
        })
    }

    fn remove_by_agent(&mut self, id: u32, asked: bool) -> Result<(), String> {
        let step = self.found(id)?;
        if let Some(w) = step.held_by() {
            return Err(format!("step s{id} stays: worker {} still has it.", w.id));
        }
        if !asked && (step.text_by_person || step.state_by_person) {
            return Err(format!("step s{id} stays: the user changed it by hand. {ASK_FIRST}"));
        }
        if !asked && step.state == StepState::Failed {
            return Err(format!("step s{id} stays: it failed, and the user should see that. Try it again, or set it to skipped with the reason."));
        }
        if !asked && step.state == StepState::Done {
            return Err(format!("step s{id} stays: it is done, and the plan keeps what was done."));
        }
        self.steps.retain(|s| s.id != id);
        Ok(())
    }

    fn edit_by_agent(&mut self, id: u32, text: &str, asked: bool) -> Result<(), String> {
        let step = self.found(id)?;
        let text = clean(text, STEP_CHARS).ok_or(format!("step s{id} needs a text."))?;
        if step.text == text {
            return Ok(());
        }
        if !asked && step.text_by_person {
            return Err(format!("step s{id} keeps its text: the user wrote it. {ASK_FIRST}"));
        }
        if !asked && step.state == StepState::Done {
            return Err(format!("step s{id} keeps its text: it is done. Add a step for what is new."));
        }
        if let Some(step) = self.step_mut(id) {
            step.text = text;
            step.text_by_person = false;
        }
        Ok(())
    }

    /// Where new steps go: after `after`, else at the end.
    fn place_after(&self, after: Option<u32>, refused: &mut Vec<String>) -> usize {
        let end = self.steps.len();
        match after {
            None => end,
            Some(0) => 0,
            Some(id) => self.at(id).map_or_else(
                || {
                    refused.push(format!("there is no step s{id} to add after, so new steps went to the end."));
                    end
                },
                |at| at + 1,
            ),
        }
    }

    fn add_by_agent(&mut self, new: &NewStep, at: usize, asked: bool) -> Result<(), String> {
        let text = clean(&new.text, STEP_CHARS).ok_or("a new step needs a text.")?;
        let same = plain(&text);
        if let Some(step) = self.steps.iter().find(|s| plain(&s.text) == same) {
            return Err(format!("\"{text}\" is in the plan already, as step s{}.", step.id));
        }
        if !asked && self.dropped.iter().any(|d| plain(&d.text) == same) {
            return Err(format!("\"{text}\" was not added: the user removed that step. {ASK_FIRST}"));
        }
        if self.steps.len() >= MOST_STEPS {
            return Err(format!("\"{text}\" was not added: a plan holds at most {MOST_STEPS} steps."));
        }
        self.dropped.retain(|d| plain(&d.text) != same);
        self.number = self.number.max(1);
        let id = self.give_id();
        self.steps.insert(at.min(self.steps.len()), PlanStep { id, text, state: new.state, ..PlanStep::default() });
        Ok(())
    }

    /// A step the person set back to do is the agent's to do again, once it has heard of it.
    fn set_by_agent(&mut self, set: &SetStep, asked: bool) -> Result<(), String> {
        let step = self.found(set.id)?;
        let (id, state) = (set.id, set.state);
        match step.held_by() {
            Some(_) if state == StepState::Doing => return Ok(()),
            Some(w) if state == StepState::Done => {
                return Err(format!("step s{id} is with worker {}: Kael ticks it when that work is merged. If that worker is gone, set the step to todo first.", w.id));
            }
            _ => {}
        }
        let stands = step.state != StepState::Todo || self.just_set(id);
        if !asked && step.state_by_person && step.state != state && stands {
            return Err(format!("step s{id} stays {}: the user set that by hand. {ASK_FIRST}", step.state.word()));
        }
        let note = set.note.as_deref().and_then(|n| clean(n, NOTE_CHARS));
        if matches!(state, StepState::Failed | StepState::Skipped) && note.is_none() {
            return Err(format!("step s{id} needs a note that says why it is {}.", state.word()));
        }
        if let Some(step) = self.step_mut(id) {
            step.state_by_person &= step.state == state;
            step.state = state;
            step.note = note;
            step.worker.take_if(|_| state != StepState::Done);
        }
        Ok(())
    }
}
