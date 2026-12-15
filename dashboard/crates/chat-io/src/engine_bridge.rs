//! Engine boundary for the coding-agent chat tab: the ONLY file in `jev-chat-io`
//! that imports the engine facade (`workspace.rs` reaches it through here).

use jev_chat_core::ipc::{
    ChatCatalogModel, ChatDecision, ChatEdit, ChatElicitationAction, ChatElicitationField,
    ChatElicitationPrompt, ChatElicitationReply, ChatEvent, ChatFieldKind, ChatHistoryEntry,
    ChatHistoryPage, ChatMessage, ChatMode, ChatPermissionPrompt, ChatPin, ChatProviderStatus,
    ChatRole, ChatRouteInfo, ChatSessionMark, ChatToolCall, ChatTurnStatus, ChatUsage,
};
use jev_engine as engine;

/// The engine's Settings › Workspace surface (MCP, skills, permissions), for `workspace.rs`.
pub use engine::workspace;
/// What a rewind would do, why one was refused, and what one did.
pub use engine::{RewindPreview, RewindRefused, RewindReport};
use jev_usage_core::ipc::CommandError;
use jev_usage_core::port::SourceId;
use jev_usage_core::provider::ProviderKey;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use tokio::sync::{broadcast, mpsc, oneshot};

/// The `ToolActivity` summary that carries the result of the tool row before it.
pub const TOOL_RESULT: &str = "Tool result";
/// The `ToolActivity` summary that carries the edit diff of the tool row before it.
pub const TOOL_EDIT: &str = "Tool edit";

/// Re-exported handle to the underlying engine.
pub type EngineHandle = engine::Engine;
/// Re-exported turn cancellation token.
pub type CancelToken = engine::Cancel;
/// Pending permission sender stored by request id.
pub type PermissionMap = Arc<Mutex<HashMap<String, oneshot::Sender<engine::Decision>>>>;
/// MCP server questions waiting for the person, by request id.
pub type ElicitationMap = Arc<Mutex<HashMap<String, PendingElicitation>>>;

/// An MCP server's question shown to the person: what was asked, to check the answer
/// against, and where the answer goes.
pub struct PendingElicitation {
    request: engine::ElicitationRequest,
    reply: oneshot::Sender<engine::ElicitationAnswer>,
}

/// The question as the UI shows it.
fn elicitation_prompt(request_id: String, req: &engine::ElicitationRequest) -> ChatElicitationPrompt {
    let (fields, url, unsupported) = match &req.kind {
        engine::ElicitationKind::Form(fields) => (fields.iter().map(form_field).collect(), None, None),
        engine::ElicitationKind::Url(url) => (Vec::new(), Some(url.clone()), None),
        engine::ElicitationKind::Unsupported(why) => (Vec::new(), None, Some(why.clone())),
    };
    ChatElicitationPrompt {
        request_id,
        server: req.server.clone(),
        message: req.message.clone(),
        fields,
        url,
        unsupported,
    }
}

fn form_field(field: &engine::ElicitationField) -> ChatElicitationField {
    let (kind, choices) = match &field.kind {
        engine::FieldKind::Text => (ChatFieldKind::Text, Vec::new()),
        engine::FieldKind::Choice(choices) => (ChatFieldKind::Choice, choices.clone()),
        engine::FieldKind::Boolean => (ChatFieldKind::Boolean, Vec::new()),
        engine::FieldKind::Integer => (ChatFieldKind::Integer, Vec::new()),
        engine::FieldKind::Number => (ChatFieldKind::Number, Vec::new()),
    };
    ChatElicitationField {
        name: field.name.clone(),
        title: field.title.clone(),
        description: field.description.clone(),
        required: field.required,
        kind,
        choices,
        default: field.default.clone(),
    }
}

/// The engine's answer to `req` for `reply`: each form value checked against its field (a
/// field left out counts as empty). The first value that does not fit is the error.
fn elicitation_answer(
    req: &engine::ElicitationRequest,
    reply: &ChatElicitationReply,
) -> Result<engine::ElicitationAnswer, String> {
    match reply.action {
        ChatElicitationAction::Decline => return Ok(engine::ElicitationAnswer::Decline),
        ChatElicitationAction::Cancel => return Ok(engine::ElicitationAnswer::Cancel),
        ChatElicitationAction::Accept => {}
    }
    let engine::ElicitationKind::Form(fields) = &req.kind else {
        return Ok(engine::ElicitationAnswer::Accept(Vec::new()));
    };
    let mut values = Vec::new();
    for field in fields {
        let text = reply
            .values
            .iter()
            .find(|v| v.name == field.name)
            .map_or("", |v| v.value.as_str());
        let parsed = field.parse(text).map_err(|e| format!("{}: {e}", field.title))?;
        if let Some(value) = parsed {
            values.push((field.name.clone(), value));
        }
    }
    Ok(engine::ElicitationAnswer::Accept(values))
}

/// Answers a pending MCP server question. `Ok(false)` when it is no longer waiting; an
/// error, with the question still waiting, when a value does not fit its field.
pub fn resolve_elicitation(
    pending: &ElicitationMap,
    reply: &ChatElicitationReply,
) -> Result<bool, String> {
    let mut guard = pending.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(waiting) = guard.get(&reply.request_id) else {
        return Ok(false);
    };
    let answer = elicitation_answer(&waiting.request, reply)?;
    let Some(waiting) = guard.remove(&reply.request_id) else {
        return Ok(false);
    };
    Ok(waiting.reply.send(answer).is_ok())
}

