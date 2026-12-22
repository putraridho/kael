//! The desktop app's chat history: every saved session of every folder (the same session
//! database the terminal's `/resume` and `/sessions` read), and the turns of the one an [`Engine`] has
//! resumed, read a page at a time from the database's summaries.

use std::path::{Path, PathBuf};

use kael_session::infrastructure::session_db::{Cursor, Summary};
use kael_session::application::session_library::marks::{self, Mark};
use kael_session::domain::session_meta::clean_tag;
use kael_session::infrastructure::session_file::{self, DbSessions};
use kael_shared::infrastructure::jsonl_log as log;
use kael_shared::ProviderId;

use crate::application::engine::Engine;

/// One saved session, as the history list shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedChat {
    /// The session file: what [`Engine::resume_from`] takes.
    pub path: PathBuf,
    /// The folder it ran in.
    pub project: PathBuf,
    /// Its name, else what was first asked.
    pub title: String,
    /// When it was last saved (ms since the epoch).
    pub saved_ms: u64,
    /// Logged turns.
    pub turns: usize,
    /// Providers that ran a turn, in the order they first appeared.
    pub providers: Vec<ProviderId>,
    /// Pinned with `/sessions pin`.
    pub pinned: bool,
    /// Tagged with `/sessions tag`, sorted.
    pub tags: Vec<String>,
    /// Archived with `/sessions archive`.
    pub archived: bool,
}

/// One logged turn of a resumed session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedTurn {
    pub prompt: String,
    pub provider: ProviderId,
    pub model: String,
    /// The reply, whole.
    pub reply: String,
    /// Tool summaries, in order.
    pub tools: Vec<String>,
    /// Whether the turn was answered.
    pub ok: bool,
    /// When it was asked, how long it took and its route line; zero and empty when unknown.
    pub shown: kael_session::domain::turn_record::TurnShown,
    /// A note kept for the models (an undo, a rollback from outside), not something asked.
    pub note: bool,
    /// The person stopped it before it finished.
    pub stopped: bool,
}

/// One page of the history and how to ask for the next.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatPage {
    pub chats: Vec<SavedChat>,
    /// Pass back for the next page; `None` at the end.
    pub next: Option<String>,
}

impl From<Summary> for SavedChat {
    fn from(s: Summary) -> Self {
        Self {
            path: s.key,
            project: PathBuf::from(s.project),
            title: s.title,
            saved_ms: s.saved_ms,
            turns: usize::try_from(s.turns).unwrap_or(usize::MAX),
            providers: s.providers.iter().filter_map(|p| p.parse().ok()).collect(),
            pinned: s.pinned,
            tags: s.tags,
            archived: s.archived,
        }
    }
}

fn state() -> Option<PathBuf> {
    log::state_dir()
}

/// A page of the history in the default state folder: the pinned sessions first (on the
/// first page), then up to `limit` others, newest first; archived ones left out. `cursor` is
/// a page's `next`.
pub fn chat_page(cursor: Option<&str>, limit: usize) -> ChatPage {
    state().map_or(ChatPage { chats: Vec::new(), next: None }, |s| chat_page_in(&s, cursor, limit))
}

/// [`chat_page`] for `state_dir`.
pub fn chat_page_in(state_dir: &Path, cursor: Option<&str>, limit: usize) -> ChatPage {
    let after = cursor.and_then(parse_cursor);
    let Ok((pinned, rest)) = session_file::history_page(state_dir, after.as_ref(), limit) else {
        return ChatPage { chats: Vec::new(), next: None };
    };
    let next = (rest.len() == limit).then(|| rest.last().map(|l| format!("{}:{}", l.saved_ms, l.key.display()))).flatten();
    ChatPage { chats: pinned.into_iter().chain(rest).map(SavedChat::from).collect(), next }
}

fn parse_cursor(text: &str) -> Option<Cursor> {
    let (ms, key) = text.split_once(':')?;
    Some(Cursor { saved_ms: ms.parse().ok()?, key: PathBuf::from(key) })
}

/// A page of the sessions whose text (title, prompts, replies, tools) matches every word of
/// `query`, best match first. `cursor` is a page's `next`.
pub fn search_page(query: &str, cursor: Option<&str>, limit: usize) -> ChatPage {
    state().map_or(ChatPage { chats: Vec::new(), next: None }, |s| search_page_in(&s, query, cursor, limit))
}

/// [`search_page`] for `state_dir`.
pub fn search_page_in(state_dir: &Path, query: &str, cursor: Option<&str>, limit: usize) -> ChatPage {
    let offset: usize = cursor.and_then(|c| c.parse().ok()).unwrap_or(0);
    let found = session_file::search_page(state_dir, query, offset, limit).unwrap_or_default();
    let next = (found.len() == limit).then(|| (offset + limit).to_string());
    ChatPage { chats: found.into_iter().map(SavedChat::from).collect(), next }
}

/// The archived sessions in the default state folder, newest first, at most `limit`.
pub fn archived_page(limit: usize) -> ChatPage {
    state().map_or(ChatPage { chats: Vec::new(), next: None }, |s| archived_page_in(&s, limit))
}

