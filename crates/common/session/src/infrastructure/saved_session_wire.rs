//! JSON representation of saved sessions.

use std::borrow::Cow;
use std::collections::BTreeMap;

use serde::Serialize;
use serde_json::Value;

use crate::domain::catch_up::truncate_chars;
use crate::domain::saved_session::{SavedSession, SAVED_REPLY_CHARS};
use crate::domain::files_seen::{FilesSeen, Kept};
use crate::domain::own_chat::OwnChat;
use crate::domain::session::Sessions;
use crate::domain::session_name::NameSource;
use crate::domain::turn_record::{ShownEdit, ShownStep, TurnRecord, TurnShown};
use kael_shared::ProviderId;

/// One turn as saved. Fields in name order: the order the format has always had (it was
/// written through a sorted JSON map), so the bytes stay the same.
/// The fields added later are left out when unknown, so an old session saves as it was.
#[derive(Serialize)]
struct TurnWire<'a> {
    #[serde(skip_serializing_if = "is_zero")]
    asked_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    files: Option<FilesWire<'a>>,
    model: &'a str,
    ok: bool,
    prompt: &'a str,
    provider: &'a str,
    reply: Cow<'a, str>,
    #[serde(skip_serializing_if = "str::is_empty")]
    route: &'a str,
    #[serde(skip_serializing_if = "<[_]>::is_empty")]
    steps: Vec<StepWire<'a>>,
    #[serde(skip_serializing_if = "str::is_empty")]
    thinking: &'a str,
    #[serde(skip_serializing_if = "is_zero")]
    took_ms: u64,
    tools: &'a [String],
}

/// The files a turn had to do with, as saved.
#[derive(Serialize)]
struct FilesWire<'a> {
    /// The names are all paths. Kael 1.72.0 did not say so: it kept words of commands too.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    blanked: bool,
    named: Vec<&'a str>,
    /// What read files that nobody can see, for [`ANY_FILE`], so that Kael 1.72.0 understands it.
    #[serde(skip_serializing_if = "Option::is_none")]
    untold: Option<BTreeMap<&'a str, &'a str>>,
}

const ANY_FILE: &str = "**";

fn files_wire(files: &FilesSeen) -> FilesWire<'_> {
    FilesWire { blanked: files.kept() != Kept::WithWords, named: files.named().collect(), untold: files.unseen_by().map(|by| BTreeMap::from([(ANY_FILE, by)])) }
}

/// Why nobody can see the files of a turn that a Kael before this one saved: it guessed them from
/// commands, or kept no list.
const OF_AN_OLDER_KAEL: &str = "(an older Kael, which kept no list of them)";

/// `None` for what is no such list.
fn files_from_json(v: &Value) -> Option<FilesSeen> {
    let has_only_paths = v.get("blanked").and_then(Value::as_bool).unwrap_or(false);
    let mut files = if has_only_paths { FilesSeen::default() } else { FilesSeen::unseen(OF_AN_OLDER_KAEL) };
    v.get("named")?.as_array()?.iter().filter_map(Value::as_str).for_each(|path| files.name(path));
    if let Some(untold) = v.get("untold") {
        untold.as_object()?.values().for_each(|by| files.cannot_see(by.as_str().unwrap_or(OF_AN_OLDER_KAEL)));
    }
    Some(files.as_kept(if has_only_paths { Kept::Whole } else { Kept::WithWords }))
}

/// The day from which Kael goes on with chats of other apps: 26 December 2026.
const READS_OTHER_APPS_SINCE_MS: u64 = 1_798_243_200_000;

/// Whether a turn with tools, in a session saved at `saved_ms`, can be from another app's chat: one
/// that Kael ran has a time and a route.
fn is_of_another_app(turn: &Value, saved_ms: u64) -> bool {
    let time = |key: &str| turn.get(key).and_then(Value::as_u64).unwrap_or(0);
    let has_tools = turn.get("tools").and_then(Value::as_array).is_some_and(|tools| !tools.is_empty());
    let has_a_route = turn.get("route").and_then(Value::as_str).is_some_and(|route| !route.is_empty());
    saved_ms >= READS_OTHER_APPS_SINCE_MS && time("asked_ms") == 0 && time("took_ms") == 0 && !has_a_route && has_tools
}