/// The change a file tool asks to make, as the approval's diff: Edit's old and new text,
/// MultiEdit's edits in order, Write's whole content as added lines. Other tools have none.
fn edit_preview(req: &engine::PermissionRequest) -> Option<ChatEdit> {
    let input = &req.input;
    let path = input.str_field("file_path")?.to_owned();
    let lines = |text: Option<&str>| -> Vec<String> {
        text.map_or_else(Vec::new, |t| t.lines().map(str::to_owned).collect())
    };
    let (removed, added) = match req.tool.as_str() {
        "Edit" => (lines(input.str_field("old_string")), lines(input.str_field("new_string"))),
        "MultiEdit" => {
            let edits = input.get("edits").map_or(&[][..], |v| v.items());
            (
                edits.iter().flat_map(|e| lines(e.str_field("old_string"))).collect(),
                edits.iter().flat_map(|e| lines(e.str_field("new_string"))).collect(),
            )
        }
        "Write" => (Vec::new(), lines(input.str_field("content"))),
        _ => return None,
    };
    Some(ChatEdit { path, removed, added })
}

/// Converts an engine `ProviderId` to a Flashboard `ProviderKey`.
pub fn to_provider_key(id: engine::ProviderId) -> ProviderKey {
    match id {
        engine::ProviderId::Claude => ProviderKey::Claude,
        engine::ProviderId::Codex => ProviderKey::Codex,
        engine::ProviderId::Gemini => ProviderKey::Antigravity,
        engine::ProviderId::Grok => ProviderKey::Grok,
        engine::ProviderId::DeepSeek => ProviderKey::DeepSeek,
    }
}

/// Converts a Flashboard `ProviderKey` to an engine `ProviderId` (the engine's Antigravity
/// keeps the variant name `Gemini`).
pub fn to_provider_id(key: ProviderKey) -> engine::ProviderId {
    match key {
        ProviderKey::Claude => engine::ProviderId::Claude,
        ProviderKey::Codex => engine::ProviderId::Codex,
        ProviderKey::Antigravity => engine::ProviderId::Gemini,
        ProviderKey::Grok => engine::ProviderId::Grok,
        ProviderKey::DeepSeek => engine::ProviderId::DeepSeek,
    }
}

/// Converts a UI `ChatMode` to engine `Mode`.
pub fn to_engine_mode(mode: ChatMode) -> engine::Mode {
    match mode {
        ChatMode::Ask => engine::Mode::Ask,
        ChatMode::Edit => engine::Mode::Edit,
        ChatMode::Plan => engine::Mode::Plan,
        ChatMode::Auto => engine::Mode::Auto,
    }
}

/// Converts a UI `ChatPin` to engine `Pin`.
pub fn to_engine_pin(pin: &ChatPin) -> engine::Pin {
    match pin {
        ChatPin::Auto => engine::Pin::Auto,
        ChatPin::Provider { provider } => engine::Pin::Provider(to_provider_id(*provider)),
        ChatPin::Model { provider, model } => {
            engine::Pin::Model(to_provider_id(*provider), model.clone())
        }
    }
}

/// Converts a UI `ChatDecision` to engine `Decision`.
pub fn to_engine_decision(decision: ChatDecision) -> engine::Decision {
    match decision {
        ChatDecision::Allow => engine::Decision::Allow,
        ChatDecision::AllowAlways => engine::Decision::AllowAlways,
        ChatDecision::Deny => engine::Decision::Deny {
            reason: String::from("Denied by user in Flashboard"),
        },
    }
}

/// Converts engine `TurnStatus` to IPC `ChatTurnStatus`.
pub fn to_chat_status(status: engine::TurnStatus) -> ChatTurnStatus {
    match status {
        engine::TurnStatus::Answered => ChatTurnStatus::Answered,
        engine::TurnStatus::Failed => ChatTurnStatus::Failed,
        engine::TurnStatus::Cancelled => ChatTurnStatus::Cancelled,
        engine::TurnStatus::NoRoute => ChatTurnStatus::NoRoute,
    }
}

/// Result of building a desktop engine for a workspace.
pub struct BuiltEngine {
    /// Configured engine.
    pub engine: EngineHandle,
    /// Whether `JEV_API_KEY` / `TYPESAFE_API_KEY` was detected.
    pub jev_key_present: bool,
}

/// Builds a full multi-provider interactive coding `Engine` rooted at `dir`.
pub async fn build_engine(
    dir: PathBuf,
    mode: ChatMode,
    orchestrate: bool,
    pin: &ChatPin,
    routing_enabled: bool,
) -> BuiltEngine {
    let built = engine::build_desktop_engine(
        dir,
        to_engine_mode(mode),
        orchestrate,
        to_engine_pin(pin),
        routing_enabled,
    )
    .await;
    BuiltEngine {
        engine: built.engine,
        jev_key_present: built.jev_key_present,
    }
}

fn to_entry(c: engine::SavedChat, current: Option<&Path>) -> ChatHistoryEntry {
    ChatHistoryEntry {
        current: current.is_some_and(|p| p == c.path),
        path: c.path.to_string_lossy().into_owned(),
        project: c.project.to_string_lossy().into_owned(),
        title: crate::attachments::typed_title(&c.title),
        saved_ms: c.saved_ms,
        turns: u32::try_from(c.turns).unwrap_or(u32::MAX),
        providers: c.providers.into_iter().map(to_provider_key).collect(),
        pinned: c.pinned,
        tags: c.tags,
        archived: c.archived,
    }
}

/// One page of the saved sessions of every folder (the session database the terminal
/// shares), marking `current`: newest first with the pinned ones on the first page, or with
/// a `query`, the sessions whose words match it, best match first.
pub fn history_page(
    current: Option<&Path>,
    query: Option<&str>,
    cursor: Option<&str>,
    limit: usize,
) -> ChatHistoryPage {
    let page = match query.map(str::trim).filter(|q| !q.is_empty()) {
        None => engine::chat_page(cursor, limit),
        Some(q) => engine::search_page(q, cursor, limit),
    };
    ChatHistoryPage {
        entries: page
            .chats
            .into_iter()
            .map(|c| to_entry(c, current))
            .collect(),
        next_cursor: page.next,
    }
}

