//! The desktop app's chat history: every saved session of every folder (the same session
//! database the terminal's `/resume` and `/sessions` read), and the turns of the one an [`Engine`] has
//! resumed, read a page at a time from the database's summaries.

use std::path::{Path, PathBuf};

use kael_backend::Mode;
use kael_session::infrastructure::session_db::{Cursor, Summary};
use kael_session::application::session_library::marks::{self, Mark};
use kael_session::domain::session_meta::clean_tag;
use kael_session::domain::work_plan::WorkPlan;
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
    /// The reply, whole; of one that was stopped or moved on, what had been written until then.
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
    /// The person changed a setting while it ran, and it went on in the next one.
    pub moved: bool,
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

/// The words of a search, to mark them in a text by the rule [`search_page`] finds them by, and
/// where they were said.
pub use kael_session::domain::said::{Said, Sought};

/// Where in each of the sessions `keys` the words of `query` were said, in the order of `keys`:
/// the turn that holds most of them, and the words around them there. `None` for one where only
/// the title answers. Reads each of them whole, so it isn't for the window's own thread.
pub fn said_in(keys: &[PathBuf], query: &str) -> Vec<Option<Said>> {
    state().map_or_else(|| vec![None; keys.len()], |s| said_in_state(&s, keys, query))
}

/// [`said_in`] for `state_dir`.
pub fn said_in_state(state_dir: &Path, keys: &[PathBuf], query: &str) -> Vec<Option<Said>> {
    session_file::said_in(state_dir, keys, query).unwrap_or_else(|_| vec![None; keys.len()])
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
    mark_chats_in(state_dir, &[key.to_path_buf()], mark)
}

/// [`mark_chat`] for several sessions, in one go: all of them, or none on an error. One that is
/// no longer saved is passed over, unless none of them is.
pub fn mark_chats(keys: &[PathBuf], mark: &Mark) -> Result<(), String> {
    mark_chats_in(&state().ok_or("there is no state folder")?, keys, mark)
}

/// [`mark_chats`] for `state_dir`.
pub fn mark_chats_in(state_dir: &Path, keys: &[PathBuf], mark: &Mark) -> Result<(), String> {
    let mark = match mark {
        Mark::Tag(raw) => Mark::Tag(clean_tag(raw).ok_or_else(|| format!("\"{raw}\" is not a tag (one word, at most 32 letters)"))?),
        Mark::Untag(raw) => Mark::Untag(clean_tag(raw).unwrap_or_else(|| raw.clone())),
        other => other.clone(),
    };
    let saved: Vec<PathBuf> = keys.iter().filter(|key| session_file::summary(state_dir, key).is_some()).cloned().collect();
    if saved.is_empty() {
        return Err("no saved session has that key".into());
    }
    marks::mark_all(&DbSessions, state_dir, &saved, &mark).map_err(|e| e.to_string())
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

/// Keeps `mode` as the one the session saved under `key` was left in, for a window whose engine
/// for it is still starting. Whether it was kept.
pub fn leave_chat_in(key: &Path, mode: Mode) -> bool {
    state().is_some_and(|s| session_file::leave_in(&s, key, mode).unwrap_or(false))
}

/// The mode the session saved under `key` was left in: the one picked for it last, in whichever
/// program has it open. `None` for one saved before that was kept.
pub fn chat_left_in(key: &Path) -> Option<Mode> {
    session_file::left_in(key)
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
    /// The mode it was left in; `None` for one saved before that was kept.
    pub mode: Option<Mode>,
}

/// The session saved under `key`, read from the store alone: no engine, no provider asked.
pub fn saved_conversation(key: &Path) -> Option<SavedConversation> {
    let saved = session_file::load_moved(key).ok()?;
    Some(SavedConversation {
        title: saved.sessions.title().unwrap_or_default(),
        project: PathBuf::from(&saved.project),
        turns: saved.sessions.log().iter().map(saved_turn).collect(),
        context_tokens: saved.sessions.context_tokens_estimate(),
        mode: saved.mode,
    })
}

/// How far back [`newest_turns`] reads: the shared store's own reach.
pub use kael_session::infrastructure::saved_session_wire::Reach;

/// The end of a saved session, for showing a long one at once.
#[derive(Debug)]
pub struct NewestTurns {
    /// The session with only its newest turns, and the estimate of the context those fill.
    pub conversation: SavedConversation,
    /// How many turns its log had when it was read, notes among them.
    pub logged: usize,
    /// When its first turn was asked, in ms since the epoch; 0 when unknown.
    pub started_ms: u64,
    /// The turns before those, still to be read; `None` when `conversation` has them all.
    pub older: Option<OlderTurns>,
    /// The plan beside the conversation, when it has one with a step.
    pub plan: Option<WorkPlan>,
}

/// The older turns of a saved session, as they were when its newest ones were read.
pub struct OlderTurns {
    body: String,
    part: std::ops::Range<usize>,
}

impl std::fmt::Debug for OlderTurns {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "OlderTurns({} bytes)", self.part.len())
    }
}

