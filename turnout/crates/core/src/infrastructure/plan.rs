//! The plan of the open chat in the engine's store. The person changes it there at once, also
//! while a turn holds the engine: the AI's tool and the terminal change the same one.

use std::sync::{Arc, Mutex, PoisonError};

use kael_embed::plan::{self as kept, PersonChange, PlanDiff, PlanStore, WorkPlan};

use crate::domain::plan::{Mark, Plan, PlanChange, PlanStep, StepState, StepWorker};

/// Where the chat's plan is, once the engine knows its conversation.
#[derive(Clone, Default)]
pub struct Plans(Arc<Mutex<Option<Seat>>>);

struct Seat {
    store: Arc<dyn PlanStore>,
    conversation: String,
    /// The plan as the person's last message found it: what is new shows against it.
    before: Option<WorkPlan>,
    /// What the window was told last; `None` before it was told anything of this conversation.
    told: Option<Plan>,
    /// The plan as it was last read.
    last: Option<WorkPlan>,
    /// No session in the store belongs to the conversation yet: see [`Plans::unsaved`].
    unsaved: bool,
}

impl Plans {
    /// The chat's conversation is the one `eng` holds; it may have changed since the last look.
    pub fn follow(&self, eng: &kael_embed::Engine) {
        if let (Some(store), Some(conversation)) = (eng.plan_store(), eng.conversation_key()) {
            self.sit(store, conversation);
        }
    }

    pub(super) fn sit(&self, store: Arc<dyn PlanStore>, conversation: String) {
        let mut seat = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if seat.as_ref().is_some_and(|s| s.conversation == conversation) {
            return;
        }
        let before = store.load(&conversation).ok().flatten();
        // The window may show another conversation's plan, or the saved one of before: it is told
        // of this one even when that is none.
        *seat = Some(Seat { store, conversation, last: before.clone(), before, told: None, unsaved: false });
    }

    /// A message of the person's starts a turn with `plan`. The plan, when the window has to
    /// show it anew.
    pub fn begins(&self, plan: &WorkPlan) -> Option<Plan> {
        let mut seat = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let seat = seat.as_mut()?;
        seat.before = Some(plan.clone());
        seat.news(plan)
    }

    /// Whether the chat goes on in a session that isn't in the store yet, as after a compact. To
    /// the store the plan then belongs to the session before it alone, and goes when the person
    /// deletes that one: it is put back.
    pub fn unsaved(&self, unsaved: bool) {
        if let Some(seat) = self.0.lock().unwrap_or_else(PoisonError::into_inner).as_mut() {
            seat.unsaved = unsaved;
        }
    }

    /// The plan to put back, when the store lost it: see [`Self::unsaved`].
    fn lost(&self) -> Option<WorkPlan> {
        let seat = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        seat.as_ref().filter(|s| s.unsaved)?.last.clone()
    }

    /// Reads the plan again: what the window should show, when it is news.
    pub fn look(&self) -> Option<Plan> {
        let (store, conversation) = self.place()?;
        let kept = match store.load(&conversation).ok()? {
            None => match self.lost() {
                Some(lost) => store.change(&conversation, &mut |plan| plan.clone_from(&lost)).ok(),
                None => None,
            },
            kept => kept,
        };
        if let Some(seat) = self.0.lock().unwrap_or_else(PoisonError::into_inner).as_mut() {
            seat.last.clone_from(&kept);
        }
        let plan = kept.unwrap_or_default();
        let mut seat = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        seat.as_mut().filter(|s| s.conversation == conversation)?.news(&plan)
    }

    /// Where the plan is. The store may wait on another program, so nobody holds the seat while
    /// it works.
    fn place(&self) -> Option<(Arc<dyn PlanStore>, String)> {
        let seat = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        seat.as_ref().map(|s| (s.store.clone(), s.conversation.clone()))
    }

    /// Does what the person asked. Words they wrote into a step the AI took out meanwhile become
    /// a step of their own. `None` when no conversation is known yet.
    pub fn change(&self, change: &PlanChange) -> Option<Result<(), String>> {
        let (store, conversation) = self.place()?;
        let change = by_person(change);
        let mut outcome = Ok(());
        let saved = store.change(&conversation, &mut |plan| {
            outcome = match &change {
                PersonChange::Edit { id, text } if plan.step(*id).is_none() => {
                    plan.change_by_person(&PersonChange::Add { after: None, text: text.clone() })
                }
                change => plan.change_by_person(change),
            };
        });
        let done = outcome.and(saved.map(drop).map_err(|e| format!("it could not be saved: {e}")));
        let (Err(why), PersonChange::Add { text, .. } | PersonChange::Edit { text, .. }) = (&done, &change) else {
            return Some(done);
        };
        // The window shows the words already and has shut their field: it takes them back, and
        // the person gets them to copy.
        if let Some(seat) = self.0.lock().unwrap_or_else(PoisonError::into_inner).as_mut() {
            seat.told = None;
        }
        Some(Err(format!("{why}. You had written: {text}")))
    }
}

impl Seat {
    fn news(&mut self, plan: &WorkPlan) -> Option<Plan> {
        let shown = shown(plan, self.before.as_ref());
        if self.told.as_ref() == Some(&shown) {
            return None;
        }
        self.told = Some(shown.clone());
        Some(shown)
    }
}