/// The archived sessions, newest first, marking `current`.
pub fn archived_history(current: Option<&Path>, limit: usize) -> ChatHistoryPage {
    let page = engine::archived_page(limit);
    ChatHistoryPage {
        entries: page.chats.into_iter().map(|c| to_entry(c, current)).collect(),
        next_cursor: None,
    }
}

/// Pins, archives or tags the saved session `key` in the session store the terminal shares.
pub fn mark_session(key: &Path, mark: &ChatSessionMark) -> Result<(), String> {
    let mark = match mark {
        ChatSessionMark::Pin { on } => engine::Mark::Pin(*on),
        ChatSessionMark::Archive { on } => engine::Mark::Archive(*on),
        ChatSessionMark::Tag { tag } => engine::Mark::Tag(tag.clone()),
        ChatSessionMark::Untag { tag } => engine::Mark::Untag(tag.clone()),
    };
    engine::mark_chat(key, &mark)
}

/// The history entry of the session saved under `key`.
pub fn history_entry(key: &Path) -> Option<ChatHistoryEntry> {
    engine::saved_chat(key).map(|c| to_entry(c, None))
}

/// The engine's state folder (sessions, logs; attachments are staged under it).
pub fn state_dir() -> Option<PathBuf> {
    engine::state_dir()
}

/// What the engine's open session saves to.
pub fn session_path(eng: &EngineHandle) -> Option<String> {
    eng.session_path().map(|p| p.to_string_lossy().into_owned())
}

/// Loads the saved session `path` into `eng`, whose folder is the session's, or, when
/// `moved`, the folder it carries on in because its own is gone (its worktree was removed).
/// Saving continues it in place; if another program (the terminal) saves it in the meantime,
/// the engine carries on under a new key instead of overwriting those turns.
pub fn resume_session(eng: &mut EngineHandle, path: &Path, moved: bool) -> Result<(), CommandError> {
    let resumed = if moved { eng.resume_moved(path) } else { eng.resume_from(path) };
    resumed.map(|_| ()).map_err(|_| CommandError::Io)
}

/// The open session's turns as transcript entries, numbered by `next_id`.
pub fn transcript(eng: &EngineHandle, next_id: impl FnMut() -> u64) -> Vec<ChatMessage> {
    turn_messages(engine::saved_turns(eng), next_id).0
}

/// Where a message you sent starts in the engine's log: the logged turn a rewind to just
/// before it goes back to.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Logged {
    /// The message's id.
    pub message: u64,
    /// Its first logged turn, from 0.
    pub from: usize,
}

/// [`transcript`], and where each message you sent starts in the log.
pub fn transcript_logged(eng: &EngineHandle, next_id: impl FnMut() -> u64) -> (Vec<ChatMessage>, Vec<Logged>) {
    turn_messages(engine::saved_turns(eng), next_id)
}

/// How many turns the engine's log holds: where the next turn starts.
pub fn logged_turns(eng: &EngineHandle) -> usize {
    eng.sessions.turns()
}

/// Saved turns as the messages they were shown as: each keeps the time it was sent, how long
/// it took and its route line when the save has them, and a user message shows what was
/// typed and attached, not the file list the model was given to read.
/// Notes kept for the models (an undo) are not turns, and are left out.
fn turn_messages(turns: Vec<engine::SavedTurn>, mut next_id: impl FnMut() -> u64) -> (Vec<ChatMessage>, Vec<Logged>) {
    let mut out = Vec::new();
    let mut logged = Vec::new();
    for (from, turn) in turns.into_iter().enumerate() {
        if turn.note {
            continue;
        }
        let shown = turn.shown;
        let at_ms = (shown.asked_ms > 0).then_some(shown.asked_ms);
        let (typed, attachments) = crate::attachments::decompose(turn.prompt.trim());
        if !typed.is_empty() || !attachments.is_empty() {
            let id = next_id();
            logged.push(Logged { message: id, from });
            out.push(ChatMessage {
                id,
                role: ChatRole::User,
                content: typed,
                provider: None,
                model: None,
                route_reason: None,
                tool_calls: Vec::new(),
                thinking: None,
                changed_files: Vec::new(),
                status: ChatTurnStatus::Answered,
                usage: None,
                attachments,
                at_ms,
                took_ms: None,
            });
        }
        out.push(ChatMessage {
            id: next_id(),
            role: ChatRole::Assistant,
            content: turn.reply,
            provider: Some(to_provider_key(turn.provider)),
            model: (!turn.model.is_empty()).then_some(turn.model),
            route_reason: (!shown.route.is_empty()).then_some(shown.route),
            tool_calls: shown_tools(turn.tools, &shown.steps),
            thinking: (!shown.thinking.trim().is_empty()).then(|| shown.thinking.clone()),
            changed_files: Vec::new(),
            status: if turn.ok {
                ChatTurnStatus::Answered
            } else {
                ChatTurnStatus::Failed
            },
            usage: None,
            attachments: Vec::new(),
            at_ms,
            took_ms: at_ms.map(|_| shown.took_ms),
        });
    }
    (out, logged)
}

/// A saved turn's tool calls as they were shown: each with whether it worked, a line of what
/// it returned and its edit, where the save kept them (older saves have the summaries only).
fn shown_tools(summaries: Vec<String>, steps: &[engine::ShownStep]) -> Vec<ChatToolCall> {
    summaries
        .into_iter()
        .enumerate()
        .map(|(i, summary)| {
            let step = steps.get(i);
            ChatToolCall {
                summary,
                ok: step.and_then(|s| s.ok),
                output_preview: step.map(|s| s.preview.clone()).filter(|p| !p.is_empty()),
                edit: step.and_then(|s| s.edit.as_ref()).map(|e| ChatEdit {
                    path: e.path.clone(),
                    removed: e.removed.clone(),
                    added: e.added.clone(),
                }),
            }
        })
        .collect()
}

