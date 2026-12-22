//! The saved sessions of every folder, from jev-code's own session store (the list the
//! terminal's `/resume` reads).

use kael_embed as engine;

use crate::application::HistoryPort;
use crate::domain::elsewhere::Place;
use crate::domain::session::{Conversation, SessionMark, SessionRow};
use crate::infrastructure::engine::{context_window, shown_turns};

/// The place a program holding a session is, from what it wrote.
pub fn place_of(surface: &str) -> Place {
    if surface == engine::live::DESKTOP {
        Place::Turnout
    } else {
        Place::Terminal
    }
}

/// jev-code's session store.
pub struct SavedSessions;

/// The rows for `chats`, each with where else it is open now.
fn rows(chats: Vec<engine::SavedChat>) -> Vec<SessionRow> {
    let open: Vec<engine::live::Open> = engine::state_dir()
        .map(|state| engine::live::others(&state, &|o| engine::live::process_alive(o.pid)))
        .unwrap_or_default();
    chats
        .into_iter()
        .map(|c| SessionRow {
            also_open: open
                .iter()
                .find(|o| std::path::Path::new(&o.session) == c.path)
                .map(|o| place_of(&o.surface)),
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

    fn mark(&self, key: &str, mark: SessionMark) -> Result<(), String> {
        let mark = match mark {
            SessionMark::Pin(on) => engine::Mark::Pin(on),
            SessionMark::Archive(on) => engine::Mark::Archive(on),
            SessionMark::Tag(raw) => engine::Mark::Tag(
                engine::clean_tag(&raw)
                    .ok_or("a tag is one word of letters, digits, - _ or ., at most 32 long")?,
            ),
        };
        engine::mark_chat(std::path::Path::new(key), &mark)
    }

    fn rename(&self, key: &str, name: &str) -> Result<(), String> {
        let path = std::path::Path::new(key);
        // The turn running there would save over a session changed under it as a new one.
        let running = engine::state_dir().and_then(|state| {
            engine::live::running_elsewhere(&state, path, &engine::live::marker_alive)
        });
        if let Some(there) = running {
            return Err(format!(
                "A turn is running in it {}. Rename it once that ends.",
                place_of(&there.surface).phrase()
            ));
        }
        engine::rename_chat(path, name)
    }

    fn delete(&self, keys: &[String]) -> Result<usize, String> {
        let keys: Vec<std::path::PathBuf> = keys.iter().map(Into::into).collect();
        engine::delete_chats(&keys)
    }

    fn search(&self, query: &str, limit: usize) -> Vec<SessionRow> {
        rows(engine::search_page(query, None, limit).chats)
    }

    fn archived(&self, limit: usize) -> Vec<SessionRow> {
        rows(engine::archived_page(limit).chats)
    }

    fn turns(&self, key: &str) -> Option<Conversation> {
        let saved = engine::saved_conversation(std::path::Path::new(key))?;
        let context = context_window(saved.turns.iter().rfind(|t| !t.note), saved.context_tokens);
        Some(Conversation {
            title: saved.title,
            folder: saved.project.display().to_string(),
            turns: shown_turns(saved.turns),
            context,
        })
    }

    fn stamp(&self) -> u64 {
        engine::state_dir().map_or(0, |state| stamp_in(&state))
    }
}

/// The newest change time, in ms, of the session index and of each folder the session files
/// are saved in (a save replaces its file, which changes the folder).
fn stamp_in(state: &std::path::Path) -> u64 {
    let ms = |p: &std::path::Path| {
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
        let before = stamp_in(&state);
        std::thread::sleep(std::time::Duration::from_millis(20));
        let _ = std::fs::write(folder.join("new.json"), "{}");
        assert!(stamp_in(&state) > before);
        let _ = std::fs::remove_dir_all(&state);
    }
}