/// `plan` as the window shows it, with what changed since `before` marked.
pub fn shown(plan: &WorkPlan, before: Option<&WorkPlan>) -> Plan {
    if plan.is_empty() {
        return Plan::default();
    }
    let changes = before.map_or_else(PlanDiff::default, |b| plan.changes_since(Some(b)));
    let mark = |id: u32| {
        if changes.added.contains(&id) {
            Some(Mark::New)
        } else {
            changes.edited.contains(&id).then_some(Mark::Changed)
        }
    };
    let step = |s: &kept::PlanStep| PlanStep {
        id: s.id,
        text: s.text.clone(),
        state: state(s.state),
        note: s.note.clone(),
        worker: s.held_by().map(|w| StepWorker { id: w.id.clone(), ended: w.ended }),
        mark: mark(s.id),
    };
    Plan {
        title: plan.title.clone(),
        steps: plan.steps.iter().map(step).collect(),
        removed: changes.removed,
    }
}

fn state(state: kept::StepState) -> StepState {
    match state {
        kept::StepState::Todo => StepState::Todo,
        kept::StepState::Doing => StepState::Doing,
        kept::StepState::Done => StepState::Done,
        kept::StepState::Failed => StepState::Failed,
        kept::StepState::Skipped => StepState::Skipped,
    }
}

fn by_person(change: &PlanChange) -> PersonChange {
    match change {
        PlanChange::Add(text) => PersonChange::Add { after: None, text: text.clone() },
        PlanChange::Edit { id, text } => PersonChange::Edit { id: *id, text: text.clone() },
        PlanChange::Remove(id) => PersonChange::Remove(*id),
        PlanChange::Set { id, state } => PersonChange::Set {
            id: *id,
            state: match state {
                StepState::Todo => kept::StepState::Todo,
                StepState::Doing => kept::StepState::Doing,
                StepState::Done => kept::StepState::Done,
                StepState::Failed => kept::StepState::Failed,
                StepState::Skipped => kept::StepState::Skipped,
            },
        },
        PlanChange::Move { id, up } => PersonChange::Move { id: *id, up: *up },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A store in memory.
    #[derive(Default)]
    struct Kept(Mutex<std::collections::HashMap<String, WorkPlan>>);

    impl PlanStore for Kept {
        fn load(&self, conversation: &str) -> std::io::Result<Option<WorkPlan>> {
            let all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            Ok(all.get(conversation).cloned())
        }

        fn change(&self, conversation: &str, edit: &mut dyn FnMut(&mut WorkPlan)) -> std::io::Result<WorkPlan> {
            let mut all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            let plan = all.entry(conversation.to_owned()).or_default();
            edit(plan);
            Ok(plan.clone())
        }
    }

    fn texts(plan: Option<Plan>) -> Vec<String> {
        plan.unwrap_or_default().steps.into_iter().map(|s| s.text).collect()
    }

    #[test]
    fn a_compacted_chat_keeps_its_plan_when_the_chat_before_it_is_deleted() {
        let (plans, store) = (Plans::default(), Arc::new(Kept::default()));
        let delete = || store.0.lock().unwrap_or_else(PoisonError::into_inner).clear();
        plans.sit(store.clone(), "c1".into());
        assert_eq!(plans.change(&PlanChange::Add("write the test".into())), Some(Ok(())));
        plans.look();
        plans.unsaved(true);
        delete();
        assert_eq!(plans.look(), None, "nothing changed");
        assert!(store.load("c1").is_ok_and(|p| p.is_some_and(|p| p.steps.len() == 1)));
        // Its own session is in the store: what goes now goes with it.
        plans.unsaved(false);
        delete();
        assert_eq!(plans.look(), Some(Plan::default()));
        assert!(store.load("c1").is_ok_and(|p| p.is_none()));
    }

    #[test]
    fn what_the_person_changes_is_shown_once_and_never_marked_as_the_ais() {
        let (plans, store) = (Plans::default(), Arc::new(Kept::default()));
        let add = PlanChange::Add("write the test".into());
        assert_eq!(plans.change(&add), None, "no conversation yet");
        plans.sit(store, "c1".into());
        assert_eq!(plans.look(), Some(Plan::default()), "the window may show an old one");
        assert_eq!(plans.look(), None);
        assert_eq!(plans.change(&add), Some(Ok(())));
        let shown = plans.look().unwrap_or_default();
        assert_eq!((shown.steps.len(), shown.steps[0].mark), (1, None));
        assert_eq!(plans.look(), None, "not news twice");
        let gone = plans.change(&PlanChange::Remove(9));
        assert!(gone.is_some_and(|r| r.is_err()));
        let late = plans.change(&PlanChange::Edit { id: 9, text: "and the docs".into() });
        assert_eq!(late, Some(Ok(())), "the step went while they wrote");
        assert_eq!(texts(plans.look()), ["write the test", "and the docs"]);
    }

    #[test]
    fn a_conversation_without_a_plan_takes_the_last_ones_off_the_window() {
        let (plans, store) = (Plans::default(), Arc::new(Kept::default()));
        plans.sit(store.clone(), "c1".into());
        let _ = plans.change(&PlanChange::Add("one".into()));
        assert_eq!(texts(plans.look()), ["one"]);
        plans.sit(store, "c2".into());
        assert_eq!(plans.look(), Some(Plan::default()));
    }
}