/// The person names the open session, or with `None` takes the name away so it is named
/// automatically again. Saved at once.
pub fn rename_session(eng: &mut EngineHandle, name: Option<&str>) {
    engine::name_session(eng, name);
}

/// What the open session is called right now: the person's name, a model's, or the one its
/// first message gave it. `None` before the first message.
pub fn session_name(eng: &EngineHandle) -> Option<String> {
    eng.sessions.name().map(String::from)
}

/// After a turn: let a cheap model name the session if it still wants a name (see
/// `Engine::name_session`). The new name, when it got one; it is already saved.
pub async fn name_session_automatically(eng: &mut EngineHandle) -> Option<String> {
    if !eng.wants_session_name() {
        return None;
    }
    match eng.name_session().await {
        engine::Naming::Named(name) => Some(name),
        _ => None,
    }
}

/// Reads provider availability from the engine runtime.
pub fn provider_statuses(eng: &EngineHandle) -> Vec<ChatProviderStatus> {
    engine::provider_readiness(eng)
        .into_iter()
        .map(|p| ChatProviderStatus {
            provider: to_provider_key(p.provider),
            ready: p.ready,
            detail: p.detail,
            plan: p.plan,
        })
        .collect()
}

/// Lists all catalog models for UI selection.
pub fn catalog_models() -> Vec<ChatCatalogModel> {
    engine::catalog_models()
        .into_iter()
        .map(|(provider, id)| ChatCatalogModel {
            provider: to_provider_key(provider),
            id: id.to_owned(),
        })
        .collect()
}

/// Extracts summarized report fields after a turn completes.
pub struct TurnSummary {
    /// Terminal turn status.
    pub status: ChatTurnStatus,
    /// Answer text (or error message if not answered).
    pub text: String,
    /// Provider that answered or failed last.
    pub provider: Option<ProviderKey>,
    /// Model id.
    pub model: Option<String>,
    /// Files modified in the workspace.
    pub changed_files: Vec<String>,
    /// Token usage counts, when reported.
    pub usage: Option<ChatUsage>,
}

/// Summarizes an engine `TurnReport` into IPC-friendly fields.
pub fn summarize_report(report: &engine::TurnReport) -> TurnSummary {
    let status = to_chat_status(report.status);
    let text = if matches!(status, ChatTurnStatus::Answered) {
        report.text.clone()
    } else if !report.message.is_empty() {
        report.message.clone()
    } else {
        String::from("Turn did not produce an answer.")
    };
    let changed_files = report
        .changes
        .as_ref()
        .map(|cs| cs.files.iter().map(|f| f.path.clone()).collect())
        .unwrap_or_default();
    let context_window = report
        .usage
        .as_ref()
        .and_then(|u| u.window_tokens.map(u64::from))
        .or_else(|| {
            report
                .provider
                .zip(report.model.as_deref())
                .and_then(|(provider, model)| engine::model_context_window(provider, model))
        });
    let usage = report.usage.as_ref().map(|u| ChatUsage {
        input_tokens: u.input_tokens,
        output_tokens: u.output_tokens,
        cache_read_tokens: u.cached_input_tokens,
        context_tokens: u.context_tokens,
        context_window,
    });
    TurnSummary {
        status,
        text,
        provider: report.provider.map(to_provider_key),
        model: report.model.clone(),
        changed_files,
        usage,
    }
}

/// Runs a cancellable turn and forwards `Ui` events to the desktop UI.
pub async fn run_turn(
    eng: &mut EngineHandle,
    prompt: &str,
    ui: &mut DesktopChatUi,
    cancel: &CancelToken,
) -> TurnSummary {
    eng.read_prompt_route(prompt);
    eng.name_from_first_message(prompt);
    let report = eng.run_cancellable(prompt, ui, cancel).await;
    summarize_report(&report)
}

/// Shared callback state updated by `DesktopChatUi` during a live turn.
pub trait ChatSink: Send + Sync {
    /// Records and broadcasts a `ChatEvent`.
    fn emit(&self, event: ChatEvent);
}

/// Implements `jev_turn::application::ports::Ui` for Flashboard's integrated chat tab.
pub struct DesktopChatUi {
    sink: Arc<dyn ChatSink>,
    pending_perms: PermissionMap,
    /// Where MCP server questions wait for the person; `None` for a UI that cannot show
    /// them, which declines them at once (the engine's default).
    elicitations: Option<ElicitationMap>,
    usage_signal: Option<mpsc::Sender<SourceId>>,
    next_perm_seq: u64,
    pieces: AnswerPieces,
}

/// Where the streamed answer stands: a piece the model finished (a tool call or its whole
/// message came after it) gets a paragraph break before the next one, so the pieces of an
/// answer written around tool calls never run together.
#[derive(Default)]
struct AnswerPieces {
    wrote: bool,
    ended: bool,
}

impl AnswerPieces {
    /// `chunk` as it should be appended to the streamed answer.
    fn next(&mut self, chunk: &str) -> String {
        let text = if self.ended {
            format!("{}{chunk}", engine::PIECE_BREAK)
        } else {
            chunk.to_owned()
        };
        self.wrote = true;
        self.ended = false;
        text
    }

    fn end(&mut self) {
        self.ended = self.wrote;
    }
}

