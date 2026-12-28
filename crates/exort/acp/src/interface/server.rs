//! The read loop: one engine per editor session, rooted in the editor's folder. Prompts of
//! one session run in turn; a cancel or a closed stream stops them.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use kael_embed::{build_desktop_engine, record_trial_turn_in_audit_log, state_dir, workers_skipped, Cancel, Engine, Mode, Pin, Settings, Surface, TrialFacts, TurnStatus, Ui};
use serde::de::DeserializeOwned;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::{mpsc, watch};
use tokio::task::JoinSet;

use super::peer::Peer;
use super::ui::AcpUi;
use super::wire::*;

const MODES: [(Mode, &str, &str, &str); 4] = [
    (Mode::Ask, "ask", "Ask", "Ask before editing or running commands"),
    (Mode::Edit, "edit", "Edit", "Edit files without asking; ask before commands"),
    (Mode::Plan, "plan", "Plan", "Read and plan only"),
    (Mode::Auto, "auto", "Auto", "Work alone: ask nothing, skip what is too risky"),
];

struct Session {
    dir: PathBuf,
    engine: tokio::sync::Mutex<Engine>,
    /// The mode picked in the editor, which the running turn hears of too.
    mode: watch::Sender<Mode>,
    carry: Mutex<Vec<String>>,
    running: Mutex<Vec<Cancel>>,
    /// What of the settings files doesn't count, until the conversation has said so.
    problems: Mutex<Vec<String>>,
    unsure: bool,
}

struct CompactUi;

impl Ui for CompactUi {
    fn route(&mut self, _: &str) {}
    fn event(&mut self, _: &kael_embed::Event) {}
    fn note(&mut self, _: &str) {}
}

impl Session {
    fn cancel(&self) {
        for cancel in self.running.lock().unwrap_or_else(PoisonError::into_inner).drain(..) {
            cancel.cancel();
        }
    }
}

#[derive(Clone, Default)]
struct Sessions {
    open: Arc<Mutex<HashMap<String, Arc<Session>>>>,
    next: Arc<AtomicU64>,
    /// What of the settings files doesn't count, and why.
    problems: Arc<Vec<String>>,
    /// Local-only mode may be in that.
    unsure: bool,
}

impl Sessions {
    fn get(&self, id: &str) -> Option<Arc<Session>> {
        self.open.lock().unwrap_or_else(PoisonError::into_inner).get(id).cloned()
    }
}

/// Serve the editor on stdin and stdout until it closes the stream. The exit code. Each conversation
/// says first which of the `problems` with the person's settings files there are. When local-only
/// mode may be among them it is `unsure`, and keeps the first message here.
pub async fn run(problems: Vec<String>, unsure: bool) -> i32 {
    let (out, mut lines_out) = mpsc::unbounded_channel::<String>();
    let writer = tokio::spawn(async move {
        let mut stdout = tokio::io::stdout();
        while let Some(mut line) = lines_out.recv().await {
            line.push('\n');
            if stdout.write_all(line.as_bytes()).await.is_err() || stdout.flush().await.is_err() {
                break;
            }
        }
    });
    let peer = Peer::new(out);
    let own = problems.into_iter().filter(|why| !why.starts_with(".kael")).collect();
    let sessions = Sessions { problems: Arc::new(own), unsure, ..Sessions::default() };
    let mut work = JoinSet::new();
    let mut stdin = BufReader::new(tokio::io::stdin());
    let mut bytes = Vec::new();
    while stdin.read_until(b'\n', &mut bytes).await.is_ok_and(|n| n > 0) {
        handle(&String::from_utf8_lossy(&bytes), &peer, &sessions, &mut work);
        bytes.clear();
    }
    for session in sessions.open.lock().unwrap_or_else(PoisonError::into_inner).values() {
        session.cancel();
    }
    peer.forget_questions();
    while work.join_next().await.is_some() {}
    drop((peer, sessions));
    i32::from(writer.await.is_err())
}

fn params<P: DeserializeOwned>(line: &str) -> Option<P> {
    serde_json::from_str::<WithParams<P>>(line).ok().map(|m| m.params)
}

