//! A copy of a saved conversation to go on in, made in the store alone: whatever holds or runs
//! the conversation goes on with it. [`Engine::fork`] does the same for the one an engine holds.
//!
//! [`Engine::fork`]: crate::application::engine::Engine::fork

use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use kael_session::application::ports::PlanStore;
use kael_session::domain::forking::fork_name;
use kael_session::domain::saved_session::SavedSession;
use kael_session::domain::session::Sessions;
use kael_session::domain::turn_record::TurnRecord;
use kael_session::domain::work_plan::WorkPlan;
use kael_session::infrastructure::session_file;

use super::desktop_history::{saved_chat_in, SavedChat};

/// How far a copy goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ForkEnd {
    /// Up to the first turn asked then or later, in ms since the epoch; to the last with `None`.
    pub until_ms: Option<u64>,
    /// A model works on a turn that isn't saved yet: the plan may have changed in it.
    pub one_runs: bool,
}

/// Copies the session saved under `key` in the default state folder up to `end`. Returned: the
/// copy, a session of its own.
pub fn fork_chat(key: &Path, end: ForkEnd) -> Result<SavedChat, String> {
    let state = kael_shared::infrastructure::jsonl_log::state_dir().ok_or("there is no state folder")?;
    fork_chat_in(&state, key, end)
}

/// [`fork_chat`] for `state_dir`.
pub fn fork_chat_in(state_dir: &Path, key: &Path, end: ForkEnd) -> Result<SavedChat, String> {
    let from = session_file::load_moved(key).map_err(|e| e.to_string())?;
    let keep = turns_before(&from.sessions, end.until_ms);
    if keep == 0 {
        return Err("no turn of it is saved up to there".into());
    }
    let project = PathBuf::from(&from.project);
    let title = from.sessions.title().unwrap_or_default();
    let mut taken: Vec<String> = session_file::list_sessions(state_dir, &project, 0, None).into_iter().map(|e| e.title).collect();
    taken.push(title.clone());
    let mut sessions = from.sessions.forked(keep);
    sessions.set_name(Some(&fork_name(&title, &taken)));
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX));
    let copy = SavedSession { project: from.project.clone(), saved_ms: now, sessions, current: None, mode: from.mode };
    let at = session_file::save(state_dir, &session_file::new_session_file(state_dir, &project, now), &copy, None).map_err(|e| e.to_string())?;
    if let Some(plans) = super::plan_tool::saved_plans(state_dir) {
        let (from_key, copy_key) = (conversation(&from.sessions, key), conversation(&copy.sessions, &at.key));
        if let Some(plan) = plan_there(&plans, &from_key, from.sessions.log().get(keep..).unwrap_or_default(), end.one_runs) {
            let _ = plans.change(&copy_key, &mut |new| new.clone_from(&plan));
        }
        let last_ms = copy.sessions.log().iter().map(|r| r.shown.asked_ms).max().unwrap_or(0);
        let _ = plans.copy_turns(&from_key, &copy_key, last_ms);
    }
    saved_chat_in(state_dir, &at.key).ok_or_else(|| "the copy was not saved".into())
}

fn turns_before(sessions: &Sessions, until_ms: Option<u64>) -> usize {
    let after = |until: u64| sessions.log().iter().position(|r| r.shown.asked_ms >= until);
    until_ms.and_then(after).unwrap_or(sessions.turns())
}

/// The conversation of the session saved under `key`: another's when it carries that on.
fn conversation(sessions: &Sessions, key: &Path) -> String {
    let own = || key.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    sessions.carries_on().map_or_else(own, str::to_string)
}

/// The plan a copy begins with: as the first of the turns it leaves out found it (`left_out`, or
/// one that runs and isn't saved yet), or as it is now. That of a turn from before this was
/// remembered is not known: the copy gets none then.
fn plan_there(plans: &dyn PlanStore, conversation: &str, left_out: &[TurnRecord], one_runs: bool) -> Option<WorkPlan> {
    let plan = match left_out.iter().find(|r| !r.is_note()).map(|r| r.shown.asked_ms) {
        Some(0) => None,
        Some(asked_ms) => plans.at_turn(conversation, asked_ms).ok()?,
        None if one_runs => plans.at_turn(conversation, u64::MAX).ok()?,
        None => plans.load(conversation).ok()?,
    };
    plan.filter(|p| !p.is_empty()).map(WorkPlan::for_another_conversation)
}

#[cfg(test)]
#[path = "chat_fork_tests.rs"]
mod tests;