impl DesktopChatUi {
    /// Creates a UI adapter forwarding events to `sink`, storing pending permission
    /// resolvers in `pending_perms`, and optionally signalling `usage_signal`.
    pub fn new(
        sink: Arc<dyn ChatSink>,
        pending_perms: PermissionMap,
        usage_signal: Option<mpsc::Sender<SourceId>>,
    ) -> Self {
        Self {
            sink,
            pending_perms,
            elicitations: None,
            usage_signal,
            next_perm_seq: 0,
            pieces: AnswerPieces::default(),
        }
    }

    /// Show MCP server questions to the person, keeping them in `pending` until answered
    /// (see [`resolve_elicitation`]).
    #[must_use]
    pub fn with_elicitations(mut self, pending: ElicitationMap) -> Self {
        self.elicitations = Some(pending);
        self
    }

    fn signal_usage(&self) {
        if let Some(tx) = &self.usage_signal {
            let _ = tx.try_send(SourceId::ClaudeGatewayLog);
        }
    }
    fn emit_failover(&mut self, will_retry: bool, text: &str) {
        if will_retry {
            self.pieces = AnswerPieces::default();
            self.sink.emit(ChatEvent::AttemptReset);
        } else {
            self.pieces.end();
        }
        self.sink.emit(ChatEvent::Note {
            line: text.to_owned(),
        });
    }
}

impl engine::Ui for DesktopChatUi {
    fn route(&mut self, line: &str) {
        self.sink.emit(ChatEvent::Note {
            line: line.to_owned(),
        });
    }

    fn route_facts(&mut self, facts: &engine::RouteFacts) {
        let provider = facts
            .provider
            .parse::<engine::ProviderId>()
            .map_or(ProviderKey::Claude, to_provider_key);
        self.sink.emit(ChatEvent::RouteChosen {
            route: ChatRouteInfo {
                provider,
                model: facts.model.clone(),
                task: facts.task.clone(),
                reason: facts.reason.clone(),
                switched_provider: facts.switched_provider,
            },
        });
    }

    fn event(&mut self, e: &engine::Event) {
        match e {
            engine::Event::TextDelta(chunk) => {
                self.sink.emit(ChatEvent::TextDelta {
                    text: self.pieces.next(chunk),
                });
            }
            engine::Event::Text(_) => self.pieces.end(),
            engine::Event::Thinking(chunk) => {
                self.sink.emit(ChatEvent::ThinkingDelta {
                    text: chunk.clone(),
                });
            }
            engine::Event::Tool(summary) => {
                self.pieces.end();
                self.sink.emit(ChatEvent::ToolActivity {
                    tool: ChatToolCall {
                        summary: summary.clone(),
                        ok: None,
                        output_preview: None,
                        edit: None,
                    },
                });
            }
            engine::Event::ToolResult { ok, text, .. } => {
                let preview: String = text.chars().take(240).collect();
                self.sink.emit(ChatEvent::ToolActivity {
                    tool: ChatToolCall {
                        summary: String::from(TOOL_RESULT),
                        ok: Some(*ok),
                        output_preview: (!preview.is_empty()).then_some(preview),
                        edit: None,
                    },
                });
            }
            engine::Event::Edit {
                path,
                removed,
                added,
            } => {
                self.sink.emit(ChatEvent::ToolActivity {
                    tool: ChatToolCall {
                        summary: String::from(TOOL_EDIT),
                        ok: None,
                        output_preview: None,
                        edit: Some(ChatEdit {
                            path: path.clone(),
                            removed: removed.clone(),
                            added: added.clone(),
                        }),
                    },
                });
            }
            engine::Event::Hint(text) => {
                self.sink.emit(ChatEvent::Note { line: text.clone() });
            }
            engine::Event::Plan(_) | engine::Event::Finished(_) => {
                self.signal_usage();
            }
            engine::Event::Failed { message } => {
                self.sink.emit(ChatEvent::Note {
                    line: message.clone(),
                });
            }
            engine::Event::Steered(_)
            | engine::Event::ModelSwap(_)
            | engine::Event::PermissionRequest(_)
            | engine::Event::ElicitationRequest(_)
            | engine::Event::QuestionRequest(_)
            | engine::Event::PermissionWithdrawn { .. } => {}
        }
    }

    fn note(&mut self, line: &str) {
        for part in line.lines().filter(|l| !l.trim().is_empty()) {
            self.sink.emit(ChatEvent::Note {
                line: part.to_owned(),
            });
        }
    }

    fn failover(&mut self, f: &engine::Failover) {
        self.emit_failover(f.will_retry, f.text);
    }

    fn no_route(&mut self, _info: &engine::NoRouteInfo, text: &str) {
        self.sink.emit(ChatEvent::Note {
            line: text.to_owned(),
        });
    }

    fn cancelled(&mut self, text: &str) {
        if !text.trim().is_empty() {
            self.sink.emit(ChatEvent::Note {
                line: text.to_owned(),
            });
        }
    }

    fn ask_permission(
        &mut self,
        req: &engine::PermissionRequest,
        offer: &engine::Offer,
    ) -> engine::Answer {
        self.next_perm_seq = self.next_perm_seq.saturating_add(1);
        let request_id = format!("perm_{}_{}", self.next_perm_seq, req.id);
        let (tx, rx) = oneshot::channel::<engine::Decision>();
        {
            let mut guard = self
                .pending_perms
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            guard.insert(request_id.clone(), tx);
        }
        let (can_always, always_label) = match offer {
            Ok(always) => (true, Some(always.label())),
            Err(_) => (false, None),
        };
        let prompt = ChatPermissionPrompt {
            request_id: request_id.clone(),
            tool: req.tool.clone(),
            summary: req.summary.clone(),
            blocked_path: req.blocked_path.clone(),
            can_always,
            always_label,
            edit: edit_preview(req),
        };
        self.sink.emit(ChatEvent::PermissionRequested { prompt });
        let map = Arc::clone(&self.pending_perms);
        let sink = Arc::clone(&self.sink);
        Box::pin(async move {
            let answer = rx.await.ok();
            {
                let mut guard = map.lock().unwrap_or_else(PoisonError::into_inner);
                guard.remove(&request_id);
            }
            sink.emit(ChatEvent::PermissionCleared { request_id });
            answer
        })
    }