fn handle(line: &str, peer: &Peer, sessions: &Sessions, work: &mut JoinSet<()>) {
    let Ok(head) = serde_json::from_str::<Head>(line) else { return };
    match (head.method, head.id) {
        (Some(method), Some(id)) => request(&method, id, line, peer, sessions, work),
        (Some(method), None) if method == "session/cancel" => {
            if let Some(session) = params::<SessionRef>(line).and_then(|p| sessions.get(&p.session_id)) {
                session.cancel();
            }
        }
        (None, Some(id)) => {
            let outcome = serde_json::from_str::<PermissionReply>(line).ok().and_then(|r| r.result);
            peer.answered(&id, outcome.map_or(Outcome::Unknown, |r| r.outcome));
        }
        _ => {}
    }
}

fn request(method: &str, id: Id, line: &str, peer: &Peer, sessions: &Sessions, work: &mut JoinSet<()>) {
    match method {
        "initialize" => peer.reply(id, initialized()),
        "authenticate" => peer.reply(id, Empty {}),
        "session/new" => match params::<NewSession>(line) {
            Some(new) => open(id, new, peer.clone(), sessions.clone(), work),
            None => peer.fail(id, INVALID_PARAMS, "session/new needs a cwd"),
        },
        "session/set_mode" => set_mode(id, params::<SetMode>(line), peer, sessions),
        "session/prompt" => match params::<Prompt>(line) {
            Some(prompt) => start_prompt(id, prompt, peer, sessions, work),
            None => peer.fail(id, INVALID_PARAMS, "session/prompt needs a sessionId and a prompt"),
        },
        other => peer.fail(id, METHOD_NOT_FOUND, format!("kael-acp does not support {other}")),
    }
}

fn initialized() -> Initialized {
    Initialized {
        protocol_version: PROTOCOL_VERSION,
        agent_capabilities: AgentCapabilities {
            load_session: false,
            prompt_capabilities: PromptCapabilities { image: false, audio: false, embedded_context: false },
        },
        agent_info: AgentInfo { name: "kael", title: "Kael", version: env!("CARGO_PKG_VERSION") },
        auth_methods: [],
    }
}

fn open(id: Id, new: NewSession, peer: Peer, sessions: Sessions, work: &mut JoinSet<()>) {
    let dir = PathBuf::from(&new.cwd);
    if !dir.is_absolute() || !dir.is_dir() {
        return peer.fail(id, INVALID_PARAMS, format!("cwd is not an absolute folder: {}", new.cwd));
    }
    if !new.mcp_servers.is_empty() {
        let names: Vec<&str> = new.mcp_servers.iter().map(|s| s.name.as_str()).collect();
        eprintln!("kael-acp: the editor's MCP servers are not passed on yet: {}", names.join(", "));
    }
    work.spawn(async move {
        let built = build_desktop_engine(dir.clone(), Mode::Ask, false, Pin::Auto, true).await;
        let engine = built.engine.with_surface(Surface::Acp);
        let session_id = format!("kael-{}-{}", std::process::id(), sessions.next.fetch_add(1, Ordering::Relaxed));
        let session = Session { dir, engine: tokio::sync::Mutex::new(engine), mode: watch::Sender::new(Mode::Ask), carry: Mutex::default(), running: Mutex::default(), problems: Mutex::new(sessions.problems.to_vec()), unsure: sessions.unsure };
        sessions.open.lock().unwrap_or_else(PoisonError::into_inner).insert(session_id.clone(), Arc::new(session));
        let available_modes = MODES.iter().map(|&(_, id, name, description)| ModeInfo { id, name, description }).collect();
        peer.reply(id, SessionStarted { session_id, modes: Modes { current_mode_id: "ask", available_modes } });
    });
}

fn set_mode(id: Id, wanted: Option<SetMode>, peer: &Peer, sessions: &Sessions) {
    let found = wanted.and_then(|w| {
        let mode = MODES.iter().find(|m| m.1 == w.mode_id)?.0;
        Some((sessions.get(&w.session_id)?, mode))
    });
    match found {
        Some((session, mode)) => {
            session.mode.send_replace(mode);
            peer.reply(id, Empty {});
        }
        None => peer.fail(id, INVALID_PARAMS, "unknown session or mode"),
    }
}

