//! The saved sessions of every folder, from jev-code's own session store (the list the
//! terminal's `/resume` reads).

use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};

use kael_embed as engine;
/// The words of a search, to mark them in a text by the rule the store finds them by.
pub use kael_embed::Sought;

use crate::application::{BackTo, ForkEnd, HistoryPort, OlderRead, Opened};
use crate::domain::elsewhere::Place;
use crate::domain::session::{Conversation, SessionMark, SessionRow, Spent};
use crate::domain::palette::find::{Hit, Said};
use crate::domain::turns::{Older, Turns};
use crate::infrastructure::engine::{context_window, shown_turns};

/// The place a program holding a session is, from what it wrote.
pub fn place_of(surface: &str) -> Place {
    if surface == engine::live::DESKTOP {
        Place::Turnout
    } else {
        Place::Terminal
    }
}

/// How many of a session's turns are read at once when it opens, enough for a tall window even
/// when each is a line or two;
const NEWEST_TURNS: usize = 40;

/// fewer when they take this many bytes as saved, a few windows of text.
const NEWEST_BYTES: usize = 192 * 1024;

/// How many turns are read before the one a chat opens at, to fill the view over it.
const OVER: usize = 6;

/// jev-code's session store.
pub struct SavedSessions;

/// What the other programs hold and run now, each as its session and the program's own name.
#[derive(Default, PartialEq, Eq, Hash)]
struct Others {
    open: Vec<(String, String)>,
    running: Vec<(String, String)>,
}

impl Others {
    fn now(state: &Path) -> Self {
        let mut open: Vec<_> = engine::live::others(state, &engine::live::open_alive)
            .into_iter()
            .map(|o| (o.session, o.surface))
            .collect();
        open.sort_unstable();
        let mut running: Vec<_> = engine::live::others_running(state, &engine::live::marker_alive)
            .into_iter()
            .map(|m| (m.session, m.surface))
            .collect();
        running.sort_unstable();
        Self { open, running }
    }

    fn place(list: &[(String, String)], key: &Path) -> Option<Place> {
        let (_, surface) = list.iter().find(|(session, _)| Path::new(session) == key)?;
        Some(place_of(surface))
    }
}

/// Refuses when another program runs a turn in one of `keys`: it saves the session again when
/// the turn ends, over whatever was done to it meanwhile. `then` says what to do about it.
fn nothing_runs_there(keys: &[PathBuf], then: &str) -> Result<(), String> {
    let Some(state) = engine::state_dir() else {
        return Ok(());
    };
    let there = |key: &PathBuf| {
        engine::live::running_elsewhere(&state, key, &engine::live::marker_alive)
    };
    match keys.iter().find_map(there) {
        Some(marker) => {
            let place = place_of(&marker.surface).phrase();
            Err(match keys.len() {
                1 => format!("it is running {place}. {then} once that ends"),
                _ => format!("one of them is running {place}. {then} once that ends"),
            })
        }
        None => Ok(()),
    }
}

/// The rows for `chats`, each with where else it is open or runs now.
fn rows(chats: Vec<engine::SavedChat>) -> Vec<SessionRow> {
    let others = engine::state_dir().map(|s| Others::now(&s)).unwrap_or_default();
    chats
        .into_iter()
        .map(|c| SessionRow {
            // The terminal may say only that it runs a turn.
            also_open: Others::place(&others.open, &c.path)
                .or_else(|| Others::place(&others.running, &c.path)),
            runs_in: Others::place(&others.running, &c.path),
            key: c.path.display().to_string(),
            title: c.title,
            folder: c.project.display().to_string(),
            saved_ms: c.saved_ms,
            turns: c.turns,
            pinned: c.pinned,
            tags: c.tags,
        })
        .collect()
}

impl HistoryPort for SavedSessions {
    fn sessions(&self, limit: usize) -> Vec<SessionRow> {
        rows(engine::chat_page(None, limit).chats)
    }

    fn mark(&self, keys: &[String], mark: SessionMark) -> Result<(), String> {
        let keys: Vec<PathBuf> = keys.iter().map(Into::into).collect();
        if mark == SessionMark::Archive(true) {
            nothing_runs_there(&keys, "Archive it")?;
        }
        let mark = match mark {
            SessionMark::Pin(on) => engine::Mark::Pin(on),
            SessionMark::Archive(on) => engine::Mark::Archive(on),
            SessionMark::Tag(raw) => engine::Mark::Tag(
                engine::clean_tag(&raw)
                    .ok_or("a tag is one word of letters, digits, - _ or ., at most 32 long")?,
            ),
        };
        engine::mark_chats(&keys, &mark)
    }

    fn restore(&self, key: &str) -> Result<bool, String> {
        let path = PathBuf::from(key);
        if !engine::saved_chat(&path).is_some_and(|c| c.archived) {
            return Ok(false);
        }
        engine::mark_chats(&[path], &engine::Mark::Archive(false)).map(|()| true)
    }

