//! Party schedules (NEXT.md, slice 5): `<config>/party-schedules.json` lists tasks the board
//! suggests on a schedule. A due schedule adds one suggested row; nothing runs until the person
//! accepts it. Times are UTC, as for `kael -p --every`.
//!
//! ```json
//! [{ "id": "deps", "dir": "/home/me/app", "every": "0 9 * * 1", "prompt": "Update the dependencies." }]
//! ```

use std::path::{Path, PathBuf};

use kael_session::infrastructure::task_db::{self, NewSuggestion};
use kael_shared::infrastructure::project_folders;
use serde::Deserialize;

use crate::domain::party_event::BoardSchedule;
use crate::domain::schedule::Schedule;

pub const FILE: &str = "party-schedules.json";

#[derive(Debug, Deserialize)]
struct Entry {
    id: String,
    dir: PathBuf,
    every: String,
    prompt: String,
    #[serde(default)]
    title: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PartySchedule {
    pub id: String,
    pub dir: PathBuf,
    pub every: String,
    pub schedule: Schedule,
    pub prompt: String,
    pub title: String,
}

impl PartySchedule {
    pub fn to_board_schedule(&self) -> BoardSchedule {
        BoardSchedule {
            id: self.id.clone(),
            title: self.title.clone(),
            dir: self.dir.display().to_string(),
            every: self.every.clone(),
            prompt: self.prompt.clone(),
        }
    }
}

/// The file's schedules; an entry that does not parse is left out, so one typo stops only it.
pub fn parse(text: &str) -> Vec<PartySchedule> {
    let Ok(entries) = serde_json::from_str::<Vec<serde_json::Value>>(text) else {
        return Vec::new();
    };
    entries
        .into_iter()
        .filter_map(|value| serde_json::from_value::<Entry>(value).ok())
        .filter(|e| !e.id.trim().is_empty() && !e.prompt.trim().is_empty())
        .filter_map(|e| {
            let every = e.every.trim().to_string();
            let schedule = every.parse().ok()?;
            let title = e.title.filter(|t| !t.trim().is_empty()).map_or_else(|| task_db::title_from(&e.prompt), |t| task_db::title_from(&t));
            Some(PartySchedule { id: e.id.trim().to_string(), dir: e.dir, every, schedule, prompt: e.prompt, title })
        })
        .collect()
}

pub fn read(config_dir: &Path) -> Vec<PartySchedule> {
    std::fs::read_to_string(config_dir.join(FILE)).map(|t| parse(&t)).unwrap_or_default()
}

/// The newest slot after `mark` and at most `now` (epoch seconds); `None` when none passed.
/// Many missed slots give one, so a daemon that slept a week suggests the task once.
pub fn latest_slot(schedule: &Schedule, mark: u64, now: u64) -> Option<u64> {
    let latest = match schedule {
        Schedule::Every(d) => {
            let step = d.as_secs().max(1);
            now / step * step
        }
        Schedule::Cron(cron) => {
            let mut t = mark;
            for _ in 0..1_000_000 {
                match cron.next_after(t) {
                    Some(next) if next <= now => t = next,
                    _ => break,
                }
            }
            t
        }
    };
    (latest > mark).then_some(latest)
}

/// A key that is safe as a file name: `<key>.json` holds the task's conversation.
fn key_of(id: &str, slot: u64) -> String {
    let id: String = id.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '-' }).take(40).collect();
    format!("suggest-{id}-{slot}")
}

/// Looks at every schedule once at `now_ms`. A schedule seen for the first time starts from now,
/// so adding one never suggests what is already past. `true` when a row was added.
pub fn tick(state_dir: &Path, schedules: &[PartySchedule], now_ms: u64) -> bool {
    let now = now_ms / 1000;
    let mut added = false;
    for s in schedules {
        let Ok(mark) = task_db::schedule_mark(state_dir, &s.id) else { continue };
        let Some(mark) = mark else {
            let _ = task_db::set_schedule_mark(state_dir, &s.id, now);
            continue;
        };
        let Some(slot) = latest_slot(&s.schedule, mark, now) else { continue };
        if s.dir.is_dir() {
            let suggestion = NewSuggestion {
                key: key_of(&s.id, slot),
                dir: project_folders::real(&s.dir).display().to_string(),
                title: s.title.clone(),
                dedup: format!("schedule:{}:{slot}", s.id),
                source: format!("schedule:{}", s.id),
                prompt: s.prompt.clone(),
                now_ms,
            };
            match task_db::suggest(state_dir, &suggestion) {
                Ok(true) => added = true,
                Ok(false) => {}
                Err(_) => continue,
            }
        }
        let _ = task_db::set_schedule_mark(state_dir, &s.id, slot);
    }
    added
}