/// The files of what was summed up. What can't be read, or is of a provider that this Kael doesn't
/// know, can be of any file, and nobody is the one who ran it.
fn files_before(v: Option<&Value>) -> BTreeMap<ProviderId, FilesSeen> {
    let mut all: BTreeMap<ProviderId, FilesSeen> = BTreeMap::new();
    let mut of_nobody = |files: &FilesSeen| [ProviderId::Claude, ProviderId::Codex].into_iter().for_each(|p| {
        let of_p = all.entry(p).or_default();
        of_p.extend(files);
        of_p.extend(&files_not_kept());
    });
    let Some(v) = v else { return all };
    let Some(lists) = v.as_object() else {
        of_nobody(&files_not_kept());
        return all;
    };
    let mut known = Vec::new();
    for (p, files) in lists {
        let files = files_from_json(files).unwrap_or_else(files_not_kept);
        match p.parse::<ProviderId>() {
            Ok(p) => known.push((p, files)),
            Err(_) => of_nobody(&files),
        }
    }
    known.iter().for_each(|(p, files)| all.entry(*p).or_default().extend(files));
    all
}

/// What a turn of another app's chat had to do with, when nobody kept it.
fn files_not_kept() -> FilesSeen {
    FilesSeen::unseen(OF_AN_OLDER_KAEL)
}

/// What came of one tool call, as saved.
#[derive(Serialize)]
struct StepWire<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    edit: Option<EditWire<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    ok: Option<bool>,
    #[serde(skip_serializing_if = "str::is_empty")]
    preview: &'a str,
}

/// An edit, as saved: `counts` is `[removed, added]`.
#[derive(Serialize)]
struct EditWire<'a> {
    added: &'a [String],
    counts: [u32; 2],
    path: &'a str,
    removed: &'a [String],
}

fn step_wire(step: &ShownStep) -> StepWire<'_> {
    StepWire {
        edit: step.edit.as_ref().map(|e| EditWire { added: &e.added, counts: [e.counts.0, e.counts.1], path: &e.path, removed: &e.removed }),
        ok: step.ok,
        preview: &step.preview,
    }
}

/// Reads what `step_wire` wrote; whatever is missing stays empty.
fn step_from_json(v: &Value) -> ShownStep {
    let lines = |e: &Value, k: &str| e.get(k).and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).map(String::from).collect::<Vec<_>>()).unwrap_or_default();
    let edit = v.get("edit").and_then(|e| {
        let path = e.get("path").and_then(Value::as_str)?.to_string();
        let (removed, added) = (lines(e, "removed"), lines(e, "added"));
        let count = |i: usize, fallback: usize| e.get("counts").and_then(|c| c.get(i)).and_then(Value::as_u64).map_or(fallback as u32, |n| u32::try_from(n).unwrap_or(u32::MAX));
        let counts = (count(0, removed.len()), count(1, added.len()));
        Some(ShownEdit { path, removed, added, counts })
    });
    ShownStep { ok: v.get("ok").and_then(Value::as_bool), preview: v.get("preview").and_then(Value::as_str).unwrap_or_default().to_string(), edit }
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

/// The session as saved: CLI session ids, how far each provider has seen, and the turn log.
/// Borrows the session, so saving copies no transcript.
#[derive(Serialize)]
struct SessionsWire<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    carries_on: Option<&'a str>,
    /// The turns before this one don't count as context.
    #[serde(skip_serializing_if = "is_zero")]
    counted_from: u64,
    /// The files that what was summed up had to do with, by the provider that ran it.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    files_before: BTreeMap<&'a str, FilesWire<'a>>,
    ids: BTreeMap<&'a str, &'a str>,
    log: Vec<TurnWire<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    name_source: Option<&'static str>,
    /// The chat of a provider's own app that it still has to copy to go on with this session.
    #[serde(skip_serializing_if = "Option::is_none")]
    own_chat: Option<OwnChatWire<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    security: Option<&'a str>,
    /// A turn was routed as security work only for what Kael wrote around the message.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    security_by_kael: bool,
    seen: BTreeMap<&'a str, usize>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    uncensored_before: bool,
    /// The person lets the chat go to other AIs, whatever its commands read.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    unseen_allowed: bool,
}