    fn elicit(&mut self, req: &engine::ElicitationRequest) -> engine::ElicitationReply {
        let Some(map) = self.elicitations.clone() else {
            return Box::pin(std::future::ready(engine::ElicitationAnswer::Cancel));
        };
        self.next_perm_seq = self.next_perm_seq.saturating_add(1);
        let request_id = format!("elicit_{}_{}", self.next_perm_seq, req.id);
        let (reply, rx) = oneshot::channel::<engine::ElicitationAnswer>();
        map.lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(request_id.clone(), PendingElicitation { request: req.clone(), reply });
        self.sink.emit(ChatEvent::ElicitationRequested {
            prompt: elicitation_prompt(request_id.clone(), req),
        });
        let sink = Arc::clone(&self.sink);
        Box::pin(async move {
            let answer = rx.await.unwrap_or(engine::ElicitationAnswer::Cancel);
            map.lock().unwrap_or_else(PoisonError::into_inner).remove(&request_id);
            sink.emit(ChatEvent::ElicitationCleared { request_id });
            answer
        })
    }

    fn elicitation_withdrawn(&mut self, req: &engine::ElicitationRequest) {
        let Some(map) = &self.elicitations else { return };
        let suffix = format!("_{}", req.id);
        let removed: Vec<String> = {
            let mut guard = map.lock().unwrap_or_else(PoisonError::into_inner);
            let keys: Vec<String> = guard.keys().filter(|k| k.ends_with(&suffix)).cloned().collect();
            for key in &keys {
                guard.remove(key);
            }
            keys
        };
        for request_id in removed {
            self.sink.emit(ChatEvent::ElicitationCleared { request_id });
        }
    }

    fn permission_settled(&mut self, req: &engine::PermissionRequest, settled: &engine::Settled) {
        if let engine::Settled::NotSaved(err) = settled {
            self.sink.emit(ChatEvent::Note {
                line: format!("[permissions] {}: {err}; allowed once", req.tool),
            });
        }
    }

    fn permission_withdrawn(&mut self, req: &engine::PermissionRequest) {
        let mut removed = Vec::new();
        {
            let mut guard = self
                .pending_perms
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            let suffix = format!("_{}", req.id);
            let keys: Vec<String> = guard
                .keys()
                .filter(|k| k.ends_with(&suffix))
                .cloned()
                .collect();
            for key in keys {
                guard.remove(&key);
                removed.push(key);
            }
        }
        for request_id in removed {
            self.sink.emit(ChatEvent::PermissionCleared { request_id });
        }
    }
}

/// Resolves a pending permission request by `request_id`. Returns `true` if found.
pub fn resolve_permission(
    pending_perms: &PermissionMap,
    request_id: &str,
    decision: ChatDecision,
) -> bool {
    let tx = {
        let mut guard = pending_perms.lock().unwrap_or_else(PoisonError::into_inner);
        guard.remove(request_id)
    };
    match tx {
        Some(sender) => sender.send(to_engine_decision(decision)).is_ok(),
        None => false,
    }
}

/// Subscribes a `broadcast::Sender<ChatEvent>` for typed downstream listeners.
pub fn subscribe_channel(tx: &broadcast::Sender<ChatEvent>) -> broadcast::Receiver<ChatEvent> {
    tx.subscribe()
}

#[cfg(test)]
#[allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::as_conversions,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]
mod tests {
    use super::*;

    struct RecordingSink {
        events: Mutex<Vec<ChatEvent>>,
    }

    impl RecordingSink {
        fn new() -> Self {
            Self {
                events: Mutex::new(Vec::new()),
            }
        }

        fn take(&self) -> Vec<ChatEvent> {
            std::mem::take(&mut *self.events.lock().unwrap())
        }
    }

    impl ChatSink for RecordingSink {
        fn emit(&self, event: ChatEvent) {
            self.events.lock().unwrap().push(event);
        }
    }

    #[test]
    fn permission_map_resolves_and_drops_unknown() {
        let map: PermissionMap = Arc::new(Mutex::new(HashMap::new()));
        let (tx, rx) = oneshot::channel();
        map.lock().unwrap().insert("req_1".to_owned(), tx);

        assert!(resolve_permission(&map, "req_1", ChatDecision::AllowAlways));
        assert!(!resolve_permission(&map, "req_1", ChatDecision::Deny));
        assert_eq!(rx.blocking_recv().unwrap(), engine::Decision::AllowAlways);
    }

    fn elicitation(kind: engine::ElicitationKind) -> engine::ElicitationRequest {
        engine::ElicitationRequest {
            id: "7".to_owned(),
            server: "deploy".to_owned(),
            message: "Which app?".to_owned(),
            kind,
        }
    }

    fn port_field() -> engine::ElicitationField {
        engine::ElicitationField {
            name: "port".to_owned(),
            title: "Port".to_owned(),
            description: String::new(),
            required: true,
            kind: engine::FieldKind::Integer,
            default: String::new(),
            min: Some(1.0),
            max: None,
            min_length: None,
            max_length: None,
        }
    }

    fn reply(request_id: &str, action: ChatElicitationAction, port: &str) -> ChatElicitationReply {
        ChatElicitationReply {
            request_id: request_id.to_owned(),
            action,
            values: vec![jev_chat_core::ipc::ChatElicitationValue {
                name: "port".to_owned(),
                value: port.to_owned(),
            }],
        }
    }

