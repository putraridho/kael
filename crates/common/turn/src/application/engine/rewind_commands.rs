//! Rewind, restore, redo and fork: going back to just before one of the person's turns, in
//! this conversation or in a new one, with the files the turns changed.

use kael_changes::application::ports::WorkingTree;
use kael_changes::application::undo_turn::{undo, undo_keeping};
use kael_changes::domain::change_set::ChangeSummary;
use kael_changes::domain::undo_report::{UndoError, UndoReport};
use kael_session::domain::session::Sessions;
use kael_session::domain::work_plan::StepStates;

use crate::application::rewind::{RewindPreview, RewindRefused, RewindReport};
use crate::domain::checkpoints::Checkpoint;
use super::plan_list::{PlanFromThere, PlanWayBack};
use super::Engine;

/// A checkpoint a rewind undid, and what puts its files back as the turn left them.
pub(super) struct Taken {
    checkpoint: Checkpoint,
    redo: ChangeSummary,
}

/// What the last rewind took away.
pub(super) struct Rewound {
    sessions: Sessions,
    previous: Option<(String, String)>,
    /// Newest first, as they were undone.
    taken: Vec<Taken>,
    plan: PlanWayBack,
    /// Every turn's files can be put back: some turns' could not be kept when undone.
    restorable: bool,
}

/// What the last undo took away.
pub(super) struct Undone {
    pub(super) checkpoint: Checkpoint,
    pub(super) redo: ChangeSummary,
    /// Where the plan's steps stood before the undo.
    pub(super) plan: StepStates,
    /// Whether the turn before counted as reverted before the undo said so.
    pub(super) reverted: Option<bool>,
}

impl Engine {
    /// Forgets the checkpoints (a new or reopened conversation): the turns logged so far have
    /// none that are known.
    pub(super) fn forget_checkpoints(&mut self) {
        self.checkpoints.start_over(self.sessions.turns());
        self.plan_starts.clear();
        self.rewound = None;
        self.undone = None;
    }

    /// What rewinding to just before logged turn `turn` (from 0) would do.
    pub fn rewind_preview(&self, turn: usize) -> Result<RewindPreview, RewindRefused> {
        let logged = self.sessions.log();
        if turn > logged.len() {
            return Err(RewindRefused::NoSuchTurn);
        }
        if turn < self.checkpoints.known_from() {
            return Err(RewindRefused::Unknown);
        }
        let mut files: Vec<String> = Vec::new();
        for change in self.checkpoints.from_turn(turn).flat_map(|c| &c.files) {
            for path in std::iter::once(&change.path).chain(&change.old_path) {
                if !files.contains(path) {
                    files.push(path.clone());
                }
            }
        }
        let asked_ms = logged.get(turn).map(|r| r.shown.asked_ms).filter(|ms| *ms > 0);
        Ok(RewindPreview { turns: logged.len().saturating_sub(turn), files, asked_ms })
    }

    /// Rewinds to just before logged turn `turn`: undoes what that turn and the later ones
    /// did to the files, newest first, then takes those turns out of the conversation. The
    /// files all go back or none do: when one cannot, the ones already put back are redone.
    /// Until the next turn, [`Engine::restore_rewound`] brings everything back.
    pub fn rewind(&mut self, turn: usize) -> Result<RewindReport, RewindRefused> {
        let preview = self.rewind_preview(turn)?;
        let mut taken: Vec<Taken> = Vec::new();
        let mut restorable = true;
        while self.checkpoints.newest_from(turn).is_some() {
            let Some(checkpoint) = self.checkpoints.pop() else { break };
            let theirs = self.also_changed_elsewhere(&checkpoint.changes, Some(checkpoint.turn));
            let safe = if theirs.is_empty() { Ok(()) } else { Err(UndoError::ChangedSince(theirs)) };
            match safe.and_then(|()| self.tree()).and_then(|tree| undo_keeping(tree, &self.dir, &checkpoint.changes)) {
                Ok((_, Some(redo))) => taken.push(Taken { checkpoint, redo }),
                Ok((_, None)) => restorable = false,
                Err(e) => {
                    self.checkpoints.push(checkpoint);
                    self.redo_taken(taken);
                    return Err(RewindRefused::Files(e));
                }
            }
        }
        self.claim_summaries(taken.iter().map(|t| &t.checkpoint.changes));
        let plan = self.rewind_plan(turn);
        let sessions = self.sessions.clone();
        self.sessions.rewind_to(turn);
        let previous = std::mem::replace(&mut self.previous, self.sessions.last_answered().map(|(p, r)| (p.to_string(), r.to_string())));
        self.last_changes = self.checkpoints.last().cloned();
        self.routing.warm = None;
        self.undone = None;
        self.rewound = Some(Rewound { sessions, previous, taken, plan, restorable });
        self.save_quietly();
        Ok(RewindReport { turns: preview.turns, files: preview.files, restorable })
    }

    /// Whether [`Engine::restore_rewound`] has something to bring back.
    pub fn can_restore(&self) -> bool {
        self.rewound.as_ref().is_some_and(|rewound| rewound.restorable)
    }