#[derive(Serialize)]
struct OwnChatWire<'a> {
    path: Cow<'a, str>,
    provider: &'a str,
    thread: &'a str,
    turns: usize,
}

fn own_chat_from_json(v: &Value) -> Option<OwnChat> {
    let text = |k: &str| v.get(k).and_then(Value::as_str);
    let turns = usize::try_from(v.get("turns")?.as_u64()?).ok()?;
    Some(OwnChat { provider: text("provider")?.parse().ok()?, thread: text("thread")?.into(), path: text("path")?.into(), turns })
}

#[derive(Serialize)]
struct CurrentWire<'a> {
    model: &'a str,
    provider: &'a str,
}

#[derive(Serialize)]
struct SavedWire<'a> {
    current: Option<CurrentWire<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    mode: Option<&'static str>,
    project: &'a str,
    saved_ms: u64,
    sessions: SessionsWire<'a>,
    version: u32,
}

/// The session for saving, every reply cut to `reply_cap` characters when there is one.
fn sessions_wire(sessions: &Sessions, reply_cap: Option<usize>) -> SessionsWire<'_> {
    SessionsWire {
        carries_on: sessions.carries_on(),
        counted_from: sessions.counted_from as u64,
        files_before: sessions.files_before.iter().map(|(p, files)| (p.as_str(), files_wire(files))).collect(),
        ids: sessions.ids.iter().map(|(p, id)| (p.as_str(), id.as_str())).collect(),
        seen: sessions.seen.iter().filter(|(p, _)| sessions.own_chat_of(**p).is_none()).map(|(p, n)| (p.as_str(), *n)).collect(),
        log: sessions
            .log
            .iter()
            .map(|r| TurnWire {
                asked_ms: r.shown.asked_ms,
                files: (r.shown.files.kept() != Kept::Not).then(|| files_wire(&r.shown.files)),
                route: &r.shown.route,
                steps: r.shown.steps.iter().map(step_wire).collect(),
                thinking: &r.shown.thinking,
                took_ms: r.shown.took_ms,
                prompt: &r.prompt,
                provider: r.provider.as_str(),
                model: &r.model,
                reply: reply_cap.map_or(Cow::Borrowed(r.reply.as_str()), |cap| Cow::Owned(truncate_chars(&r.reply, cap))),
                tools: &r.tools,
                ok: r.ok,
            })
            .collect(),
        name: sessions.name(),
        name_source: sessions.name_source().map(NameSource::as_str),
        own_chat: sessions.own_chat.as_ref().map(|c| OwnChatWire { path: c.path.to_string_lossy(), provider: c.provider.as_str(), thread: &c.thread, turns: c.turns }),
        security: sessions.security(),
        security_by_kael: sessions.security().is_none() && sessions.log.iter().any(|turn| turn.shown.route.starts_with(ROUTED_AS_SECURITY)),
        uncensored_before: sessions.uncensored_before,
        unseen_allowed: sessions.unseen_allowed,
    }
}

/// How the route of a security turn begins: a conversation saved before `security` was kept has
/// only that to tell.
const ROUTED_AS_SECURITY: &str = "task: security";