    fn rename(&self, key: &str, name: &str) -> Result<(), String> {
        let path = PathBuf::from(key);
        nothing_runs_there(std::slice::from_ref(&path), "Rename it")?;
        engine::rename_chat(&path, name)
    }

    fn fork(&self, key: &str, end: ForkEnd) -> Result<String, String> {
        let end = engine::ForkEnd { until_ms: end.until_ms, one_runs: end.one_runs };
        engine::fork_chat(Path::new(key), end).map(|copy| copy.path.display().to_string())
    }

    fn deleted(&self, key: &str) -> bool {
        let gone = || engine::saved_chat(Path::new(key)).is_none();
        // One that can't be read looks the same, but then the others can't be either.
        gone() && !engine::chat_page(None, 1).chats.is_empty() && gone()
    }

    fn delete(&self, keys: &[String]) -> Result<usize, String> {
        let keys: Vec<PathBuf> = keys.iter().map(Into::into).collect();
        nothing_runs_there(&keys, "Delete it")?;
        engine::delete_chats(&keys)
    }

    fn search(&self, query: &str, limit: usize) -> Vec<Hit> {
        let found = engine::search_page(query, None, limit).chats;
        let keys: Vec<PathBuf> = found.iter().map(|c| c.path.clone()).collect();
        let said = engine::said_in(&keys, query);
        let hit = |(row, said): (SessionRow, Option<engine::Said>)| Hit {
            row,
            said: said.map(|s| Said {
                text: s.text,
                marks: s.marks,
                asked_ms: s.asked_ms,
                from_end: s.from_end,
            }),
        };
        rows(found).into_iter().zip(said).map(hit).collect()
    }

    fn archived(&self, limit: usize) -> Vec<SessionRow> {
        rows(engine::archived_page(limit).chats)
    }

    fn open(&self, key: &str, back_to: Option<BackTo>) -> Option<Opened> {
        let mut reach = engine::Reach {
            turns: NEWEST_TURNS,
            bytes: NEWEST_BYTES,
            back_to: None,
            before: OVER,
        };
        match back_to {
            Some(BackTo::Asked(ms)) => reach.back_to = Some(ms),
            Some(BackTo::Last(turns)) => {
                (reach.turns, reach.bytes) = ((turns + OVER).max(NEWEST_TURNS), usize::MAX);
            }
            None => {}
        }
        let read = engine::newest_turns(Path::new(key), reach)?;
        let saved = read.conversation;
        // The estimate counts the older turns too, once they are read.
        let last = saved.turns.iter().rfind(|t| !t.note).cloned();
        let tokens = saved.context_tokens;
        let before = read.logged.saturating_sub(saved.turns.len());
        let newest = shown_turns(saved.turns);
        let (turns, context) = match &read.older {
            Some(_) => (Turns::newest(before, newest), None),
            None => (newest.into(), context_window(last.as_ref(), tokens)),
        };
        Some(Opened {
            conversation: Conversation {
                title: saved.title,
                folder: saved.project.display().to_string(),
                turns,
                started_ms: read.started_ms,
                context,
                logged: read.logged,
                mode: saved.mode.map(super::prefs::window_mode),
                plan: read.plan.map(|p| super::plan::shown(&p, None)).unwrap_or_default(),
            },
            older: read.older.map(|older| {
                Box::new(move || {
                    let (turns, before) = older.read();
                    let turns = shown_turns(turns);
                    OlderRead {
                        spent: Spent::of_saved(&turns),
                        turns: Older::new(turns),
                        context: context_window(last.as_ref(), tokens + before),
                    }
                }) as Box<dyn FnOnce() -> OlderRead + Send>
            }),
        })
    }

    fn stamp(&self) -> u64 {
        engine::state_dir().map_or(0, |state| {
            let mut all = std::collections::hash_map::DefaultHasher::new();
            (changed_ms(&state), Others::now(&state)).hash(&mut all);
            all.finish()
        })
    }
}

/// The newest change time, in ms, of the session index and of each folder the session files
/// are saved in (a save replaces its file, which changes the folder).
pub(crate) fn changed_ms(state: &Path) -> u64 {
    let ms = |p: &Path| {
        std::fs::metadata(p)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
    };
    let sessions = state.join("sessions");
    let folders = std::fs::read_dir(&sessions)
        .map(|entries| entries.flatten().map(|e| ms(&e.path())).max().unwrap_or(0))
        .unwrap_or(0);
    [
        ms(&sessions),
        folders,
        ms(&state.join("sessions.db")),
        ms(&state.join("sessions.db-wal")),
    ]
    .into_iter()
    .max()
    .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_saved_in_a_folder_changes_the_stamp() {
        let state = std::env::temp_dir().join(format!("turnout-stamp-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&state);
        let folder = state.join("sessions").join("abc");
        let _ = std::fs::create_dir_all(&folder);
        let before = changed_ms(&state);
        std::thread::sleep(std::time::Duration::from_millis(20));
        let _ = std::fs::write(folder.join("new.json"), "{}");
        assert!(changed_ms(&state) > before);
        let _ = std::fs::remove_dir_all(&state);
    }
}
