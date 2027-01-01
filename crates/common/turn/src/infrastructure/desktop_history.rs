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

/// The history entry of the session saved under `key`, if there is one.
pub fn saved_chat(key: &Path) -> Option<SavedChat> {
    session_file::summary(&state()?, key).map(SavedChat::from)
}

/// Put after the person's message in the first turn after Kael was stopped in the middle of one.
pub(super) const STOP_NOTE: &str = "\n\n(kael party: Kael was stopped while it worked on what was sent before this, so a part of that may be done, and a command it started may still run. Look at what is already there before you do any step of it again.";

/// What the person typed of a saved `prompt`.
fn typed(prompt: &str) -> &str {
    prompt.split_once(STOP_NOTE).map_or(prompt, |(typed, _)| typed)
}

/// The turns of the session `engine` holds, oldest first.
pub fn saved_turns(engine: &Engine) -> Vec<SavedTurn> {
    engine
        .sessions
        .log()
        .iter()
        .map(|r| SavedTurn {
            prompt: typed(&r.prompt).into(),
            provider: r.provider,
            model: r.model.clone(),
            reply: r.reply.clone(),
            tools: r.tools.clone(),
            ok: r.ok,
            shown: r.shown.clone(),
            note: r.is_note(),
        })
        .collect()
}

/// The `(prompt, reply)` pairs of the session saved under `key` for `dir`, oldest first, the
/// same filter as [`saved_turns`] but without an [`Engine`]. Empty when there is no such session.
pub fn saved_turns_of(state_dir: &Path, dir: &Path, key: &str) -> Vec<(String, String)> {
    let path = session_file::project_sessions_dir(state_dir, dir).join(format!("{key}.json"));
    session_file::load_path(dir, &path).map_or(Vec::new(), |saved| {
        saved.sessions.log().iter().filter(|r| !r.is_note()).map(|r| (typed(&r.prompt).into(), r.reply.clone())).collect()
    })
}

/// The person names the session `engine` holds (shown in every history list), or with `None`
/// takes the name away so it is named automatically again; saved at once.
pub fn name_session(engine: &mut Engine, name: Option<&str>) {
    engine.sessions.set_name(name);
    let _ = engine.save_name();
}

#[cfg(test)]
mod tests {
    use super::*;
    use kael_session::domain::saved_session::SavedSession;
    use kael_session::domain::session::Sessions;
    use kael_session::domain::turn_record::{TurnRecord, UNDO_NOTE};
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
        let saved = SavedSession { project: project_key(project), saved_ms, sessions, current: None, mode: None };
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

    #[test]
    fn saved_turns_of_reads_a_session_without_an_engine_skips_notes_and_is_empty_when_missing() {
        let state = kael_testkit::temp_folder::Dir::new();
        let project = kael_testkit::temp_folder::Dir::new();
        let turn = |prompt: &str, reply: &str| TurnRecord {
            prompt: prompt.into(),
            provider: ProviderId::Claude,
            model: "claude-sonnet-5-5".into(),
            reply: reply.into(),
            tools: vec![],
            ok: true,
            shown: Default::default(),
        };
        let mut sessions = Sessions::new();
        sessions.record(turn("fix the bug", "done"));
        sessions.record(turn("kept for the models", UNDO_NOTE));
        sessions.record(turn(&format!("again{STOP_NOTE})"), "yes"));
        let saved = SavedSession { project: project_key(project.path()), saved_ms: 1_000, sessions, current: None, mode: None };
        let path = new_session_file(state.path(), project.path(), 1_000);
        let key = save_session(state.path(), &path, &saved, None).unwrap().key;
        let stem = key.file_stem().and_then(|s| s.to_str()).expect("the key has a file stem");
        assert_eq!(
            saved_turns_of(state.path(), project.path(), stem),
            [("fix the bug".to_string(), "done".to_string()), ("again".to_string(), "yes".to_string())]
        );
        assert!(saved_turns_of(state.path(), project.path(), "nope").is_empty());
    }
}
