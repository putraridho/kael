//! Taking over a whole list: what a CLI's own to-do tool reports, or an agent without Kael's
//! tool writes in its answer.

use super::{clean, plain, PlanStep, StepState, WorkPlan, MOST_STEPS, NOTE_CHARS, STEP_CHARS};

/// One row of such a list.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PlanRow {
    /// The step it is, when the row says.
    pub id: Option<u32>,
    pub text: String,
    /// The text with the id in front, as it stood there: `s3 bucket` names no step when there
    /// is no step 3.
    pub whole: String,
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
        let rows = self.rows_of_now(rows);
        if rows.is_empty() {
            return;
        }
        let kept = |s: &PlanStep| s.text_by_person || s.state_by_person || s.held_by().is_some();
        let matched = self.steps_of(&rows);
        if matched.iter().all(Option::is_none) {
            let stay = |s: &PlanStep| kept(s) || s.state == StepState::Failed;
            let (steps, dropped) = (self.steps.iter().filter(|s| stay(s)).cloned().collect(), std::mem::take(&mut self.dropped));
            *self = WorkPlan { steps, dropped, ..self.next() };
        }
        self.number = self.number.max(1);
        let mut steps: Vec<PlanStep> = Vec::new();
        for (row, id) in rows.iter().zip(&matched) {
            match id.and_then(|id| self.step(id).cloned()) {
                Some(step) => steps.push(told_by(step, row)),
                None if self.dropped.iter().any(|d| plain(&d.text) == plain(&row.text)) => {}
                None => {
                    let id = self.give_id();
                    steps.push(PlanStep { id, text: row.text.clone(), state: row.state, note: note_of(row), ..PlanStep::default() });
                }
            }
        }
        let stays = |s: &PlanStep| kept(s) || matches!(s.state, StepState::Failed | StepState::Done);
        for (at, step) in self.steps.iter().enumerate() {
            if stays(step) && !matched.contains(&Some(step.id)) {
                let before = self.steps[..at].iter().rev().find_map(|b| steps.iter().position(|s| s.id == b.id));
                steps.insert(before.map_or(0, |b| b + 1), step.clone());
            }
        }
        while steps.len() > MOST_STEPS {
            let last = steps.iter().rposition(|s| !stays(s)).unwrap_or(steps.len() - 1);
            steps.remove(last);
        }
        self.steps = steps;
    }

    /// `rows` with ids of steps there are. An id that was never given is a word of the text. A
    /// row of a step that is gone says nothing: the person, or the agent itself, took it out
    /// after the agent had last read the plan.
    fn rows_of_now(&self, rows: &[PlanRow]) -> Vec<PlanRow> {
        let gone = |r: &PlanRow| r.id.is_some_and(|id| id <= self.last_id() && self.step(id).is_none()) && !self.says(&r.text);
        let named = |r: &PlanRow| r.id.and_then(|id| self.step(id));
        let better = |r: &PlanRow, step: &PlanStep| rows.iter().any(|o| o.id == r.id && o.text != r.text && plain(&o.text) == plain(&step.text));
        let now = |r: &PlanRow| match named(r) {
            Some(step) if r.text.is_empty() => Some(PlanRow { text: step.text.clone(), ..r.clone() }),
            Some(step) if !better(r, step) => Some(PlanRow { text: clean(&r.text, STEP_CHARS)?, ..r.clone() }),
            _ => Some(PlanRow { id: None, text: clean(if r.whole.is_empty() { &r.text } else { &r.whole }, STEP_CHARS)?, ..r.clone() }),
        };
        rows.iter().filter(|r| !gone(r)).filter_map(now).take(MOST_STEPS).collect()
    }

    /// The step each row is, each step once.
    fn steps_of(&self, rows: &[PlanRow]) -> Vec<Option<u32>> {
        let mut free: Vec<&PlanStep> = self.steps.iter().collect();
        let mut take = |is: &dyn Fn(&PlanStep) -> bool| free.iter().position(|s| is(s)).map(|at| free.remove(at).id);
        let mut found: Vec<Option<u32>> = rows.iter().map(|r| r.id.and_then(|id| take(&|s| s.id == id))).collect();
        for (row, id) in rows.iter().zip(&mut found).filter(|(_, id)| id.is_none()) {
            let same = plain(&row.text);
            *id = take(&|s| plain(&s.text) == same);
        }
        found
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