/// The prompt's words, with a linked file as `@path`. Other blocks are not advertised.
fn text_of(blocks: &[PromptBlock]) -> (String, String) {
    let mut typed = Vec::new();
    let mut whole = Vec::new();
    for block in blocks {
        match block {
            PromptBlock::Text { text } => {
                typed.push(text.clone());
                whole.push(text.clone());
            }
            PromptBlock::ResourceLink { uri } => whole.push(format!("@{}", uri.strip_prefix("file://").unwrap_or(uri))),
            PromptBlock::Unsupported => {}
        }
    }
    (typed.join("\n"), whole.join("\n"))
}

fn start_prompt(id: Id, prompt: Prompt, peer: &Peer, sessions: &Sessions, work: &mut JoinSet<()>) {
    let Some(session) = sessions.get(&prompt.session_id) else {
        return peer.fail(id, INVALID_PARAMS, "unknown session");
    };
    let (typed, whole) = text_of(&prompt.prompt);
    if whole.trim().is_empty() {
        return peer.fail(id, INVALID_PARAMS, "the prompt has no text");
    }
    let cancel = Cancel::new();
    let mut running = session.running.lock().unwrap_or_else(PoisonError::into_inner);
    running.retain(|earlier| !earlier.is_cancelled());
    running.push(cancel.clone());
    drop(running);
    let peer = peer.clone();
    let turn = tokio::spawn(run_prompt(session, prompt.session_id, typed, whole, peer.clone(), cancel));
    work.spawn(async move {
        match turn.await {
            Ok(stop_reason) => peer.reply(id, PromptDone { stop_reason }),
            Err(e) => peer.fail(id, INTERNAL_ERROR, format!("the turn crashed: {e}")),
        }
    });
}

fn with_carry(carry: &[String], text: &str) -> String {
    if carry.is_empty() {
        return text.to_string();
    }
    format!("{}\n\n---\n\n{text}", carry.join("\n\n"))
}

async fn run_prompt(session: Arc<Session>, session_id: String, typed: String, whole: String, peer: Peer, cancel: Cancel) -> StopReason {
    let mut engine = session.engine.lock().await;
    if cancel.is_cancelled() {
        return StopReason::Cancelled;
    }
    let picked = session.mode.subscribe();
    engine.set_mode(*picked.borrow());
    let before = engine.settings();
    let (news, heard) = watch::channel(before.clone());
    engine.follow_settings(Some(heard));
    let stop_reason = tokio::select! {
        stop_reason = run_followed(&session, &mut engine, session_id, typed, whole, peer, cancel) => stop_reason,
        () = pass_on(picked, &news) => StopReason::Cancelled,
    };
    let mut after = before.clone();
    after.mode = *session.mode.borrow();
    engine.take_settings(&before, after);
    stop_reason
}

/// Tell the turn that hears of `news` each mode that is `picked`. Never ends.
async fn pass_on(mut picked: watch::Receiver<Mode>, news: &watch::Sender<Settings>) {
    loop {
        let mode = *picked.borrow_and_update();
        news.send_if_modified(|settings| std::mem::replace(&mut settings.mode, mode) != mode);
        if picked.changed().await.is_err() {
            return std::future::pending().await;
        }
    }
}

/// The turn itself, which goes by the modes that are picked while it runs.
async fn run_followed(session: &Session, engine: &mut Engine, session_id: String, typed: String, whole: String, peer: Peer, cancel: Cancel) -> StopReason {
    let mode = engine.mode();
    let mut ui = AcpUi::new(peer, session_id, session.dir.clone(), mode);
    let problems = std::mem::take(&mut *session.problems.lock().unwrap_or_else(PoisonError::into_inner));
    ui.settings_problems(&problems);
    if session.unsure && !problems.is_empty() {
        ui.kept_here();
        return StopReason::EndTurn;
    }
    ui.rolled_back(&engine.notice_rollback());
    if let Some(percent) = engine.auto_compact_due() {
        ui.compacting(percent);
        let summary_prompt = engine.compact_prompt(None);
        let summary_report = {
            let context = engine.summary_context(None);
            let mut compact_ui = CompactUi;
            context.engine.run_cancellable(&summary_prompt, &mut compact_ui, &cancel).await
        };
        if summary_report.status == TurnStatus::Cancelled {
            cancel.cancel();
            return StopReason::Cancelled;
        }
        if summary_report.status == TurnStatus::Answered && !summary_report.text.trim().is_empty() {
            let turns = engine.sessions.turns();
            engine.continue_session();
            session.carry.lock().unwrap_or_else(PoisonError::into_inner).push(Engine::compact_note(&summary_report.text));
            ui.compacted(turns);
        } else {
            ui.compact_failed();
        }
    }
    engine.read_prompt_route(&typed);
    if mode == Mode::Auto {
        ui.auto_mode();
    }
    let sent = {
        let carry = session.carry.lock().unwrap_or_else(PoisonError::into_inner);
        with_carry(&carry, &whole)
    };
    engine.judge_by(&whole);
    let started = std::time::Instant::now();
    let mut report = engine.run_cancellable(&sent, &mut ui, &cancel).await;
    report.skipped.extend(workers_skipped(engine));
    if report.status == TurnStatus::Answered {
        session.carry.lock().unwrap_or_else(PoisonError::into_inner).clear();
    }
    record_audit(&session.dir, &typed, &report, started.elapsed(), engine.last_trial_facts());
    ui.finish(&report);
    ui.usage(&report, report.provider.and_then(|p| engine.runtime.plan_usage(p)).as_ref());
    cancel.cancel();
    if report.status == TurnStatus::Cancelled {
        StopReason::Cancelled
    } else {
        StopReason::EndTurn
    }
}