/// [`archived_page`] for `state_dir`.
pub fn archived_page_in(state_dir: &Path, limit: usize) -> ChatPage {
    let found = session_file::archived_page(state_dir, limit).unwrap_or_default();
    ChatPage { chats: found.into_iter().map(SavedChat::from).collect(), next: None }
}

/// Pins, archives or tags the session saved under `key` in the default state folder: the same
/// marks `/sessions` sets in the terminal. A tag is checked first (one short word).
pub fn mark_chat(key: &Path, mark: &Mark) -> Result<(), String> {
    let state = state().ok_or("there is no state folder")?;
    mark_chat_in(&state, key, mark)
}

/// [`mark_chat`] for `state_dir`.
pub fn mark_chat_in(state_dir: &Path, key: &Path, mark: &Mark) -> Result<(), String> {
    if session_file::summary(state_dir, key).is_none() {
        return Err("no saved session has that key".into());
    }
    let mark = match mark {
        Mark::Tag(raw) => Mark::Tag(clean_tag(raw).ok_or_else(|| format!("\"{raw}\" is not a tag (one word, at most 32 letters)"))?),
        Mark::Untag(raw) => Mark::Untag(clean_tag(raw).unwrap_or_else(|| raw.clone())),
        other => other.clone(),
    };
    marks::mark(&DbSessions, state_dir, key, &mark).map_err(|e| e.to_string())
}

/// Deletes the sessions saved under `keys` in the default state folder, with their marks: all of
/// them, or none on an error. How many there were.
pub fn delete_chats(keys: &[PathBuf]) -> Result<usize, String> {
    delete_chats_in(&state().ok_or("there is no state folder")?, keys)
}

/// [`delete_chats`] for `state_dir`.
pub fn delete_chats_in(state_dir: &Path, keys: &[PathBuf]) -> Result<usize, String> {
    session_file::delete_many(state_dir, keys).map_err(|e| e.to_string())
}

/// The person names the session saved under `key`, one that no engine here holds. Use
/// [`name_session`] for one an engine holds.
pub fn rename_chat(key: &Path, name: &str) -> Result<(), String> {
    rename_chat_in(&state().ok_or("there is no state folder")?, key, name)
}

/// [`rename_chat`] for `state_dir`.
pub fn rename_chat_in(state_dir: &Path, key: &Path, name: &str) -> Result<(), String> {
    if name.trim().is_empty() {
        return Err("a session needs a name".into());
    }
    match session_file::rename(state_dir, key, name) {
        Ok(true) => Ok(()),
        Ok(false) => Err("no saved session has that key".into()),
        Err(e) => Err(e.to_string()),
    }
}

/// A saved session as a window shows it before any engine holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedConversation {
    pub title: String,
    /// The folder it ran in.
    pub project: PathBuf,
    /// Its turns, oldest first.
    pub turns: Vec<SavedTurn>,
    /// The engine's estimate of the context those turns fill, in tokens.
    pub context_tokens: usize,
}

/// The session saved under `key`, read from the store alone: no engine, no provider asked.
pub fn saved_conversation(key: &Path) -> Option<SavedConversation> {
    let saved = session_file::load_moved(key).ok()?;
    Some(SavedConversation {
        title: saved.sessions.title().unwrap_or_default(),
        project: PathBuf::from(&saved.project),
        turns: saved.sessions.log().iter().map(saved_turn).collect(),
        context_tokens: saved.sessions.context_tokens_estimate(),
    })
}

/// The history entry of the session saved under `key`, if there is one.
pub fn saved_chat(key: &Path) -> Option<SavedChat> {
    session_file::summary(&state()?, key).map(SavedChat::from)
}

/// The turns of the session `engine` holds, oldest first.
pub fn saved_turns(engine: &Engine) -> Vec<SavedTurn> {
    engine.sessions.log().iter().map(saved_turn).collect()
}

/// The turns another kael saved into the session `engine` holds since it last read it,
/// oldest first, now part of it (see [`Engine::follow`]); `None` when nothing changed.
pub fn follow_session(engine: &mut Engine) -> Option<Vec<SavedTurn>> {
    engine.follow().map(|came| came.iter().map(saved_turn).collect())
}

fn saved_turn(r: &kael_session::domain::turn_record::TurnRecord) -> SavedTurn {
    SavedTurn {
        prompt: r.prompt.clone(),
        provider: r.provider,
        model: r.model.clone(),
        reply: r.reply.clone(),
        tools: r.tools.clone(),
        ok: r.ok,
        shown: r.shown.clone(),
        note: r.is_note(),
        stopped: r.reply == kael_session::domain::turn_record::INTERRUPTED_NOTE,
    }
}

/// The person names the session `engine` holds (shown in every history list), or with `None`
/// takes the name away so it is named automatically again; saved at once.
pub fn name_session(engine: &mut Engine, name: Option<&str>) {
    engine.sessions.set_name(name);
    let _ = engine.save_now();
}

#[cfg(test)]
mod tests {
    use super::*;
    use kael_session::domain::saved_session::SavedSession;
    use kael_session::domain::session::Sessions;
    use kael_session::domain::turn_record::TurnRecord;
    use kael_session::infrastructure::session_file::{new_session_file, project_key, save as save_session};

