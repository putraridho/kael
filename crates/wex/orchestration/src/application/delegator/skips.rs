//! What auto mode skipped of the workers' calls: written down as each is refused, so it is kept
//! however the worker's run ends, and read by the planner and the person.

use std::sync::{Arc, Mutex};

use kael_backend::auto_skip::{skipped_line, Skipped};
use kael_shared::domain::secrets::redact;

use crate::application::ports::OnSkip;
use crate::domain::leave::Leave;
use crate::domain::worker_step::WorkerStep;

use super::{lock, Delegator};

/// The calls that auto mode skipped, each once however often it was tried.
#[derive(Clone, Default)]
pub(super) struct Skips(Arc<Mutex<Vec<Skipped>>>);

impl Skips {
    /// `false` when it is there already.
    fn add(&self, skipped: Skipped) -> bool {
        let mut kept = lock(&self.0);
        let new = !kept.contains(&skipped);
        if new {
            kept.push(skipped);
        }
        new
    }

    pub(super) fn list(&self) -> Vec<Skipped> {
        lock(&self.0).clone()
    }

    pub(super) fn is_empty(&self) -> bool {
        lock(&self.0).is_empty()
    }
}

impl Delegator {
    /// Whether the person is in auto mode now, where nothing waits for them.
    pub(super) fn in_auto(&self) -> bool {
        self.leave_now()() == Leave::All
    }

    /// Hears what auto mode refuses worker `id`: it goes on the worker's steps and into `run`, and,
    /// when its work counts (`part` names it), into the delegation's own list and to the person.
    pub(super) fn on_skip(&self, id: &str, run: &Skips, part: Option<(&str, &Skips)>) -> OnSkip {
        let (id, run, records, front) = (id.to_string(), run.clone(), self.records.clone(), self.front());
        let part = part.map(|(title, all)| (title.to_string(), all.clone()));
        Arc::new(move |mut skipped| {
            skipped.summary = redact(&skipped.summary).text;
            if !run.add(skipped.clone()) {
                return;
            }
            if let Some(records) = &records {
                records.note_step(&id, &WorkerStep::Note(skipped_line(&skipped)).capped());
            }
            let Some((title, all)) = &part else { return };
            let skipped = skipped.by_worker(title);
            if all.add(skipped.clone()) {
                if let Some((desk, conversation)) = &front {
                    desk.skipped(conversation, &skipped);
                }
            }
        })
    }
}