impl OlderTurns {
    /// Reads them, oldest first, with the estimate of the context they fill.
    pub fn read(self) -> (Vec<SavedTurn>, usize) {
        let log = kael_session::infrastructure::saved_session_wire::older(&self.body, self.part);
        drop(self.body);
        let tokens = kael_session::domain::session::tokens_estimate(&log);
        (log.into_iter().map(owned_turn).collect(), tokens)
    }
}

/// The newest turns of the session saved under `key`, as far back as `reach` says, read from
/// the store alone. How long it takes goes by what is read, not by how long the session is.
pub fn newest_turns(key: &Path, reach: Reach) -> Option<NewestTurns> {
    let text = session_file::load_text(key).ok()?;
    let read = kael_session::infrastructure::saved_session_wire::newest(&text.body, reach).ok()?;
    let logged = match read.older {
        Some(_) => usize::try_from(text.turns).unwrap_or(usize::MAX),
        None => read.saved.sessions.turns(),
    };
    let saved = read.saved;
    let conversation = saved.sessions.carries_on().or_else(|| key.file_stem()?.to_str());
    let plan = conversation.and_then(|c| super::plan_tool::saved_plan(&state()?, c));
    Some(NewestTurns {
        plan,
        conversation: SavedConversation {
            title: if read.older.is_some() { text.title } else { saved.sessions.title().unwrap_or_default() },
            project: PathBuf::from(&saved.project),
            turns: saved.sessions.log().iter().map(saved_turn).collect(),
            context_tokens: saved.sessions.context_tokens_estimate(),
            mode: saved.mode,
        },
        logged,
        started_ms: read.started_ms,
        older: read.older.map(|part| OlderTurns { body: text.body, part }),
    })
}

/// The history entry of the session saved under `key`, if there is one.
pub fn saved_chat(key: &Path) -> Option<SavedChat> {
    saved_chat_in(&state()?, key)
}