    #[test]
    fn a_ui_that_cannot_show_mcp_questions_declines_them_without_waiting() {
        use engine::Ui;
        let sink = Arc::new(RecordingSink::new());
        let mut ui = DesktopChatUi::new(sink.clone(), Arc::new(Mutex::new(HashMap::new())), None);
        let answer = block_on(ui.elicit(&elicitation(engine::ElicitationKind::Url("https://x".to_owned()))));
        assert_eq!(answer, engine::ElicitationAnswer::Cancel);
        assert!(sink.take().is_empty(), "nothing is shown that nobody can answer");
    }

    #[test]
    fn an_mcp_form_is_shown_checked_and_answered_once() {
        use engine::Ui;
        let sink = Arc::new(RecordingSink::new());
        let pending: ElicitationMap = Arc::new(Mutex::new(HashMap::new()));
        let mut ui = DesktopChatUi::new(sink.clone(), Arc::new(Mutex::new(HashMap::new())), None)
            .with_elicitations(Arc::clone(&pending));
        let asked = ui.elicit(&elicitation(engine::ElicitationKind::Form(vec![port_field()])));
        let events = sink.take();
        let [ChatEvent::ElicitationRequested { prompt }] = events.as_slice() else {
            panic!("{events:?}")
        };
        assert_eq!((prompt.server.as_str(), prompt.message.as_str()), ("deploy", "Which app?"));
        assert_eq!(prompt.fields[0].kind, ChatFieldKind::Integer);
        assert!(prompt.fields[0].required);
        let id = prompt.request_id.clone();

        let wrong = resolve_elicitation(&pending, &reply(&id, ChatElicitationAction::Accept, "eighty"));
        assert!(wrong.is_err_and(|e| e.starts_with("Port")), "a value that does not fit is refused");
        assert!(pending.lock().unwrap().contains_key(&id), "and the question keeps waiting");
        assert_eq!(resolve_elicitation(&pending, &reply(&id, ChatElicitationAction::Accept, "8080")), Ok(true));
        assert_eq!(resolve_elicitation(&pending, &reply(&id, ChatElicitationAction::Accept, "8080")), Ok(false), "answered once");

        let answer = block_on(asked);
        assert_eq!(answer, engine::ElicitationAnswer::Accept(vec![("port".to_owned(), engine::ElicitationValue::Integer(8080))]));
        assert!(matches!(sink.take().as_slice(), [ChatEvent::ElicitationCleared { request_id }] if *request_id == id));
    }

    #[test]
    fn a_declined_or_withdrawn_mcp_question_leaves_the_screen() {
        use engine::Ui;
        let sink = Arc::new(RecordingSink::new());
        let pending: ElicitationMap = Arc::new(Mutex::new(HashMap::new()));
        let mut ui = DesktopChatUi::new(sink.clone(), Arc::new(Mutex::new(HashMap::new())), None)
            .with_elicitations(Arc::clone(&pending));
        let req = elicitation(engine::ElicitationKind::Form(vec![port_field()]));
        let asked = ui.elicit(&req);
        let id = match sink.take().as_slice() {
            [ChatEvent::ElicitationRequested { prompt }] => prompt.request_id.clone(),
            other => panic!("{other:?}"),
        };
        assert_eq!(resolve_elicitation(&pending, &reply(&id, ChatElicitationAction::Decline, "")), Ok(true));
        assert_eq!(block_on(asked), engine::ElicitationAnswer::Decline);
        sink.take();

        drop(ui.elicit(&req));
        sink.take();
        ui.elicitation_withdrawn(&req);
        assert!(pending.lock().unwrap().is_empty());
        assert!(matches!(sink.take().as_slice(), [ChatEvent::ElicitationCleared { .. }]));
    }

    /// Run a future that needs no runtime to completion.
    fn block_on<T>(future: std::pin::Pin<Box<dyn std::future::Future<Output = T> + Send + '_>>) -> T {
        tokio::runtime::Builder::new_current_thread().build().unwrap().block_on(future)
    }

    #[test]
    fn desktop_ui_forwards_text_tools_and_notes() {
        use engine::Ui;

        let sink = Arc::new(RecordingSink::new());
        let map: PermissionMap = Arc::new(Mutex::new(HashMap::new()));
        let mut ui = DesktopChatUi::new(sink.clone(), map, None);

        ui.route("routed line");
        ui.event(&engine::Event::TextDelta("hello".to_owned()));
        ui.event(&engine::Event::Tool("Bash cargo check".to_owned()));
        ui.event(&engine::Event::ToolResult {
            ok: true,
            text: "done".to_owned(),
            exit: Some(0),
        });
        ui.note("line 1\n\nline 2");

        let recorded = sink.take();
        assert_eq!(recorded.len(), 6);
        assert!(matches!(&recorded[0], ChatEvent::Note { line } if line == "routed line"));
        assert!(matches!(&recorded[1], ChatEvent::TextDelta { text } if text == "hello"));
        assert!(
            matches!(&recorded[2], ChatEvent::ToolActivity { tool } if tool.summary == "Bash cargo check")
        );
        assert!(matches!(&recorded[3], ChatEvent::ToolActivity { tool } if tool.ok == Some(true)));
        assert!(matches!(&recorded[4], ChatEvent::Note { line } if line == "line 1"));
        assert!(matches!(&recorded[5], ChatEvent::Note { line } if line == "line 2"));
    }

    #[test]
    fn answer_pieces_around_a_tool_call_stream_as_separate_paragraphs() {
        use engine::Ui;

        let sink = Arc::new(RecordingSink::new());
        let map: PermissionMap = Arc::new(Mutex::new(HashMap::new()));
        let mut ui = DesktopChatUi::new(sink.clone(), map, None);

        ui.event(&engine::Event::TextDelta("Let me check ".to_owned()));
        ui.event(&engine::Event::TextDelta("the format:".to_owned()));
        ui.event(&engine::Event::Tool("Read CHANGELOG.md".to_owned()));
        ui.event(&engine::Event::TextDelta("It builds.".to_owned()));
        ui.event(&engine::Event::Text("It builds.".to_owned()));
        ui.event(&engine::Event::TextDelta("Done.".to_owned()));

        let streamed: String = sink
            .take()
            .into_iter()
            .filter_map(|e| match e {
                ChatEvent::TextDelta { text } => Some(text),
                _ => None,
            })
            .collect();
        assert_eq!(streamed, "Let me check the format:\n\nIt builds.\n\nDone.");
    }

