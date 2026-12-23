//! Where the plans of conversations are kept: a row each in the session database, named by the
//! conversation's key rather than its session's, so a plan is there before the first save and
//! stays when `/compact` carries the conversation on in a new session. Every change reads, edits
//! and writes in one transaction: the agent's tool, the person and a worker's server are three
//! programs changing one plan.

use std::path::{Path, PathBuf};

use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};

use crate::application::ports::PlanStore;
use crate::domain::work_plan::{Dropped, PlanStep, StepState, StepWorker, WorkPlan};
use crate::infrastructure::session_db;

/// Not part of the database's layout number: an older program ignores the tables. `plan_turns` has
/// the plan as a turn found it, by when that was asked, where it was another than the turn before
/// had found.
pub(super) const TABLE: &str = "
CREATE TABLE IF NOT EXISTS plans (conversation TEXT PRIMARY KEY, body TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS plan_turns (conversation TEXT NOT NULL, asked_ms INTEGER NOT NULL, body TEXT NOT NULL, PRIMARY KEY (conversation, asked_ms));
";

#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
struct WireStep {
    id: u32,
    text: String,
    state: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    note: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    worker: Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    worker_ended: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    text_by_person: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    state_by_person: bool,
}

#[derive(Serialize, Deserialize, Default)]
#[serde(default)]
struct WirePlan {
    title: String,
    number: u32,
    next_id: u32,
    steps: Vec<WireStep>,
    dropped: Vec<(u32, String)>,
    untold: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    telling: Vec<String>,
}

fn render(plan: &WorkPlan) -> std::io::Result<String> {
    let steps = plan.steps.iter().map(|s| WireStep {
        id: s.id,
        text: s.text.clone(),
        state: s.state.word().to_string(),
        note: s.note.clone(),
        worker: s.worker.as_ref().map(|w| w.id.clone()),
        worker_ended: s.worker.as_ref().is_some_and(|w| w.ended),
        text_by_person: s.text_by_person,
        state_by_person: s.state_by_person,
    });
    let wire = WirePlan {
        title: plan.title.clone(),
        number: plan.number,
        next_id: plan.next_id,
        steps: steps.collect(),
        dropped: plan.dropped.iter().map(|d| (d.id, d.text.clone())).collect(),
        untold: plan.untold.clone(),
        telling: plan.telling.clone(),
    };
    serde_json::to_string(&wire).map_err(std::io::Error::other)
}

fn parse(body: &str) -> std::io::Result<WorkPlan> {
    let wire: WirePlan = serde_json::from_str(body).map_err(std::io::Error::other)?;
    let steps = wire.steps.into_iter().map(|s| PlanStep {
        id: s.id,
        text: s.text,
        state: StepState::from_word(&s.state).unwrap_or_default(),
        note: s.note,
        worker: s.worker.map(|id| StepWorker { id, ended: s.worker_ended }),
        text_by_person: s.text_by_person,
        state_by_person: s.state_by_person,
    });
    Ok(WorkPlan {
        title: wire.title,
        steps: steps.collect(),
        number: wire.number,
        next_id: wire.next_id,
        dropped: wire.dropped.into_iter().map(|(id, text)| Dropped { id, text }).collect(),
        untold: wire.untold,
        telling: wire.telling,
    })
}

fn get(conn: &Connection, conversation: &str) -> std::io::Result<Option<WorkPlan>> {
    let body: Option<String> = conn
        .query_row("SELECT body FROM plans WHERE conversation = ?1", params![conversation], |r| r.get(0))
        .optional()
        .map_err(std::io::Error::other)?;
    body.as_deref().map(parse).transpose()
}

fn put(conn: &Connection, conversation: &str, plan: &WorkPlan) -> std::io::Result<()> {
    conn.execute("INSERT OR REPLACE INTO plans (conversation, body) VALUES (?1, ?2)", params![conversation, render(plan)?])
        .map(|_| ())
        .map_err(std::io::Error::other)
}

/// The conversation the session under `key` belongs to: the one it carries on, else its own.
/// `None` when no plan is kept for it.
pub(super) fn conversation_with_plan(conn: &Connection, key: &Path) -> Option<String> {
    let before = session_db::get(conn, key).ok().flatten().and_then(|row| row.saved.sessions.carries_on().map(String::from));
    let conversation = before.or_else(|| key.file_stem().map(|s| s.to_string_lossy().into_owned()))?;
    conn.query_row("SELECT 1 FROM plans WHERE conversation = ?1", params![conversation], |_| Ok(())).optional().ok().flatten()?;
    Some(conversation)
}

/// Deletes the plan of `conversation` unless a session that is still there belongs to it.
pub(super) fn delete_unless_used(conn: &Connection, conversation: &str) -> std::io::Result<()> {
    let own = format!("%{conversation}.json");
    let carried = format!("\"carries_on\":\"{conversation}\"");
    conn.execute(
        "DELETE FROM plans WHERE conversation = ?1
         AND NOT EXISTS (SELECT 1 FROM sessions WHERE key LIKE ?2 OR instr(body, ?3) > 0)",
        params![conversation, own, carried],
    )
    .and_then(|_| {
        conn.execute(
            "DELETE FROM plan_turns WHERE conversation = ?1 AND NOT EXISTS (SELECT 1 FROM plans WHERE conversation = ?1)",
            params![conversation],
        )
    })
    .map(|_| ())
    .map_err(std::io::Error::other)
}

/// How the last turn asked at `until_ms` or before found the plan.
fn found(conn: &Connection, conversation: &str, until_ms: i64) -> std::io::Result<Option<String>> {
    conn.query_row(
        "SELECT body FROM plan_turns WHERE conversation = ?1 AND asked_ms <= ?2 ORDER BY asked_ms DESC LIMIT 1",
        params![conversation, until_ms],
        |r| r.get(0),
    )
    .optional()
    .map_err(std::io::Error::other)
}

fn at(ms: u64) -> i64 {
    i64::try_from(ms).unwrap_or(i64::MAX)
}

/// The plans kept in the session database of one state folder.
#[derive(Debug, Clone)]
pub struct DbPlans {
    state_dir: PathBuf,
}

impl DbPlans {
    pub fn new(state_dir: PathBuf) -> Self {
        Self { state_dir }
    }
}

impl PlanStore for DbPlans {
    fn load(&self, conversation: &str) -> std::io::Result<Option<WorkPlan>> {
        if !self.state_dir.join(session_db::DB_FILE).exists() {
            return Ok(None);
        }
        get(&session_db::open(&self.state_dir)?, conversation)
    }

    fn change(&self, conversation: &str, edit: &mut dyn FnMut(&mut WorkPlan)) -> std::io::Result<WorkPlan> {
        let mut conn = session_db::open(&self.state_dir)?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(std::io::Error::other)?;
        let before = get(&tx, conversation)?;
        let mut plan = before.clone().unwrap_or_default();
        edit(&mut plan);
        if before.as_ref().map_or(plan != WorkPlan::default(), |b| *b != plan) {
            put(&tx, conversation, &plan)?;
            tx.commit().map_err(std::io::Error::other)?;
        }
        Ok(plan)
    }

    fn note_turn(&self, conversation: &str, asked_ms: u64) -> std::io::Result<()> {
        if !self.state_dir.join(session_db::DB_FILE).exists() {
            return Ok(());
        }
        let mut conn = session_db::open(&self.state_dir)?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(std::io::Error::other)?;
        let Some(now) = get(&tx, conversation)? else { return Ok(()) };
        let before = found(&tx, conversation, at(asked_ms))?;
        let body = render(&now)?;
        if before.as_ref() == Some(&body) || (before.is_none() && now.is_empty()) {
            return Ok(());
        }
        tx.execute("INSERT OR REPLACE INTO plan_turns (conversation, asked_ms, body) VALUES (?1, ?2, ?3)", params![conversation, at(asked_ms), body])
            .map_err(std::io::Error::other)?;
        tx.commit().map_err(std::io::Error::other)
    }

    fn at_turn(&self, conversation: &str, asked_ms: u64) -> std::io::Result<Option<WorkPlan>> {
        if !self.state_dir.join(session_db::DB_FILE).exists() {
            return Ok(None);
        }
        found(&session_db::open(&self.state_dir)?, conversation, at(asked_ms))?.as_deref().map(parse).transpose()
    }

    /// A copy that remembers a plan has one too, if an empty one: with it goes what is remembered.
    fn copy_turns(&self, conversation: &str, copy: &str, last_ms: u64) -> std::io::Result<()> {
        let mut conn = session_db::open(&self.state_dir)?;
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate).map_err(std::io::Error::other)?;
        let copied = tx
            .execute(
                "INSERT OR REPLACE INTO plan_turns (conversation, asked_ms, body)
                 SELECT ?2, asked_ms, body FROM plan_turns WHERE conversation = ?1 AND asked_ms <= ?3",
                params![conversation, copy, at(last_ms)],
            )
            .map_err(std::io::Error::other)?;
        if copied > 0 && get(&tx, copy)?.is_none() {
            put(&tx, copy, &WorkPlan::default())?;
        }
        tx.commit().map_err(std::io::Error::other)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::work_plan::{AgentChange, NewStep, PersonChange};
    use crate::infrastructure::library_fixtures::{put as put_session, temp, turn};
    use kael_backend::ProviderId;

    fn add(texts: &[&str]) -> AgentChange {
        AgentChange { add: texts.iter().map(|t| NewStep { text: (*t).into(), ..NewStep::default() }).collect(), ..AgentChange::default() }
    }

    #[test]
    fn a_plan_comes_back_as_it_was_saved() {
        let plans = DbPlans::new(temp("plan-roundtrip"));
        assert_eq!(plans.load("c").unwrap(), None, "nothing is made by looking");
        let kept = plans
            .change("c", &mut |p| {
                p.change_by_agent(&AgentChange { start: Some("Split the parser".into()), ..add(&["one", "two", "three"]) });
                p.change_by_person(&PersonChange::Edit { id: 2, text: "two, by hand".into() }).unwrap();
                p.change_by_person(&PersonChange::Remove(1)).unwrap();
                p.give_to_worker(3, "w1-1");
                p.worker_ended("w1-1", StepState::Doing, Some("waits to be merged"));
            })
            .unwrap();
        assert_eq!(plans.load("c").unwrap(), Some(kept));
        assert_eq!(plans.load("another").unwrap(), None);
    }

    #[test]
    fn two_writers_do_not_lose_each_others_steps() {
        let state = temp("plan-two-writers");
        DbPlans::new(state.clone()).change("c", &mut |p| p.number = 1).unwrap();
        let writers = (0..4).map(|w| {
            let plans = DbPlans::new(state.clone());
            std::thread::spawn(move || {
                for n in 0..10 {
                    plans.change("c", &mut |p| drop(p.change_by_agent(&add(&[&format!("step {w} {n}")])))).unwrap();
                }
            })
        });
        writers.collect::<Vec<_>>().into_iter().for_each(|w| w.join().unwrap());
        assert_eq!(DbPlans::new(state).load("c").unwrap().unwrap().steps.len(), 40);
    }

    #[test]
    fn a_plan_goes_with_the_last_session_of_its_conversation() {
        let state = temp("plan-delete");
        let key = put_session(&state, &state, 1, vec![turn(ProviderId::Claude, "hi", "yo", &[])]);
        let conversation = key.file_stem().unwrap().to_string_lossy().into_owned();
        let plans = DbPlans::new(state.clone());
        plans.change(&conversation, &mut |p| drop(p.change_by_agent(&add(&["one"])))).unwrap();
        plans.note_turn(&conversation, 5).unwrap();
        let mut db = session_db::open(&state).unwrap();
        let mut carried = session_db::get(&db, &key).unwrap().unwrap().saved;
        carried.sessions.carry_on(conversation.clone());
        let later = key.with_file_name("999-1.json");
        session_db::save(&mut db, &later, &carried, None, |_| unreachable!()).unwrap();
        session_db::delete(&mut db, &key).unwrap();
        assert!(plans.load(&conversation).unwrap().is_some(), "the compacted session still works by it");
        session_db::delete(&mut db, &later).unwrap();
        assert_eq!(plans.load(&conversation).unwrap(), None);
        assert_eq!(plans.at_turn(&conversation, 9).unwrap(), None);
    }

    #[test]
    fn each_turn_finds_the_plan_that_was_there() {
        let plans = DbPlans::new(temp("plan-turns"));
        plans.note_turn("c", 1).unwrap();
        plans.change("c", &mut |p| drop(p.change_by_agent(&add(&["one"])))).unwrap();
        plans.note_turn("c", 10).unwrap();
        plans.note_turn("c", 20).unwrap();
        plans.change("c", &mut WorkPlan::end).unwrap();
        plans.note_turn("c", 30).unwrap();
        let steps = |c: &str, ms| plans.at_turn(c, ms).unwrap().map(|p| p.steps.len());
        assert_eq!([1, 9, 10, 25, 30, 99].map(|ms| steps("c", ms)), [None, None, Some(1), Some(1), Some(0), Some(0)]);
        plans.copy_turns("c", "copy", 29).unwrap();
        plans.copy_turns("c", "all", 30).unwrap();
        assert_eq!(plans.load("copy").unwrap(), Some(WorkPlan::default()), "its own is there to be deleted with");
        assert_eq!((steps("copy", 99), steps("all", 99), steps("other", 99)), (Some(1), Some(0), None));
    }
}