/// Read what `sessions_wire` wrote. Tolerant: a field that is missing or the
/// wrong type is skipped, and an entry that cannot be read is dropped, so a damaged
/// file gives a shorter session rather than an error.
fn sessions_from_json(v: &Value, saved_ms: u64) -> Sessions {
    let provider = |s: &str| s.parse::<ProviderId>().ok();
    let kept = |k: &str| v.get(k).and_then(Value::as_str).map(String::from);
    let mut out = Sessions {
        carries_on: kept("carries_on"),
        counted_from: v.get("counted_from").and_then(Value::as_u64).and_then(|n| usize::try_from(n).ok()).unwrap_or(0),
        security: kept("security"),
        own_chat: v.get("own_chat").and_then(own_chat_from_json),
        files_before: files_before(v.get("files_before")),
        uncensored_before: v.get("uncensored_before").and_then(Value::as_bool).unwrap_or(false),
        unseen_allowed: v.get("unseen_allowed").and_then(Value::as_bool).unwrap_or(false),
        ..Sessions::default()
    };
    if let Some(entries) = v.get("log").and_then(Value::as_array) {
        for e in entries {
            let text = |k: &str| e.get(k).and_then(Value::as_str);
            let (Some(prompt), Some(p)) = (text("prompt"), text("provider").and_then(provider)) else { continue };
            out.log.push(TurnRecord {
                prompt: prompt.to_string(),
                provider: p,
                model: text("model").unwrap_or_default().to_string(),
                reply: text("reply").unwrap_or_default().to_string(),
                tools: e
                    .get("tools")
                    .and_then(Value::as_array)
                    .map(|t| t.iter().filter_map(Value::as_str).map(String::from).collect())
                    .unwrap_or_default(),
                ok: e.get("ok").and_then(Value::as_bool).unwrap_or(false),
                shown: TurnShown {
                    asked_ms: e.get("asked_ms").and_then(Value::as_u64).unwrap_or(0),
                    took_ms: e.get("took_ms").and_then(Value::as_u64).unwrap_or(0),
                    route: text("route").unwrap_or_default().to_string(),
                    thinking: text("thinking").unwrap_or_default().to_string(),
                    steps: e.get("steps").and_then(Value::as_array).map(|a| a.iter().map(step_from_json).collect()).unwrap_or_default(),
                    files: e.get("files").and_then(files_from_json).unwrap_or_else(|| {
                        let is_damaged = e.get("files").is_some();
                        if is_damaged || is_of_another_app(e, saved_ms) { files_not_kept() } else { FilesSeen::default() }
                    }),
                },
            });
        }
    }
    if let Some(chat) = &out.own_chat {
        out.seen.insert(chat.provider, chat.turns);
    }
    let old = v.get("security_by_kael").is_none();
    if old && out.security.is_none() && out.log.iter().any(|turn| turn.shown.route.starts_with(ROUTED_AS_SECURITY)) {
        out.security = Some("an earlier message was judged to be security work".into());
    }
    if let Some(ids) = v.get("ids").and_then(Value::as_object) {
        for (k, id) in ids {
            if let (Some(p), Some(id)) = (provider(k), id.as_str().filter(|s| !s.is_empty())) {
                out.ids.insert(p, id.to_string());
            }
        }
    }
    if let Some(seen) = v.get("seen").and_then(Value::as_object) {
        for (k, n) in seen {
            if let (Some(p), Some(n)) = (provider(k), n.as_u64()) {
                out.seen.insert(p, (n as usize).min(out.log.len()));
            }
        }
    }
    out.restore_name(v.get("name").and_then(Value::as_str), v.get("name_source").and_then(Value::as_str).and_then(NameSource::parse));
    out
}

fn saved_wire(saved: &SavedSession, reply_cap: Option<usize>) -> SavedWire<'_> {
    SavedWire {
        version: 1,
        project: &saved.project,
        saved_ms: saved.saved_ms,
        current: saved.current.as_ref().map(|(p, m)| CurrentWire { provider: p.as_str(), model: m }),
        mode: saved.mode.map(kael_backend::Mode::name),
        sessions: sessions_wire(&saved.sessions, reply_cap),
    }
}

fn render_with(saved: &SavedSession, reply_cap: Option<usize>) -> String {
    serde_json::to_string(&saved_wire(saved, reply_cap)).expect("a saved session always serialises")
}

/// `Err` only when the value is not a saved session at all (no project or time).
fn from_json(v: &Value) -> Result<SavedSession, String> {
    let project = v.get("project").and_then(Value::as_str).ok_or("no project")?.to_string();
    let saved_ms = v.get("saved_ms").and_then(Value::as_u64).ok_or("no save time")?;
    let current = v.get("current").and_then(|c| {
        let provider = c.get("provider")?.as_str()?.parse::<ProviderId>().ok()?;
        Some((provider, c.get("model")?.as_str()?.to_string()))
    });
    let sessions = sessions_from_json(v.get("sessions").unwrap_or(&Value::Null), saved_ms);
    let mode = v.get("mode").and_then(Value::as_str).and_then(|m| m.parse().ok());
    Ok(SavedSession { project, saved_ms, sessions, current, mode })
}

