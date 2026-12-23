//! Taking over a whole list: what a CLI's own to-do tool reports, or an agent without Kael's
//! tool writes in its answer.

use super::{clean, plain, NewStep, PlanStep, StepState, WorkPlan, MOST_STEPS, NOTE_CHARS, STEP_CHARS};

/// One row of such a list.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PlanRow {
    /// The step it is, when the row says.
    pub id: Option<u32>,
    pub text: String,
    pub state: StepState,
    pub note: Option<String>,
}

impl WorkPlan {
    /// Make the plan say what `rows` say. A row is the step it numbers, else the one with the
    /// same words, else a new one; a step no row names is gone. What the person did by hand, a
    /// worker's step and what failed or was done stay whatever the rows say. Rows that share no
    /// step with the plan are another plan, which keeps only what the person did by hand, what a
    /// worker has and what failed.
    pub fn rewrite(&mut self, rows: &[PlanRow]) {
        let rows: Vec<PlanRow> = rows.iter().filter_map(|r| Some(PlanRow { text: clean(&r.text, STEP_CHARS)?, ..r.clone() })).take(MOST_STEPS).collect();
        if rows.is_empty() {
            return;
        }
        let matched: Vec<Option<u32>> = rows.iter().map(|r| self.step_of(r)).collect();
        let kept = |s: &PlanStep| s.text_by_person || s.state_by_person || s.held_by().is_some();
        if matched.iter().all(Option::is_none) {
            let stay = |s: &PlanStep| kept(s) || s.state == StepState::Failed;
            let (steps, dropped) = (self.steps.iter().filter(|s| stay(s)).cloned().collect(), std::mem::take(&mut self.dropped));
            *self = WorkPlan { steps, dropped, ..self.next() };
        }
        self.number = self.number.max(1);
        let mut seen: Vec<u32> = Vec::new();
        let mut steps: Vec<PlanStep> = Vec::new();
        for (row, id) in rows.iter().zip(matched) {
            match id.filter(|id| !seen.contains(id)).and_then(|id| self.step(id).cloned()) {
                Some(step) => {
                    seen.push(step.id);
                    steps.push(told_by(step, row));
                }
                None if self.dropped.iter().any(|d| plain(&d.text) == plain(&row.text)) => {}
                None => {
                    let id = self.give_id();
                    let NewStep { text, state } = NewStep { text: row.text.clone(), state: row.state };
                    steps.push(PlanStep { id, text, state, note: note_of(row), ..PlanStep::default() });
                }
            }
        }
        for (at, step) in self.steps.iter().enumerate() {
            let stays = kept(step) || matches!(step.state, StepState::Failed | StepState::Done);
            if stays && !seen.contains(&step.id) {
                let before = self.steps[..at].iter().rev().find_map(|b| steps.iter().position(|s| s.id == b.id));
                steps.insert(before.map_or(0, |b| b + 1), step.clone());
            }
        }
        self.steps = steps;
    }

    fn step_of(&self, row: &PlanRow) -> Option<u32> {
        let same = plain(&row.text);
        let by_words = || self.steps.iter().find(|s| plain(&s.text) == same).map(|s| s.id);
        row.id.filter(|id| self.step(*id).is_some()).or_else(by_words)
    }
}

fn note_of(row: &PlanRow) -> Option<String> {
    row.note.as_deref().and_then(|n| clean(n, NOTE_CHARS))
}

/// `step` as `row` has it, but for what the agent may not change. A list that knows only to do,
/// doing and done says nothing against a step that failed or was skipped.
fn told_by(step: PlanStep, row: &PlanRow) -> PlanStep {
    let held = step.held_by().is_some();
    let text = if step.text_by_person || step.state == StepState::Done { step.text } else { row.text.clone() };
    let tells_less = row.state == StepState::Todo && matches!(step.state, StepState::Failed | StepState::Skipped);
    if held || step.state_by_person || tells_less {
        return PlanStep { text, ..step };
    }
    let note = note_of(row).or_else(|| step.note.filter(|_| step.state == row.state));
    PlanStep { text, state: row.state, note, worker: step.worker.filter(|_| row.state == StepState::Done), ..step }
}