/// The turn in `audit.jsonl`, as the terminal agent writes it, with the trial's facts (the
/// session's side, who judged it, a switch or an override), so a trial reads both fronts from
/// one log. Only when a turn reached the engine; never fails the turn.
fn record_audit(dir: &std::path::Path, typed: &str, report: &kael_embed::TurnReport, elapsed: std::time::Duration, trial: TrialFacts) {
    let Some(state) = state_dir() else { return };
    let now_ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
    record_trial_turn_in_audit_log(&state, now_ms, &dir.display().to_string(), Surface::Acp, typed, report, elapsed.as_millis() as u64, trial);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(line: &str) -> Option<String> {
        let (tx, mut rx) = mpsc::unbounded_channel();
        handle(line, &Peer::new(tx), &Sessions::default(), &mut JoinSet::new());
        rx.try_recv().ok()
    }

    #[test]
    fn initialize_offers_version_one_and_only_what_works() {
        let reply = ask(r#"{"jsonrpc":"2.0","id":0,"method":"initialize","params":{"protocolVersion":1}}"#).unwrap_or_default();
        assert!(reply.contains(r#""protocolVersion":1"#) && reply.contains(r#""loadSession":false"#), "{reply}");
        assert!(reply.contains(r#""image":false"#) && reply.contains(r#""authMethods":[]"#), "{reply}");
    }

    #[test]
    fn unknown_methods_and_sessions_are_errors_and_junk_is_ignored() {
        let unknown = ask(r#"{"jsonrpc":"2.0","id":"a","method":"session/load","params":{}}"#).unwrap_or_default();
        assert!(unknown.contains("-32601") && unknown.contains(r#""id":"a""#), "{unknown}");
        let lost = ask(r#"{"jsonrpc":"2.0","id":2,"method":"session/prompt","params":{"sessionId":"x","prompt":[{"type":"text","text":"hi"}]}}"#);
        assert!(lost.unwrap_or_default().contains("-32602"));
        assert_eq!(ask("not json"), None);
        assert_eq!(ask(r#"{"jsonrpc":"2.0","method":"session/cancel","params":{"sessionId":"x"}}"#), None);
    }

    #[test]
    fn a_linked_file_joins_the_prompt_but_not_what_routing_reads() {
        let blocks: Vec<PromptBlock> = serde_json::from_str(
            r#"[{"type":"text","text":"use codex"},{"type":"resource_link","uri":"file:///w/a.rs","name":"a.rs"},{"type":"audio","data":""}]"#,
        )
        .unwrap_or_default();
        assert_eq!(text_of(&blocks), ("use codex".to_string(), "use codex\n@/w/a.rs".to_string()));
    }

    #[test]
    fn carried_compaction_note_prepends_with_notes_separator() {
        assert_eq!(with_carry(&[], "hello"), "hello");
        let note = Engine::compact_note("the summary");
        let combined = with_carry(&[note], "next question");
        assert!(combined.starts_with("Summary of our conversation so far"));
        assert!(combined.ends_with("\n\n---\n\nnext question"));
    }
}