/// Read the text of a session file.
pub fn parse(text: &str) -> Result<SavedSession, String> {
    let value: Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
    from_json(&value)
}

/// Render a saved session in the file format (exports), replies cut to
/// [`SAVED_REPLY_CHARS`].
pub fn render(saved: &SavedSession) -> String {
    render_with(saved, Some(SAVED_REPLY_CHARS))
}

/// The same format with every reply whole, as the session database keeps it.
pub fn render_full(saved: &SavedSession) -> String {
    render_with(saved, None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sessions_to_json(sessions: &Sessions, reply_cap: Option<usize>) -> Value {
        serde_json::to_value(sessions_wire(sessions, reply_cap)).unwrap()
    }

    /// How the format was written before the typed wire: through a `Value`, whose map
    /// sorts its keys. The typed wire must give the same bytes.
    fn render_through_value(saved: &SavedSession, reply_cap: Option<usize>) -> String {
        let s = &saved.sessions;
        let ids: serde_json::Map<String, Value> = s.ids.iter().map(|(p, id)| (p.as_str().into(), json!(id))).collect();
        let seen: serde_json::Map<String, Value> = s.seen.iter().map(|(p, n)| (p.as_str().into(), json!(n))).collect();
        let log: Vec<Value> = s
            .log
            .iter()
            .map(|r| json!({ "prompt": r.prompt, "provider": r.provider.as_str(), "model": r.model, "reply": reply_cap.map_or_else(|| r.reply.clone(), |cap| truncate_chars(&r.reply, cap)), "tools": r.tools, "ok": r.ok }))
            .collect();
        let mut sessions = json!({ "ids": ids, "seen": seen, "log": log });
        if let Some(name) = s.name() {
            sessions["name"] = json!(name);
            sessions["name_source"] = json!(s.name_source().map(NameSource::as_str));
        }
        json!({
            "version": 1,
            "project": saved.project,
            "saved_ms": saved.saved_ms,
            "current": saved.current.as_ref().map(|(p, m)| json!({ "provider": p.as_str(), "model": m })),
            "sessions": sessions,
        })
        .to_string()
    }

    fn sessions_from_json(v: &Value) -> Sessions {
        super::sessions_from_json(v, READS_OTHER_APPS_SINCE_MS)
    }

    #[test]
    fn the_typed_wire_writes_the_same_bytes_as_before() {
        let mut s = Sessions::new();
        let empty = SavedSession { project: "/p".into(), saved_ms: 0, sessions: s.clone(), current: None, mode: None };
        assert_eq!(render_full(&empty), render_through_value(&empty, None));
        s.set_session_id(ProviderId::Codex, "x\"y".into());
        s.set_session_id(ProviderId::Claude, "abc".into());
        s.set_session_id(ProviderId::Grok, "g".into());
        s.record(rec(ProviderId::Claude, "one \u{1} \"quoted\" \n line", "r1 ünïcødé 🚀", &["Edit src/a.rs", "Bash ls"], true));
        s.record_failed(rec(ProviderId::Codex, "two", &"é".repeat(SAVED_REPLY_CHARS + 9), &[], false));
        s.record(rec(ProviderId::Grok, "", "", &[], true));
        s.set_name(Some("a name / with \\ slashes"));
        for current in [None, Some((ProviderId::Codex, "gpt \"5\"".to_string()))] {
            let saved = SavedSession { project: "/work/ä\\b".into(), saved_ms: u64::MAX, sessions: s.clone(), current, mode: None };
            assert_eq!(render_full(&saved), render_through_value(&saved, None));
            assert_eq!(render(&saved), render_through_value(&saved, Some(SAVED_REPLY_CHARS)));
        }
    }


    fn rec(provider: ProviderId, prompt: &str, reply: &str, tools: &[&str], ok: bool) -> TurnRecord {
        TurnRecord {
            prompt: prompt.into(),
            provider,
            model: "m1".into(),
            reply: reply.into(),
            tools: tools.iter().map(|t| t.to_string()).collect(),
            ok,
            shown: Default::default(),
        }
    }

    #[test]
    fn sessions_round_trip_through_json_and_cap_long_replies() {
        let mut s = Sessions::new();
        s.set_session_id(ProviderId::Claude, "abc".into());
        s.set_session_id(ProviderId::Codex, "xyz".into());
        s.record(TurnRecord { shown: TurnShown { asked_ms: 1, ..TurnShown::default() }, ..rec(ProviderId::Claude, "one", "r1", &["Edit src/a.rs"], true) });
        s.record(rec(ProviderId::Codex, "two", &"r".repeat(SAVED_REPLY_CHARS + 500), &[], false));
        s.had_security("a word".into());
        let back = sessions_from_json(&sessions_to_json(&s, Some(SAVED_REPLY_CHARS)));
        assert_eq!(back.session_id(ProviderId::Claude), Some("abc"));
        assert_eq!(back.session_id(ProviderId::Codex), Some("xyz"));
        assert_eq!(back.security(), Some("a word"));
        let mut older = Sessions::new();
        older.record(TurnRecord { shown: TurnShown { route: "task: security (local)".into(), ..TurnShown::default() }, ..rec(ProviderId::Claude, "one", "r1", &[], true) });
        let mut saved = sessions_to_json(&older, None);
        assert_eq!(sessions_from_json(&saved).security(), None, "Kael's own words made it security work");
        saved.as_object_mut().unwrap().remove("security_by_kael");
        assert!(sessions_from_json(&saved).security().is_some(), "saved before either was kept");
        assert!(sessions_from_json(&sessions_to_json(&Sessions::new(), None)).security().is_none());
        assert_eq!(back.turns(), 2);
        assert_eq!(back.missed_turns(ProviderId::Codex), 0);
        assert_eq!(back.missed_turns(ProviderId::Claude), 1, "who has seen what survives");
        assert_eq!(back.log[0], s.log[0]);
        assert!(!back.log[1].ok);
        assert_eq!(back.log[1].reply.chars().count(), SAVED_REPLY_CHARS + 1, "capped, with an ellipsis");
        assert_eq!(back.providers_used(), [ProviderId::Claude, ProviderId::Codex]);
        assert_eq!(back.last_answered(), Some(("one", "r1")));
    }

    #[test]
    fn what_is_known_of_a_turns_files_survives_saving_and_what_nobody_kept_can_be_any() {
        let mut files = FilesSeen::default();
        files.name("secrets/a.yml");
        files.cannot_see("Bash");
        let of_an_app = |files: FilesSeen| TurnRecord { shown: TurnShown { files: files.as_kept(Kept::Whole), ..TurnShown::default() }, ..rec(ProviderId::Claude, "one", "r1", &["Bash x"], true) };
        let mut s = Sessions::new();
        s.record(of_an_app(files));
        s.record(of_an_app(FilesSeen::default()));
        let json = sessions_to_json(&s, None);
        assert_eq!(sessions_from_json(&json).log, s.log);
        let compacted = s.compacted(None);
        let back = sessions_from_json(&sessions_to_json(&compacted, None));
        assert_eq!((back.files(), back.turns()), (s.files(), 0));
        let any = |json: &Value| sessions_from_json(json).files_of_turns().any(|(_, files)| files.unseen_by() == Some(OF_AN_OLDER_KAEL));
        assert!(!any(&json));
        let mut older = json.clone();
        older["log"][1].as_object_mut().unwrap().remove("files");
        assert!(any(&older), "an older Kael kept no list");
        let mut damaged = json.clone();
        damaged["log"][1]["files"] = json!("x");
        assert!(any(&damaged));
        let mut with_secrets = json;
        with_secrets["log"][0]["files"].as_object_mut().unwrap().remove("blanked");
        assert_eq!(sessions_from_json(&with_secrets).log[0].shown.files.kept(), Kept::WithWords);
        assert!(any(&with_secrets), "Kael 1.72.0 guessed the files from the commands");
        assert!(super::sessions_from_json(&older, READS_OTHER_APPS_SINCE_MS - 1).log[1].shown.files.is_empty(), "no Kael read other apps' chats by then");
    }

    #[test]
    fn a_damaged_list_of_files_can_be_of_any() {
        let mut s = Sessions::new();
        s.record(rec(ProviderId::Claude, "one", "r1", &[], true));
        let json = sessions_to_json(&s, None);
        let is_any_for = |json: &Value, p: ProviderId| sessions_from_json(json).files_of_turns().any(|(ran, files)| ran != p && files.unseen_by().is_some());
        for before in [json!("x"), json!(null), json!([1]), json!({ "claude": "x", "codex": { "named": [], "untold": "x", "blanked": true } }), json!({ "a-new-one": { "named": ["secrets/a"], "blanked": true } })] {
            let mut damaged = json.clone();
            damaged["files_before"] = before;
            assert!([ProviderId::Claude, ProviderId::Codex, ProviderId::Grok].into_iter().all(|p| is_any_for(&damaged, p)), "{damaged}");
        }
        let mut damaged = json.clone();
        damaged["log"][0]["files"] = json!({ "named": [], "untold": ["x"], "blanked": true });
        assert!(is_any_for(&damaged, ProviderId::Codex));
        assert!(!is_any_for(&json, ProviderId::Codex));
    }

    #[test]
    fn a_copy_that_is_still_owed_survives_saving() {
        let chat = OwnChat { provider: ProviderId::Codex, thread: "t-1".into(), path: "/c/t-1.jsonl".into(), turns: 1 };
        let mut s = Sessions::reading(chat.clone(), vec![rec(ProviderId::Codex, "one", "r1", &[], true)]);
        s.record(rec(ProviderId::Claude, "two", "r2", &[], true));
        let back = sessions_from_json(&sessions_to_json(&s, None));
        assert_eq!(back.own_chat_of(ProviderId::Codex), Some(&chat));
        assert_eq!((back.missed_turns(ProviderId::Codex), back.is_only_read()), (1, false));
        let mut unread = sessions_to_json(&s, None);
        unread.as_object_mut().unwrap().remove("own_chat");
        assert_eq!(sessions_from_json(&unread).missed_turns(ProviderId::Codex), 2, "a Kael that knows of no copy sends it all as text");
        s.set_session_id(ProviderId::Codex, "copy".into());
        assert!(sessions_to_json(&s, None).get("own_chat").is_none(), "nothing is owed once the copy is made");
    }

    #[test]
    fn what_a_compacted_session_carries_on_survives_saving() {
        let mut s = Sessions::new();
        s.record(rec(ProviderId::NanoGpt, "one", "r1", &[], true));
        let mut compacted = s.compacted(Some("1-1".into()));
        compacted.record(rec(ProviderId::Claude, "two", "r2", &[], true));
        let back = sessions_from_json(&sessions_to_json(&compacted, None));
        assert_eq!(back.carries_on(), Some("1-1"));
        assert!(back.ran_uncensored() && back.forked(1).ran_uncensored() && back.compacted(None).ran_uncensored());
        assert!(!sessions_from_json(&sessions_to_json(&Sessions::new().compacted(None), None)).ran_uncensored());
    }

    #[test]
    fn a_turn_keeps_when_it_was_asked_how_long_it_took_and_its_route() {
        let mut s = Sessions::new();
        let mut shown = TurnShown { asked_ms: 1_765_400_000_000, took_ms: 2_300, route: "task: explain (0.90) → codex gpt".into(), ..TurnShown::default() };
        shown.think("checking the tests");
        shown.call();
        shown.edit(None, "src/a.js", &["old".into()], &["new".into()]);
        shown.result(None, true, "ok");
        shown.call();
        shown.result(None, false, "denied");
        s.record(TurnRecord { shown: shown.clone(), ..rec(ProviderId::Codex, "one", "r1", &[], true) });
        s.record(rec(ProviderId::Codex, "two", "r2", &[], true));
        let json = sessions_to_json(&s, Some(SAVED_REPLY_CHARS));
        let back = sessions_from_json(&json);
        assert_eq!(back.log[0].shown, shown, "a reopened session shows the turn as it was");
        assert_eq!(back.log[1].shown, TurnShown::default());
        let untimed = &json["log"][1];
        assert!(untimed.get("asked_ms").is_none() && untimed.get("took_ms").is_none() && untimed.get("route").is_none(), "an untimed turn saves as before: {untimed}");
        assert!(untimed.get("steps").is_none() && untimed.get("thinking").is_none(), "{untimed}");
    }

    #[test]
    fn a_name_is_saved_and_read_back_and_titles_the_session() {
        let mut s = Sessions::new();
        assert_eq!(s.title(), None);
        s.set_name(Some("  parser   fix "));
        assert_eq!(s.name(), Some("parser fix"));
        let back = sessions_from_json(&sessions_to_json(&s, Some(SAVED_REPLY_CHARS)));
        assert_eq!(back.name(), Some("parser fix"));
        assert_eq!(back.title().as_deref(), Some("parser fix"));
        s.set_name(Some("   "));
        assert_eq!(s.name(), None, "a blank name takes the name away");
        assert!(sessions_to_json(&s, Some(SAVED_REPLY_CHARS)).get("name").is_none());
    }

    #[test]
    fn a_name_keeps_its_source_and_an_old_one_is_read_from_its_text() {
        let mut s = Sessions::new();
        s.record(TurnRecord { prompt: "review https://github.com/o/r/pull/9".into(), provider: ProviderId::Claude, model: "m".into(), reply: "ok".into(), tools: vec![], ok: true, shown: TurnShown::default() });
        assert!(s.offer_name("Review r PR #9", NameSource::FirstMessage));
        let json = sessions_to_json(&s, None);
        assert_eq!(json["name_source"], "first_message");
        let back = sessions_from_json(&json);
        assert_eq!((back.name(), back.name_source()), (Some("Review r PR #9"), Some(NameSource::FirstMessage)));
        assert!(back.wants_generated_name());
        let mut old = json.clone();
        old["name"] = json!("Review https://github");
        old.as_object_mut().unwrap().remove("name_source");
        assert_eq!(sessions_from_json(&old).name_source(), Some(NameSource::FirstMessage), "an old cut-off name is renamed");
        old["name"] = json!("my review");
        let kept = sessions_from_json(&old);
        assert_eq!(kept.name_source(), Some(NameSource::Person), "an old name the person chose is kept");
        assert!(!kept.wants_generated_name());
    }

    #[test]
    fn from_json_survives_garbage_and_missing_fields() {
        assert_eq!(parse("{}").unwrap_err(), "no project");
        assert_eq!(parse(r#"{"project":"/work"}"#).unwrap_err(), "no save time");
        let malformed = "{ broken";
        assert_eq!(parse(malformed).unwrap_err(), serde_json::from_str::<Value>(malformed).unwrap_err().to_string());
        let legacy = parse(r#"{"project":"/work","saved_ms":1,"current":{"provider":"unknown","model":"m"}}"#).unwrap();
        assert_eq!(legacy.project, "/work");
        assert_eq!(legacy.saved_ms, 1);
        assert!(legacy.current.is_none());
        assert_eq!(legacy.sessions.turns(), 0);
        for v in [json!(null), json!(7), json!("x"), json!([]), json!({}), json!({ "log": "no", "ids": 3, "seen": [1] })] {
            let s = sessions_from_json(&v);
            assert_eq!((s.turns(), s.session_id(ProviderId::Claude)), (0, None), "{v}");
        }
        let v = json!({
            "log": [
                { "prompt": "ok", "provider": "claude" },
                { "prompt": "unknown provider", "provider": "nope" },
                { "provider": "claude" },
                7,
                { "prompt": "tools are junk", "provider": "codex", "tools": [1, "Edit a", null], "ok": "yes", "reply": 5 },
            ],
            "ids": { "claude": "", "codex": "c1", "nope": "x", "grok": 5 },
            "seen": { "claude": 99, "codex": "many", "nope": 1 },
        });
        let s = sessions_from_json(&v);
        assert_eq!(s.turns(), 2);
        assert_eq!(s.log[1].tools, ["Edit a"]);
        assert!(!s.log[1].ok && s.log[1].reply.is_empty());
        assert_eq!(s.session_id(ProviderId::Claude), None);
        assert_eq!(s.session_id(ProviderId::Codex), Some("c1"));
        assert_eq!(s.missed_turns(ProviderId::Claude), 0, "a seen count past the end is clamped");
    }
}