    #[test]
    fn retrying_failover_emits_attempt_reset_before_note_and_resets_pieces() {
        use engine::Ui;

        let sink = Arc::new(RecordingSink::new());
        let map: PermissionMap = Arc::new(Mutex::new(HashMap::new()));
        let mut ui = DesktopChatUi::new(sink.clone(), map, None);

        ui.event(&engine::Event::TextDelta("Third-party quota reached.".to_owned()));
        ui.emit_failover(
            true,
            "antigravity:claude-opus-5-5-high hit its limit: trying the next model (output of the failed attempt discarded)",
        );
        ui.event(&engine::Event::TextDelta("Fresh answer.".to_owned()));
        ui.emit_failover(false, "[error] final failure");

        let recorded = sink.take();
        assert_eq!(recorded.len(), 5);
        assert!(matches!(&recorded[0], ChatEvent::TextDelta { text } if text == "Third-party quota reached."));
        assert!(matches!(&recorded[1], ChatEvent::AttemptReset));
        assert!(matches!(&recorded[2], ChatEvent::Note { line } if line.contains("trying the next model")));
        assert!(matches!(&recorded[3], ChatEvent::TextDelta { text } if text == "Fresh answer."));
        assert!(matches!(&recorded[4], ChatEvent::Note { line } if line == "[error] final failure"));
    }

    fn saved(prompt: &str, shown: engine::TurnShown) -> engine::SavedTurn {
        engine::SavedTurn {
            prompt: prompt.into(),
            provider: engine::ProviderId::Claude,
            model: "sonnet".into(),
            reply: "Done.".into(),
            tools: Vec::new(),
            ok: true,
            shown,
            note: false,
        }
    }

    #[test]
    fn a_reopened_turn_keeps_its_time_how_long_it_took_and_its_route() {
        let shown = engine::TurnShown { asked_ms: 1_700_000_000_000, took_ms: 2_000, route: "Sonnet · code edit".into(), ..engine::TurnShown::default() };
        let mut n = 0;
        let msgs = turn_messages(vec![saved("fix it", shown)], || {
            n += 1;
            n
        }).0;
        assert_eq!(msgs[0].at_ms, Some(1_700_000_000_000));
        assert_eq!(msgs[1].at_ms, Some(1_700_000_000_000));
        assert_eq!(msgs[1].took_ms, Some(2_000));
        assert_eq!(msgs[1].route_reason.as_deref(), Some("Sonnet · code edit"));
        let old = turn_messages(vec![saved("fix it", engine::TurnShown::default())], || 1).0;
        assert_eq!((old[0].at_ms, old[1].took_ms, old[1].route_reason.clone()), (None, None, None));
    }

    #[test]
    fn a_reopened_turn_shows_its_thinking_results_and_edits_again() {
        let mut shown = engine::TurnShown::default();
        shown.think("Reading the tests first.");
        shown.call();
        shown.edit("src/todos.js", &["a".into()], &["b".into(), "c".into()]);
        shown.result(true, "Edited");
        shown.call();
        shown.result(false, "The user denied this edit.");
        let turn = engine::SavedTurn { tools: vec!["Edit src/todos.js".into(), "Edit src/app.js".into(), "Read README.md".into()], ..saved("fix it", shown) };
        let msgs = turn_messages(vec![turn], || 1).0;
        let answer = &msgs[1];
        assert_eq!(answer.thinking.as_deref(), Some("Reading the tests first."));
        let edit = answer.tool_calls[0].edit.as_ref().unwrap();
        assert_eq!((edit.removed.len(), edit.added.len(), answer.tool_calls[0].ok), (1, 2, Some(true)));
        assert_eq!((answer.tool_calls[1].ok, answer.tool_calls[1].output_preview.as_deref()), (Some(false), Some("The user denied this edit.")));
        assert_eq!((answer.tool_calls[2].ok, answer.tool_calls[2].edit.is_none()), (None, true), "an older save's call keeps its summary");
    }

    #[test]
    fn a_reopened_message_shows_what_was_typed_not_the_files_the_model_was_given() {
        let prompt = "look at @app.js\n\nAttached files (read them at these paths):\n- /tmp/w/src/app.js";
        let msgs = turn_messages(vec![saved(prompt, engine::TurnShown::default())], || 1).0;
        assert_eq!(msgs[0].content, "look at @app.js");
        assert_eq!(msgs[0].attachments.len(), 1);
        assert_eq!(msgs[0].attachments[0].path, "/tmp/w/src/app.js");
    }

    #[test]
    fn an_undo_note_is_not_a_turn_and_each_message_knows_where_it_starts_in_the_log() {
        let note = engine::SavedTurn { prompt: "/undo".into(), note: true, ..saved("/undo", engine::TurnShown::default()) };
        let mut n = 0;
        let (msgs, logged) = turn_messages(vec![saved("one", engine::TurnShown::default()), note, saved("two", engine::TurnShown::default())], || {
            n += 1;
            n
        });
        assert_eq!(msgs.iter().filter(|m| m.role == ChatRole::User).map(|m| m.content.as_str()).collect::<Vec<_>>(), ["one", "two"]);
        assert_eq!(logged, [Logged { message: 1, from: 0 }, Logged { message: 3, from: 2 }]);
    }
}