    /// Brings back what the last rewind took: the turns, and the files as those turns left
    /// them. Refused when a file was changed since the rewind; nothing changes then.
    pub fn restore_rewound(&mut self) -> Result<(), RewindRefused> {
        if !self.can_restore() {
            return Err(RewindRefused::Nothing);
        }
        let Rewound { sessions, previous, taken, plan, restorable } = self.rewound.take().ok_or(RewindRefused::Nothing)?;
        let mut redone: Vec<&Taken> = Vec::new();
        for one in taken.iter().rev() {
            if let Err(e) = self.tree().and_then(|tree| undo(tree, &self.dir, &one.redo)) {
                for back in redone.into_iter().rev() {
                    let _ = self.tree().and_then(|tree| undo(tree, &self.dir, &back.checkpoint.changes));
                }
                self.rewound = Some(Rewound { sessions, previous, taken, plan, restorable });
                return Err(RewindRefused::Files(e));
            }
            redone.push(one);
        }
        self.claim_summaries(taken.iter().map(|t| &t.redo));
        self.restore_plan(plan);
        let count = taken.len();
        for one in taken.into_iter().rev() {
            self.checkpoints.push(one.checkpoint);
        }
        self.restamp(count);
        let name = std::mem::replace(&mut self.sessions, sessions).full_name().cloned();
        if self.sessions.full_name() != name.as_ref() {
            self.sessions.put_name(name);
        }
        self.previous = previous;
        self.last_changes = self.checkpoints.last().cloned();
        self.routing.warm = None;
        self.save_quietly();
        Ok(())
    }

    /// Whether the last undo can be taken back now.
    pub fn can_redo(&self) -> bool {
        self.undone.is_some()
    }

    /// Takes the last undo back: the files go back to how the turn left them, and the note
    /// the undo left for the models goes. Refused when a file was changed since the undo.
    pub fn redo_last(&mut self) -> Result<UndoReport, RewindRefused> {
        let undone = self.undone.take().ok_or(RewindRefused::Nothing)?;
        match self.tree().and_then(|tree| undo(tree, &self.dir, &undone.redo)) {
            Err(e) => {
                self.undone = Some(undone);
                Err(RewindRefused::Files(e))
            }
            Ok(report) => {
                self.claim_summaries([&undone.redo]);
                self.sessions.take_back_undo();
                if let (Some(prior), Some(reverted)) = (&mut self.quality.prior, undone.reverted) {
                    prior.reverted = reverted;
                }
                self.put_plan_back(&undone.plan);
                self.checkpoints.push(undone.checkpoint);
                self.restamp(1);
                self.last_changes = self.checkpoints.last().cloned();
                self.save_quietly();
                Ok(report)
            }
        }
    }

    /// Starts a new conversation from this one's logged turns before `turn` (all of them with
    /// `None`), named `name`; it is saved as a session of its own once it has a turn. This
    /// conversation is saved first and stays as it is, and no file is touched.
    pub fn fork(&mut self, turn: Option<usize>, name: Option<&str>) -> Result<(), RewindRefused> {
        let logged = self.sessions.turns();
        let keep = turn.unwrap_or(logged);
        if keep > logged {
            return Err(RewindRefused::NoSuchTurn);
        }
        let forked = self.sessions.forked(keep);
        self.fork_into(forked, name, self.plan_at(keep))
    }

    /// Starts a new conversation holding the turns the last rewind took out, named `name`, as
    /// [`Engine::fork`] does; this conversation stays rewound, and no file is touched.
    pub fn fork_rewound(&mut self, name: Option<&str>) -> Result<(), RewindRefused> {
        let rewound = self.rewound.as_ref().ok_or(RewindRefused::Nothing)?;
        let forked = rewound.sessions.forked(rewound.sessions.turns());
        let plan = self.plan().map(|mut plan| {
            rewound.plan.redo(&mut plan);
            plan.for_another_conversation()
        });
        let conversation = self.conversation_key();
        self.fork_into(forked, name, PlanFromThere { plan, conversation })
    }

    /// Saves this conversation, then carries on in `forked` as a new session named `name`, with
    /// `plan` beside it. The copy is saved first: when it can't be, this conversation goes on.
    fn fork_into(&mut self, mut forked: Sessions, name: Option<&str>, plan: PlanFromThere) -> Result<(), RewindRefused> {
        let not_saved = |e: std::io::Error| RewindRefused::Save(e.to_string());
        self.save_before_fork().map_err(not_saved)?;
        forked.set_name(name);
        let copy = self.save_copy(&forked).map_err(not_saved)?;
        self.new_session();
        self.sessions = forked;
        self.previous = self.sessions.last_answered().map(|(p, r)| (p.to_string(), r.to_string()));
        self.forget_checkpoints();
        if let Some((at, mode)) = copy {
            self.so_far.saved(Some(&at.key));
            self.sessions.name_saved();
            self.session_file = Some(at.key);
            self.session_rev = Some(at.rev);
            self.saved_mode = mode;
        }
        self.adopt_plan(plan);
        Ok(())
    }

    fn tree(&self) -> Result<&dyn WorkingTree, UndoError> {
        self.working_tree.as_deref().ok_or_else(|| UndoError::Failed("changes are not tracked".into()))
    }

    /// Puts back the files of the checkpoints a failed rewind had already undone, in the order
    /// the turns made them, and keeps them as checkpoints again.
    fn redo_taken(&mut self, taken: Vec<Taken>) {
        let count = taken.len();
        for one in taken.into_iter().rev() {
            let _ = self.tree().and_then(|tree| undo(tree, &self.dir, &one.redo));
            self.checkpoints.push(one.checkpoint);
        }
        self.restamp(count);
    }

    /// The newest `count` checkpoints' files were just written again: their added files get
    /// the stamps they have now, so a later undo still knows them as the turns' (and so does
    /// the last turn's summary, when it is the newest checkpoint).
    fn restamp(&mut self, count: usize) {
        if count == 0 {
            return;
        }
        let Some(now) = self.working_tree.as_ref().and_then(|tree| tree.snapshot(&self.dir)) else { return };
        self.checkpoints.restamp_newest(count, &now.untracked);
        if let (Some(last), Some(newest)) = (&mut self.last_changes, self.checkpoints.last()) {
            if (&last.before, &last.after) == (&newest.before, &newest.after) {
                *last = newest.clone();
            }
        }
    }
}
