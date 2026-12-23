//! What the person does to a plan by hand.

use super::{clean, plain, Dropped, PlanStep, StepState, WorkPlan, MOST_STEPS, STEP_CHARS};

/// One change by hand.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PersonChange {
    /// A new step after step `after`, or at the end.
    Add { after: Option<u32>, text: String },
    Edit { id: u32, text: String },
    Remove(u32),
    Set { id: u32, state: StepState },
    /// Move a step one place towards the start or the end.
    Move { id: u32, up: bool },
    /// Take the whole plan away.
    Clear,
}

/// What the agent is told of a move.
const REORDERED: &str = "changed the order of the steps";

impl WorkPlan {
    /// The person has set step `id` by hand, and no agent has heard of it yet.
    pub(super) fn just_set(&self, id: u32) -> bool {
        self.untold.iter().any(|t| t.starts_with(&format!("set step s{id} to ")))
    }

    /// The same of the order of the steps.
    pub(super) fn just_ordered(&self) -> bool {
        self.untold.iter().any(|t| t == REORDERED)
    }

    /// Do what the person did; `Err` says why it cannot be done. The agent is told of it.
    pub fn change_by_person(&mut self, change: &PersonChange) -> Result<(), String> {
        let told = match change {
            PersonChange::Add { after, text } => self.add_by_person(*after, text)?,
            PersonChange::Edit { id, text } => self.edit_by_person(*id, text)?,
            PersonChange::Remove(id) => {
                let at = self.at(*id).ok_or_else(|| gone(*id))?;
                let step = self.steps.remove(at);
                let told = format!("removed step s{id} ({}); don't do it", step.text);
                self.dropped.push(Dropped { id: *id, text: step.text });
                told
            }
            PersonChange::Set { id, state } => {
                let step = self.step_mut(*id).ok_or_else(|| gone(*id))?;
                if step.state == *state {
                    return Ok(());
                }
                step.state = *state;
                step.state_by_person = true;
                step.note = None;
                let told = format!("set step s{id} to ");
                self.untold.retain(|t| !t.starts_with(&told));
                format!("{told}{}", state.word())
            }
            PersonChange::Move { id, up } => {
                let at = self.at(*id).ok_or_else(|| gone(*id))?;
                let to = if *up { at.checked_sub(1) } else { Some(at + 1).filter(|to| *to < self.steps.len()) };
                let Some(to) = to else { return Ok(()) };
                self.steps.swap(at, to);
                REORDERED.to_string()
            }
            PersonChange::Clear => {
                self.end();
                self.untold.clear();
                self.telling.clear();
                "took the plan away".to_string()
            }
        };
        self.untold.retain(|t| *t != told);
        self.untold.push(told);
        Ok(())
    }

    fn add_by_person(&mut self, after: Option<u32>, text: &str) -> Result<String, String> {
        let text = clean(text, STEP_CHARS).ok_or("a step needs a text")?;
        if self.steps.len() >= MOST_STEPS {
            return Err(format!("a plan holds at most {MOST_STEPS} steps"));
        }
        let at = after.and_then(|id| self.at(id)).map_or(self.steps.len(), |at| at + 1);
        self.number = self.number.max(1);
        let id = self.give_id();
        self.dropped.retain(|d| plain(&d.text) != plain(&text));
        self.steps.insert(at, PlanStep { id, text: text.clone(), text_by_person: true, ..PlanStep::default() });
        Ok(format!("added step s{id}: {text}"))
    }

    fn edit_by_person(&mut self, id: u32, text: &str) -> Result<String, String> {
        let text = clean(text, STEP_CHARS).ok_or("a step needs a text")?;
        let step = self.step_mut(id).ok_or_else(|| gone(id))?;
        step.text_by_person |= step.text != text;
        step.text.clone_from(&text);
        self.untold.retain(|t| !t.starts_with(&format!("changed step s{id} ")));
        Ok(format!("changed step s{id} to: {text}"))
    }
}

fn gone(id: u32) -> String {
    format!("step s{id} is not in the plan any more")
}