    fn save(state: &Path, project: &Path, prompt: &str, saved_ms: u64) -> PathBuf {
        let mut sessions = Sessions::new();
        sessions.record(TurnRecord {
            prompt: prompt.into(),
            provider: ProviderId::Claude,
            model: "claude-sonnet-5-5".into(),
            reply: "done".into(),
            tools: vec!["Bash git status".into()],
            ok: true,
            shown: Default::default(),
        });
        let saved = SavedSession { project: project_key(project), saved_ms, sessions, current: None };
        let path = new_session_file(state, project, saved_ms);
        save_session(state, &path, &saved, None).unwrap().key
    }

    #[test]
    fn every_folder_s_sessions_are_listed_newest_first_a_page_at_a_time() {
        let state = kael_testkit::temp_folder::Dir::new();
        let (a, b) = (kael_testkit::temp_folder::Dir::new(), kael_testkit::temp_folder::Dir::new());
        save(state.path(), a.path(), "Old question", 1_000);
        let newer = save(state.path(), b.path(), "Fix the flaky test", 2_000_000_000_000);
        save(state.path(), b.path(), "Middle one", 1_000_000_000_000);
        let first = chat_page_in(state.path(), None, 2);
        assert_eq!(first.chats.iter().map(|c| c.title.as_str()).collect::<Vec<_>>(), ["Fix the flaky test", "Middle one"]);
        assert_eq!(first.chats[0].path, newer);
        assert_eq!(first.chats[0].project, PathBuf::from(project_key(b.path())));
        assert_eq!(first.chats[0].providers, vec![ProviderId::Claude]);
        let rest = chat_page_in(state.path(), first.next.as_deref(), 2);
        assert_eq!(rest.chats.iter().map(|c| c.title.as_str()).collect::<Vec<_>>(), ["Old question"]);
        assert_eq!(rest.next, None, "the end");
        let hits = search_page_in(state.path(), "flaky", None, 10);
        assert_eq!(hits.chats.len(), 1);
        assert_eq!(hits.next, None);
    }

    #[test]
    fn a_saved_session_is_read_renamed_and_deleted_without_an_engine() {
        let state = kael_testkit::temp_folder::Dir::new();
        let project = kael_testkit::temp_folder::Dir::new();
        let (key, other) = (save(state.path(), project.path(), "Port the gateway", 1_000), save(state.path(), project.path(), "Keep me", 2_000));
        let read = saved_conversation(&key).unwrap();
        assert_eq!((read.title.as_str(), read.turns.len()), ("Port the gateway", 1));
        assert_eq!((read.turns[0].prompt.as_str(), read.turns[0].reply.as_str()), ("Port the gateway", "done"));
        assert_eq!(read.project, PathBuf::from(project_key(project.path())));
        assert!(read.context_tokens > 0);

        rename_chat_in(state.path(), &key, "Gateway move").unwrap();
        let chats = chat_page_in(state.path(), None, 10).chats;
        assert_eq!(chats.iter().map(|c| c.title.as_str()).collect::<Vec<_>>(), ["Keep me", "Gateway move"], "a rename moves nothing in the list");
        assert!(rename_chat_in(state.path(), &key, "  ").is_err());
        assert!(rename_chat_in(state.path(), Path::new("/nope.json"), "x").is_err());

        assert_eq!(delete_chats_in(state.path(), &[key.clone(), PathBuf::from("/nope.json")]), Ok(1));
        assert!(saved_conversation(&key).is_none());
        assert_eq!(chat_page_in(state.path(), None, 10).chats[0].path, other);
    }

    #[test]
    fn marks_pin_tag_and_archive_a_session_in_the_shared_store() {
        let state = kael_testkit::temp_folder::Dir::new();
        let project = kael_testkit::temp_folder::Dir::new();
        let key = save(state.path(), project.path(), "Port the gateway", 1_000);
        mark_chat_in(state.path(), &key, &Mark::Pin(true)).unwrap();
        mark_chat_in(state.path(), &key, &Mark::Tag("#Gateway".into())).unwrap();
        let chat = chat_page_in(state.path(), None, 10).chats.remove(0);
        assert!(chat.pinned);
        assert_eq!(chat.tags, ["gateway"]);
        assert!(mark_chat_in(state.path(), &key, &Mark::Tag("two words".into())).is_err());
        assert!(mark_chat_in(state.path(), Path::new("/nope.json"), &Mark::Pin(true)).is_err());
        mark_chat_in(state.path(), &key, &Mark::Archive(true)).unwrap();
        assert!(chat_page_in(state.path(), None, 10).chats.is_empty(), "archived ones leave the list");
        let shelved = archived_page_in(state.path(), 10).chats;
        assert_eq!(shelved.len(), 1);
        assert!(shelved[0].archived);
        mark_chat_in(state.path(), &key, &Mark::Archive(false)).unwrap();
        mark_chat_in(state.path(), &key, &Mark::Untag("gateway".into())).unwrap();
        assert!(chat_page_in(state.path(), None, 10).chats[0].tags.is_empty());
    }
}