/// [`saved_chat`] for `state_dir`.
pub fn saved_chat_in(state_dir: &Path, key: &Path) -> Option<SavedChat> {
    session_file::summary(state_dir, key).map(SavedChat::from)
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

/// The turns of the session `engine` holds from the `from`th logged one on, oldest first.
pub fn saved_turns_from(engine: &Engine, from: usize) -> Vec<SavedTurn> {
    engine.sessions.log().iter().skip(from).map(saved_turn).collect()
}

fn saved_turn(r: &kael_session::domain::turn_record::TurnRecord) -> SavedTurn {
    owned_turn(r.clone())
}

fn owned_turn(r: kael_session::domain::turn_record::TurnRecord) -> SavedTurn {
    let written = r.written().map(str::to_owned);
    SavedTurn {
        note: r.is_note(),
        moved: r.moved().is_some(),
        stopped: r.stopped().is_some(),
        prompt: r.prompt,
        provider: r.provider,
        model: r.model,
        reply: written.unwrap_or(r.reply),
        tools: r.tools,
        ok: r.ok,
        shown: r.shown,
    }
}

/// The `(prompt, reply)` pairs of the session saved under `key` for `dir`, oldest first, the
/// same filter as [`saved_turns`] but without an [`Engine`]. Empty when there is no such session.
pub fn saved_turns_of(state_dir: &Path, dir: &Path, key: &str) -> Vec<(String, String)> {
    let path = session_file::project_sessions_dir(state_dir, dir).join(format!("{key}.json"));
    session_file::load_path(dir, &path).map_or(Vec::new(), |saved| {
        saved.sessions.log().iter().filter(|r| !r.is_note()).map(|r| (r.prompt.clone(), r.reply.clone())).collect()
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
    fn a_stopped_turn_gives_what_was_written_without_the_note_for_the_models() {
        let mut sessions = Sessions::new();
        sessions.record_interrupted("explain it", ProviderId::Claude, "m", "It starts with", vec![], Default::default());
        let turn = saved_turn(sessions.log().last().unwrap());
        assert_eq!((turn.stopped, turn.moved, turn.ok, turn.reply.as_str()), (true, false, false, "It starts with"));
        let moved = TurnRecord { reply: format!("It starts with\n{}", kael_session::domain::turn_record::MOVED_NOTE), ..sessions.log()[0].clone() };
        let turn = saved_turn(&moved);
        assert_eq!((turn.stopped, turn.moved, turn.reply.as_str()), (false, true, "It starts with"));
    }

    #[test]
    fn a_search_says_where_the_words_were_said_and_leaves_archived_sessions_out() {
        let state = kael_testkit::temp_folder::Dir::new();
        let project = kael_testkit::temp_folder::Dir::new();
        let (here, away) = (save(state.path(), project.path(), "Why is the lexer slow", 1_000), save(state.path(), project.path(), "The lexer again", 2_000));
        mark_chats_in(state.path(), std::slice::from_ref(&away), &Mark::Archive(true)).unwrap();
        let listed = search_page_in(state.path(), "lex", None, 10).chats;
        assert_eq!(listed.iter().map(|c| &c.path).collect::<Vec<_>>(), [&here]);
        let said = said_in_state(state.path(), &[here, PathBuf::from("/gone")], "lex slow");
        assert_eq!(said.len(), 2);
        assert_eq!(said[0].as_ref().map(|s| (s.text.as_str(), s.marks.len(), s.from_end)), Some(("\u{2026}is the lexer slow", 2, 1)));
        assert_eq!(said[1], None);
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
    fn a_long_session_is_read_from_its_end_and_the_rest_after() {
        let state = kael_testkit::temp_folder::Dir::new();
        let project = kael_testkit::temp_folder::Dir::new();
        let mut sessions = Sessions::new();
        for i in 0..9_u64 {
            let mut turn = TurnRecord { prompt: format!("question {i}"), provider: ProviderId::Claude, model: "m".into(), reply: format!("answer {i}"), tools: vec![], ok: true, shown: Default::default() };
            turn.shown.asked_ms = 100 + i;
            sessions.record(turn);
        }
        let saved = SavedSession { project: project_key(project.path()), saved_ms: 2_000, sessions, current: None, mode: None };
        let key = save_session(state.path(), &new_session_file(state.path(), project.path(), 2_000), &saved, None).unwrap().key;
        let whole = saved_conversation(&key).unwrap();

        let read = newest_turns(&key, Reach { turns: 4, bytes: usize::MAX, back_to: None, before: 0 }).unwrap();
        assert_eq!((read.logged, read.started_ms), (9, 100));
        assert_eq!((read.conversation.title.as_str(), read.conversation.turns.as_slice()), ("question 0", &whole.turns[5..]));
        let (older, tokens) = read.older.unwrap().read();
        assert_eq!(older, whole.turns[..5]);
        assert!(tokens + read.conversation.context_tokens <= whole.context_tokens);

        let all = newest_turns(&key, Reach { turns: 40, bytes: usize::MAX, back_to: None, before: 0 }).unwrap();
        assert!(all.older.is_none());
        assert_eq!((all.logged, all.conversation), (9, whole));
        assert!(newest_turns(Path::new("/nope.json"), Reach { turns: 4, bytes: 1, back_to: None, before: 0 }).is_none());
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
    fn many_sessions_are_marked_in_one_go_and_a_deleted_one_is_passed_over() {
        let state = kael_testkit::temp_folder::Dir::new();
        let project = kael_testkit::temp_folder::Dir::new();
        let mut keys: Vec<PathBuf> = (1..=3).map(|i| save(state.path(), project.path(), &format!("chat {i}"), i * 1_000)).collect();
        mark_chat_in(state.path(), &keys[0], &Mark::Pin(true)).unwrap();
        keys.push(PathBuf::from("/nope.json"));
        mark_chats_in(state.path(), &keys, &Mark::Archive(true)).unwrap();
        let shelved = archived_page_in(state.path(), 10).chats;
        assert_eq!(shelved.len(), 3);
        assert_eq!(shelved.iter().filter(|c| c.pinned).count(), 1, "another mark stays");
        mark_chats_in(state.path(), &keys[1..], &Mark::Archive(false)).unwrap();
        assert_eq!(chat_page_in(state.path(), None, 10).chats.len(), 2);
        assert!(mark_chats_in(state.path(), &keys[3..], &Mark::Archive(true)).is_err());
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
        sessions.record(turn("again", "yes"));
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