#[cfg(test)]
mod tests {
    use super::*;
    use kael_testkit::temp_folder::Dir;
    use std::time::Duration;

    #[test]
    fn a_file_with_one_bad_entry_keeps_the_good_ones() {
        let text = r#"[
            {"id":"deps","dir":"/p","every":"1d","prompt":"Update the dependencies.\nThen run the tests."},
            {"id":"bad","dir":"/p","every":"soon","prompt":"x"},
            {"id":"","dir":"/p","every":"1h","prompt":"x"},
            {"id":"t","dir":"/p","every":"0 9 * * 1","prompt":"x","title":"Monday check"}
        ]"#;
        let all = parse(text);
        assert_eq!(all.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(), ["deps", "t"]);
        assert_eq!(all[0].title, "Update the dependencies.");
        assert_eq!(all[0].schedule, Schedule::Every(Duration::from_secs(86_400)));
        assert_eq!(all[1].title, "Monday check");
        assert!(parse("not json").is_empty());
    }

    #[test]
    fn many_missed_slots_give_the_newest_one() {
        let hourly = Schedule::Every(Duration::from_secs(3600));
        assert_eq!(latest_slot(&hourly, 3600, 3600 * 5 + 10), Some(3600 * 5));
        assert_eq!(latest_slot(&hourly, 3600 * 5, 3600 * 5 + 10), None);
        let cron: Schedule = "0 9 * * *".parse().unwrap();
        let day = 86_400;
        assert_eq!(latest_slot(&cron, 0, 3 * day + 10 * 3600), Some(3 * day + 9 * 3600));
        assert_eq!(latest_slot(&cron, 3 * day + 9 * 3600, 3 * day + 10 * 3600), None);
    }

    #[test]
    fn a_new_schedule_starts_from_now_then_suggests_each_slot_once() {
        let state = Dir::new();
        let project = Dir::new();
        let schedules = vec![PartySchedule {
            id: "deps".into(),
            dir: project.path().to_path_buf(),
            every: "1m".into(),
            schedule: Schedule::Every(Duration::from_secs(60)),
            prompt: "Update the dependencies.".into(),
            title: "Update the dependencies.".into(),
        }];
        assert!(!tick(state.path(), &schedules, 1_000_000), "first sight: nothing in the past");
        assert!(!tick(state.path(), &schedules, 1_010_000), "no slot passed yet");
        assert!(tick(state.path(), &schedules, 1_030_000), "the minute at 1020s passed");
        assert!(!tick(state.path(), &schedules, 1_040_000), "the same slot again");
        let rows = task_db::list(state.path()).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!((rows[0].group.as_str(), rows[0].key.as_str()), ("suggested", "suggest-deps-1020"));
        assert!(!tick(state.path(), &schedules, 1_200_000), "one suggestion waits per schedule");
        task_db::dismiss(state.path(), "suggest-deps-1020").unwrap().unwrap();
        assert!(tick(state.path(), &schedules, 1_300_000), "after a dismissal the next slot comes");
    }

    #[test]
    fn a_schedule_whose_folder_is_gone_suggests_nothing_but_moves_on() {
        let state = Dir::new();
        let schedules = vec![PartySchedule {
            id: "gone".into(),
            dir: PathBuf::from("/nonexistent/kael-party"),
            every: "1m".into(),
            schedule: Schedule::Every(Duration::from_secs(60)),
            prompt: "x".into(),
            title: "x".into(),
        }];
        tick(state.path(), &schedules, 1_000_000);
        assert!(!tick(state.path(), &schedules, 1_100_000));
        assert!(task_db::list(state.path()).unwrap().is_empty());
        assert_eq!(task_db::schedule_mark(state.path(), "gone").unwrap(), Some(1_080));
    }

    #[test]
    fn a_strange_id_still_makes_a_file_safe_key() {
        assert_eq!(key_of("../a b", 5), "suggest----a-b-5");
    }
}
