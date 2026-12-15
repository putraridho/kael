//! Stateful coding-agent chat service for Flashboard's integrated Chat tab.

use crate::attachments::{self, MAX_PER_MESSAGE};
use crate::engine_bridge::{
    archived_history, build_engine, catalog_models, history_entry, history_page, mark_session,
    name_session_automatically, provider_statuses, rename_session, resolve_elicitation, resolve_permission, resume_session,
    logged_turns, run_turn, session_name, session_path, transcript_logged, CancelToken, ChatSink, DesktopChatUi, ElicitationMap,
    EngineHandle, PermissionMap, TOOL_EDIT, TOOL_RESULT,
};
use crate::settings::{ChoicesStore, PendingSettings};
use jev_chat_core::ipc::{
    ChatAttachResult, ChatAttachment, ChatBackgroundSession, ChatDirListing, ChatElicitationReply,
    ChatEvent, ChatHistoryEntry, ChatHistoryPage, ChatMessage, ChatMode, ChatPermissionReply, ChatPin,
    ChatQueuedMessage, ChatRole, ChatRouteInfo, ChatSessionMark, ChatSessionState, ChatToolCall, ChatTurnStatus,
};
use jev_usage_core::ipc::CommandError;
use jev_usage_core::port::SourceId;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use tokio::sync::{broadcast, mpsc, Mutex as AsyncMutex, OwnedMutexGuard};

mod rewind;
pub use crate::engine_bridge::{RewindPreview, RewindRefused, RewindReport};
pub use rewind::{RewindFailed, RewindFlags};

/// The most sessions one history page carries.
pub const HISTORY_PAGE_MAX: usize = 200;
/// The most messages that can wait for the running turn.
pub const QUEUE_MAX: usize = 20;
/// The most chats that can be kept open behind the front one (each runs its own engine).
pub const BACKGROUND_MAX: usize = 8;

/// The folder the chat opens in. A launch from Finder or the Dock starts in `/`, which is
/// never a project, so that (or no folder at all) falls back to the home folder. Inside a git
/// repository the chat opens at the repository root rather than the subfolder it was
/// started from (a dev run starts in `dashboard/native`).
pub fn default_workspace(cwd: Option<PathBuf>, home: Option<PathBuf>) -> PathBuf {
    let start = match cwd {
        Some(dir) if dir.parent().is_some() => dir,
        _ => return home.unwrap_or_else(|| PathBuf::from("/")),
    };
    start
        .ancestors()
        .take_while(|dir| Some(*dir) != home.as_deref())
        .find(|dir| dir.parent().is_some() && dir.join(".git").exists())
        .map_or_else(|| start.clone(), Path::to_path_buf)
}

/// One open chat's sink: it keeps the chat's `ChatSessionState` up to date and, while the
/// chat is at the front, pushes each live event to the UI. A chat behind the front only
/// tells the UI when it starts or stops waiting for an approval (the sessions list shows it).
struct SharedSink {
    chat_id: u32,
    state: Arc<Mutex<ChatSessionState>>,
    events: broadcast::Sender<ChatEvent>,
    front: Arc<AtomicU32>,
    chats: Weak<Mutex<OpenChats>>,
}

impl ChatSink for SharedSink {
    fn emit(&self, event: ChatEvent) {
        {
            let mut st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
            match &event {
                ChatEvent::State { state } => *st = (**state).clone(),
                ChatEvent::TextDelta { text } => st.streaming_text.push_str(text),
                ChatEvent::ThinkingDelta { text } => st.streaming_thinking.push_str(text),
                ChatEvent::RouteChosen { route } => st.active_route = Some(route.clone()),
                ChatEvent::AttemptReset => {
                    st.streaming_text.clear();
                    st.streaming_thinking.clear();
                    for tool in &mut st.streaming_tools {
                        if tool.ok.is_none() {
                            tool.ok = Some(false);
                        }
                    }
                }
                ChatEvent::ToolActivity { tool } => merge_tool(&mut st.streaming_tools, tool),
                ChatEvent::Note { line } => st.notes.push(line.clone()),
                ChatEvent::PermissionRequested { prompt } => {
                    st.pending_permission = Some(prompt.clone());
                }
                ChatEvent::PermissionCleared { request_id } => {
                    if st
                        .pending_permission
                        .as_ref()
                        .is_some_and(|p| p.request_id == *request_id)
                    {
                        st.pending_permission = None;
                    }
                }
                ChatEvent::ElicitationRequested { prompt } => {
                    st.pending_elicitation = Some(prompt.clone());
                }
                ChatEvent::ElicitationCleared { request_id } => {
                    if st
                        .pending_elicitation
                        .as_ref()
                        .is_some_and(|p| p.request_id == *request_id)
                    {
                        st.pending_elicitation = None;
                    }
                }
            }
        }
        if self.front.load(Ordering::SeqCst) == self.chat_id {
            let _ = self.events.send(event);
        } else if matches!(
            event,
            ChatEvent::PermissionRequested { .. }
                | ChatEvent::PermissionCleared { .. }
                | ChatEvent::ElicitationRequested { .. }
                | ChatEvent::ElicitationCleared { .. }
        ) {
            if let Some(chats) = self.chats.upgrade() {
                let _ = self.events.send(ChatEvent::State {
                    state: Box::new(snapshot(&chats)),
                });
            }
        }
    }
}

/// One open conversation: what the UI shows of it, the engine it runs on and its turn.
struct OpenChat {
    id: u32,
    state: Arc<Mutex<ChatSessionState>>,
    engine: Arc<AsyncMutex<Option<EngineHandle>>>,
    /// Setting changes made while the engine was busy; it gets them when next free.
    /// Locked after `state` when both are held.
    pending: Mutex<PendingSettings>,
    cancel: Mutex<Option<CancelToken>>,
    sink: Arc<dyn ChatSink>,
    /// Where each message you sent starts in the engine's log, and what can be taken back.
    /// Locked after `state` when both are held.
    rewind: Mutex<rewind::Rewinding>,
}

impl OpenChat {
    fn busy(&self) -> bool {
        self.state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .busy
    }

    /// How the sessions list shows this chat while it is behind the front.
    fn background(&self) -> ChatBackgroundSession {
        let st = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        let title = st.title.clone().unwrap_or_else(|| {
            st.messages
                .iter()
                .find(|m| m.role == ChatRole::User)
                .map_or_else(|| String::from("New session"), |m| first_line(&m.content))
        });
        let reply = st.messages.iter().rev().find(|m| m.role == ChatRole::Assistant);
        let (tools, said) = if st.busy {
            (st.streaming_tools.clone(), st.streaming_text.clone())
        } else {
            reply.map_or_else(Default::default, |m| (m.tool_calls.clone(), m.content.clone()))
        };
        let route = st.active_route.clone().or_else(|| {
            let reply = reply?;
            Some(ChatRouteInfo {
                provider: reply.provider?,
                model: reply.model.clone().unwrap_or_default(),
                task: String::new(),
                reason: reply.route_reason.clone().unwrap_or_default(),
                switched_provider: false,
            })
        });
        ChatBackgroundSession {
            chat_id: self.id,
            title,
            session_path: st.session_path.clone(),
            workspace: st.workspace.clone(),
            busy: st.busy,
            waiting: st.pending_permission.is_some() || st.pending_elicitation.is_some(),
            tools,
            said,
            route,
            pending_permission: st.pending_permission.clone(),
        }
    }
}

/// The first line of a message, short enough for a sessions list row.
fn first_line(text: &str) -> String {
    const MAX: usize = 80;
    let line = text
        .lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("")
        .trim();
    if line.chars().count() <= MAX {
        return line.to_owned();
    }
    let mut short: String = line.chars().take(MAX).collect();
    short.push('…');
    short
}

/// The chat at the front (the one the UI shows and talks to) and the chats left behind it
/// while their turns ran. Locked before any chat's `state`.
struct OpenChats {
    front: Arc<OpenChat>,
    background: Vec<Arc<OpenChat>>,
}

/// The front chat's state with the chats behind it listed, as the UI gets it.
fn snapshot(chats: &Mutex<OpenChats>) -> ChatSessionState {
    let chats = chats.lock().unwrap_or_else(PoisonError::into_inner);
    let mut st = chats
        .front
        .state
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    st.chat_id = chats.front.id;
    st.background = chats.background.iter().map(|c| c.background()).collect();
    st
}

/// A new open chat `id` showing `state`, with no engine yet.
fn open_chat(
    id: u32,
    state: ChatSessionState,
    events: &broadcast::Sender<ChatEvent>,
    front: &Arc<AtomicU32>,
    chats: &Weak<Mutex<OpenChats>>,
) -> OpenChat {
    let state = Arc::new(Mutex::new(state));
    let sink = Arc::new(SharedSink {
        chat_id: id,
        state: Arc::clone(&state),
        events: events.clone(),
        front: Arc::clone(front),
        chats: chats.clone(),
    });
    OpenChat {
        id,
        state,
        engine: Arc::new(AsyncMutex::new(None)),
        pending: Mutex::new(PendingSettings::default()),
        cancel: Mutex::new(None),
        sink,
        rewind: Mutex::default(),
    }
}

/// The engine as a turn holds it, apart from the chat it belongs to.
type OwnedEngineGuard = OwnedMutexGuard<Option<EngineHandle>>;

/// Folds one tool event into the running list: a result or an edit diff belongs to the
/// tool row before it (an edit is not done until its result arrives, so it never sets `ok`).
fn merge_tool(tools: &mut Vec<ChatToolCall>, tool: &ChatToolCall) {
    match (tool.summary.as_str(), tools.last_mut()) {
        (TOOL_RESULT, Some(last)) => {
            last.ok = tool.ok;
            last.output_preview.clone_from(&tool.output_preview);
        }
        (TOOL_EDIT, Some(last)) => last.edit.clone_from(&tool.edit),
        (TOOL_EDIT, None) => tools.push(ChatToolCall {
            summary: tool
                .edit
                .as_ref()
                .map_or_else(|| String::from("Edit"), |e| format!("Edit {}", e.path)),
            ..tool.clone()
        }),
        _ => tools.push(tool.clone()),
    }
}

/// Handle held in Tauri state to drive the coding-agent chat tab.
#[derive(Clone)]
pub struct ChatServiceHandle {
    chats: Arc<Mutex<OpenChats>>,
    /// The id of the front chat, read by every chat's sink on each event.
    front: Arc<AtomicU32>,
    next_chat_id: Arc<AtomicU32>,
    pending_perms: PermissionMap,
    /// MCP server questions waiting for the person; `None` until a UI that shows them says
    /// so ([`ChatServiceHandle::with_elicitation_prompts`]), and they are declined till then.
    elicitations: Option<ElicitationMap>,
    events: broadcast::Sender<ChatEvent>,
    usage_signal: Option<mpsc::Sender<SourceId>>,
    next_msg_id: Arc<Mutex<u64>>,
    rt: tokio::runtime::Handle,
    /// Where the mode, Orchestrate switch and pin are saved for the next session and start.
    choices: Arc<dyn ChoicesStore>,
    /// Held while the choices are saved, so saves happen one at a time.
    save_lock: Arc<Mutex<()>>,
}

impl ChatServiceHandle {
    /// Creates the service handle initialized at `workspace` with the mode, Orchestrate
    /// switch and pin saved in `choices` (lazy engine boot in background, which starts with
    /// them). Every later change to them is saved there.
    pub fn start(
        workspace: PathBuf,
        choices: Arc<dyn ChoicesStore>,
        usage_signal: Option<mpsc::Sender<SourceId>>,
        rt: tokio::runtime::Handle,
    ) -> Self {
        let models = catalog_models();
        let saved = choices.load().fitted(&models);
        let initial =
            ChatSessionState::fresh(workspace.to_string_lossy().into_owned(), models, saved);
        let (events, _) = broadcast::channel::<ChatEvent>(256);
        let front = Arc::new(AtomicU32::new(0));
        let chats = Arc::new_cyclic(|weak: &Weak<Mutex<OpenChats>>| {
            Mutex::new(OpenChats {
                front: Arc::new(open_chat(0, initial, &events, &front, weak)),
                background: Vec::new(),
            })
        });
        let handle = Self {
            chats,
            front,
            next_chat_id: Arc::new(AtomicU32::new(1)),
            pending_perms: Arc::new(Mutex::new(HashMap::new())),
            elicitations: None,
            events,
            usage_signal,
            next_msg_id: Arc::new(Mutex::new(0)),
            rt: rt.clone(),
            choices,
            save_lock: Arc::new(Mutex::new(())),
        };
        handle.boot(&handle.front_chat());
        handle
    }

    /// Shows MCP server questions (elicitations) as `ElicitationRequested` and waits for
    /// [`ChatServiceHandle::answer_elicitation`]. Only for a UI that shows them: without it
    /// they are declined at once, so a UI that ignores the event never leaves a turn waiting.
    #[must_use]
    pub fn with_elicitation_prompts(mut self) -> Self {
        self.elicitations = Some(Arc::new(Mutex::new(HashMap::new())));
        self
    }

    /// The chat the UI shows and talks to.
    fn front_chat(&self) -> Arc<OpenChat> {
        Arc::clone(
            &self
                .chats
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .front,
        )
    }

    /// Builds `chat`'s engine in the background, so its first turn starts sooner.
    fn boot(&self, chat: &Arc<OpenChat>) {
        let service = self.clone();
        let chat = Arc::clone(chat);
        self.rt.spawn(async move {
            let _ = service.ensure_engine_of(&chat).await;
        });
    }

    /// Makes way for another conversation at the front. A front chat whose turn runs moves
    /// behind and carries on there, and a new chat in the same folder with the same settings
    /// takes its place; an idle front chat is simply reused. Returns the chat now at the
    /// front. Fails with `Busy` when [`BACKGROUND_MAX`] chats are already running behind.
    fn make_way(&self) -> Result<Arc<OpenChat>, CommandError> {
        let mut chats = self.chats.lock().unwrap_or_else(PoisonError::into_inner);
        if !chats.front.busy() {
            return Ok(Arc::clone(&chats.front));
        }
        if chats.background.len() >= BACKGROUND_MAX {
            // The oldest finished one makes room; its session is saved and in the history.
            let idle = chats.background.iter().position(|c| !c.busy());
            let Some(idle) = idle else {
                return Err(CommandError::Busy);
            };
            chats.background.remove(idle);
        }
        let fresh = {
            let st = chats
                .front
                .state
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            let mut fresh =
                ChatSessionState::fresh(st.workspace.clone(), st.models.clone(), st.choices());
            fresh.routing_enabled = st.routing_enabled;
            fresh.jev_key_present = st.jev_key_present;
            fresh.providers.clone_from(&st.providers);
            fresh
        };
        let id = self.next_chat_id.fetch_add(1, Ordering::SeqCst);
        let chat = Arc::new(open_chat(
            id,
            fresh,
            &self.events,
            &self.front,
            &Arc::downgrade(&self.chats),
        ));
        let left = std::mem::replace(&mut chats.front, Arc::clone(&chat));
        chats.background.push(left);
        self.front.store(id, Ordering::SeqCst);
        drop(chats);
        Ok(chat)
    }

    /// Brings the chat `chat_id`, left behind while its turn ran, back to the front, with
    /// whatever it did meanwhile. The chat it replaces moves behind if its own turn runs.
    pub fn show(&self, chat_id: u32) -> Result<ChatSessionState, CommandError> {
        {
            let mut chats = self.chats.lock().unwrap_or_else(PoisonError::into_inner);
            if chats.front.id != chat_id {
                let at = chats
                    .background
                    .iter()
                    .position(|c| c.id == chat_id)
                    .ok_or(CommandError::InvalidArgument)?;
                let shown = chats.background.remove(at);
                let left = std::mem::replace(&mut chats.front, shown);
                if left.busy() {
                    chats.background.push(left);
                }
                self.front.store(chat_id, Ordering::SeqCst);
            }
        }
        self.emit_full_state();
        Ok(self.state())
    }

    /// True while any open chat, at the front or behind it, runs a turn.
    pub fn busy(&self) -> bool {
        let chats = self.chats.lock().unwrap_or_else(PoisonError::into_inner);
        chats.front.busy() || chats.background.iter().any(|c| c.busy())
    }

    /// Stops every running turn, at the front and behind it (to quit).
    pub fn cancel_all(&self) {
        let chats = self.chats.lock().unwrap_or_else(PoisonError::into_inner);
        for chat in std::iter::once(&chats.front).chain(chats.background.iter()) {
            if let Some(token) = chat
                .cancel
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .as_ref()
            {
                token.cancel();
            }
        }
    }

    /// Forgets the session's title (a new session, another folder).
    fn reset_title(st: &mut ChatSessionState) {
        st.title = None;
    }

    /// The folder Settings › Workspace applies to, and whether Orchestrate (whose built-in MCP
    /// server it lists) is on.
    pub fn workspace_scope(&self) -> (PathBuf, bool) {
        let chat = self.front_chat();
        let st = chat.state.lock().unwrap_or_else(PoisonError::into_inner);
        (PathBuf::from(&st.workspace), st.orchestrate)
    }

    /// Subscribes to live `ChatEvent` stream.
    pub fn subscribe(&self) -> broadcast::Receiver<ChatEvent> {
        self.events.subscribe()
    }

    /// Returns the front chat's state snapshot immediately, with the chats behind it listed.
    pub fn state(&self) -> ChatSessionState {
        snapshot(&self.chats)
    }

    fn next_id(&self) -> u64 {
        let mut guard = self
            .next_msg_id
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        *guard = guard.saturating_add(1);
        *guard
    }

    fn emit_full_state(&self) {
        let snapshot = self.state();
        let _ = self.events.send(ChatEvent::State {
            state: Box::new(snapshot),
        });
    }

    /// `chat`'s engine, with every setting change it has not had yet applied: whoever takes
    /// the engine (a turn above all) runs it with the settings the UI shows.
    async fn lock_engine_of(&self, chat: &OpenChat) -> OwnedEngineGuard {
        let mut eng_guard = Arc::clone(&chat.engine).lock_owned().await;
        self.apply_pending(chat, &mut eng_guard);
        eng_guard
    }

    /// Hands the kept setting changes to the engine held in `eng_guard`, if one is built.
    fn apply_pending(&self, chat: &OpenChat, eng_guard: &mut Option<EngineHandle>) {
        let Some(eng) = eng_guard.as_mut() else {
            return;
        };
        let changes = {
            let mut st = chat.state.lock().unwrap_or_else(PoisonError::into_inner);
            st.settings_pending = false;
            std::mem::take(&mut *chat.pending.lock().unwrap_or_else(PoisonError::into_inner))
        };
        if !changes.is_empty() {
            changes.apply_to(eng);
            self.emit_full_state();
        }
    }

    /// The settings a new engine is built with, from `st`: the engine will have every change
    /// made so far, so none is kept for it.
    fn settings_for_build(
        chat: &OpenChat,
        st: &mut ChatSessionState,
    ) -> (ChatMode, bool, ChatPin, bool) {
        st.settings_pending = false;
        *chat.pending.lock().unwrap_or_else(PoisonError::into_inner) = PendingSettings::default();
        (st.mode, st.orchestrate, st.pin.clone(), st.routing_enabled)
    }

    async fn ensure_engine_of(&self, chat: &OpenChat) -> Result<(), CommandError> {
        let mut eng_guard = chat.engine.lock().await;
        if eng_guard.is_some() {
            return Ok(());
        }
        let (dir, (mode, orchestrate, pin, routing_enabled)) = {
            let mut st = chat.state.lock().unwrap_or_else(PoisonError::into_inner);
            (
                PathBuf::from(&st.workspace),
                Self::settings_for_build(chat, &mut st),
            )
        };
        let mut built = build_engine(dir, mode, orchestrate, &pin, routing_enabled).await;
        let providers = provider_statuses(&built.engine);
        built.engine.set_session_dirs(Self::other_folders_of(chat));
        *eng_guard = Some(built.engine);
        // Changes made while it booted.
        self.apply_pending(chat, &mut eng_guard);
        {
            let mut st = chat.state.lock().unwrap_or_else(PoisonError::into_inner);
            st.jev_key_present = built.jev_key_present;
            st.providers = providers;
        }
        self.emit_full_state();
        Ok(())
    }

    /// The open chat (at the front or behind it) whose session saves to `path`, if any.
    fn chat_with_session(&self, path: &str) -> Option<u32> {
        let chats = self.chats.lock().unwrap_or_else(PoisonError::into_inner);
        std::iter::once(&chats.front)
            .chain(chats.background.iter())
            .find(|c| {
                c.state
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .session_path
                    .as_deref()
                    == Some(path)
            })
            .map(|c| c.id)
    }

    /// Checks files offered as attachments (dropped or picked by path).
    pub fn attach_paths(&self, paths: Vec<String>) -> Vec<ChatAttachResult> {
        paths
            .iter()
            .map(|p| attachments::check_path(Path::new(p.trim())))
            .collect()
    }

    /// Keeps uploaded or pasted raw bytes named `name` as an attachment.
    pub fn attach_bytes(&self, name: &str, bytes: &[u8]) -> Result<ChatAttachResult, CommandError> {
        let dir = Self::staging_dir()?;
        Ok(attachments::stage_bytes(
            &dir,
            name,
            bytes,
            std::time::SystemTime::now(),
        ))
    }

    /// Keeps uploaded or pasted bytes (`data`, base64) named `name` as an attachment.
    pub fn attach_data(&self, name: &str, data: &str) -> Result<ChatAttachResult, CommandError> {
        let dir = Self::staging_dir()?;
        Ok(attachments::stage_data(
            &dir,
            name,
            data,
            std::time::SystemTime::now(),
        ))
    }

    /// Keeps pasted `text` as an attachment.
    pub fn attach_text(&self, text: &str) -> Result<ChatAttachResult, CommandError> {
        if text.trim().is_empty() {
            return Err(CommandError::InvalidArgument);
        }
        let dir = Self::staging_dir()?;
        Ok(attachments::stage_text(
            &dir,
            text,
            std::time::SystemTime::now(),
        ))
    }

    /// Copies the file or folder at `path` into the folder of session `session` (see
    /// [`attachments::keep_for_session`]) and describes the copy, for sending as a path.
    /// Blocking on the copy: call it off the UI thread.
    pub fn keep_path(&self, session: &str, path: &str) -> Result<ChatAttachResult, CommandError> {
        let state = crate::engine_bridge::state_dir().ok_or(CommandError::Io)?;
        let dir = attachments::session_dir(&state, session);
        let source = Path::new(path.trim());
        Ok(match attachments::keep_for_session(&dir, source) {
            Ok(copy) => attachments::check_path(&copy),
            Err(_) => attachments::check_path(source),
        })
    }

    fn staging_dir() -> Result<PathBuf, CommandError> {
        crate::engine_bridge::state_dir()
            .map(|state| attachments::staging_dir(&state))
            .ok_or(CommandError::Io)
    }

    /// Starts a coding-agent turn for `prompt` with the files at `attachment_paths`. Returns
    /// immediately once spawned; progress arrives over `chat_event`. Every attachment is
    /// checked again here, since a file can change between attaching and sending.
    pub async fn send_prompt(
        &self,
        prompt: String,
        attachment_paths: Vec<String>,
    ) -> Result<ChatSessionState, CommandError> {
        let trimmed = prompt.trim().to_owned();
        let mut unique_paths: Vec<String> = Vec::with_capacity(attachment_paths.len());
        for path in attachment_paths {
            let clean = path.trim();
            if !clean.is_empty() && !unique_paths.iter().any(|existing| existing == clean) {
                unique_paths.push(clean.to_owned());
            }
        }
        if unique_paths.len() > MAX_PER_MESSAGE {
            return Err(CommandError::InvalidArgument);
        }
        let mut attached: Vec<ChatAttachment> = Vec::with_capacity(unique_paths.len());
        for result in self.attach_paths(unique_paths) {
            match result {
                ChatAttachResult::Ready { attachment } => attached.push(attachment),
                ChatAttachResult::Refused { .. } => return Err(CommandError::InvalidArgument),
            }
        }
        if trimmed.is_empty() && attached.is_empty() {
            return Err(CommandError::InvalidArgument);
        }
        let chat = self.front_chat();
        {
            let mut st = chat.state.lock().unwrap_or_else(PoisonError::into_inner);
            // Its folder gone (moved, or a worktree removed outside the app), no provider could
            // start in it: refuse rather than fail every one of them. `carry_on_in` moves it on.
            if !Path::new(&st.workspace).is_dir() {
                return Err(CommandError::InvalidArgument);
            }
            if st.busy {
                // Sent while a turn runs: it runs after that turn, in order (as in jev-code).
                if st.queued.len() >= QUEUE_MAX {
                    return Err(CommandError::Busy);
                }
                let id = self.next_id();
                st.queued.push(ChatQueuedMessage {
                    id,
                    prompt: trimmed,
                    attachments: attached,
                });
                drop(st);
                self.emit_full_state();
                return Ok(self.state());
            }
            st.busy = true;
        }
        self.start_turn(&chat, trimmed, attached);
        Ok(self.state())
    }

    /// Removes a queued message before it runs (to edit it, or drop it).
    pub fn unqueue(&self, id: u64) -> Result<ChatSessionState, CommandError> {
        {
            let chat = self.front_chat();
            let mut st = chat.state.lock().unwrap_or_else(PoisonError::into_inner);
            let before = st.queued.len();
            st.queued.retain(|m| m.id != id);
            if st.queued.len() == before {
                return Err(CommandError::InvalidArgument);
            }
        }
        self.emit_full_state();
        Ok(self.state())
    }

    /// Runs `chat`'s next queued message, if any, once a turn has ended. True when one
    /// started.
    fn run_next_queued(&self, chat: &Arc<OpenChat>) -> bool {
        let next = {
            let mut st = chat.state.lock().unwrap_or_else(PoisonError::into_inner);
            if st.busy || st.queued.is_empty() {
                return false;
            }
            st.busy = true;
            st.queued.remove(0)
        };
        // Checked again: a file can change while it waits in the queue.
        let rechecked: Vec<ChatAttachment> = next
            .attachments
            .iter()
            .filter_map(|a| match attachments::check_path(Path::new(&a.path)) {
                ChatAttachResult::Ready { attachment } => Some(attachment),
                ChatAttachResult::Refused { .. } => None,
            })
            .collect();
        let dropped = rechecked.len() != next.attachments.len();
        self.start_turn(chat, next.prompt, rechecked);
        if dropped {
            chat.sink.emit(ChatEvent::Note {
                line: String::from(
                    "A file queued with this message changed or went away, so it was left out.",
                ),
            });
        }
        true
    }

    /// Starts the turn for a message whose `busy` flag the caller has just set. Returns at
    /// once; progress arrives over `chat_event`.
    fn start_turn(&self, chat: &Arc<OpenChat>, trimmed: String, attached: Vec<ChatAttachment>) {
        let (engine_prompt, images) = attachments::compose(&trimmed, &attached);
        let user_id = self.next_id();
        {
            let mut st = chat.state.lock().unwrap_or_else(PoisonError::into_inner);
            st.active_route = None;
            st.streaming_text.clear();
            st.streaming_thinking.clear();
            st.streaming_tools.clear();
            st.notes.clear();
            st.pending_permission = None;
            st.pending_elicitation = None;
            st.messages.push(ChatMessage {
                id: user_id,
                role: ChatRole::User,
                content: trimmed.clone(),
                provider: None,
                model: None,
                route_reason: None,
                tool_calls: Vec::new(),
                thinking: None,
                changed_files: Vec::new(),
                status: ChatTurnStatus::Answered,
                usage: None,
                attachments: attached,
                at_ms: None,
                took_ms: None,
            });
        }
        self.emit_full_state();

        let cancel = CancelToken::new();
        {
            let mut c = chat.cancel.lock().unwrap_or_else(PoisonError::into_inner);
            *c = Some(cancel.clone());
        }

        let service = self.clone();
        let chat = Arc::clone(chat);
        self.rt.spawn(async move {
            let _ = service.ensure_engine_of(&chat).await;
            let mut eng_guard = service.lock_engine_of(&chat).await;
            let Some(eng) = eng_guard.as_mut() else {
                let mut st = chat.state.lock().unwrap_or_else(PoisonError::into_inner);
                st.busy = false;
                // No engine: the queued messages cannot run either.
                st.queued.clear();
                drop(st);
                service.emit_full_state();
                return;
            };
            chat.rewinding().sent(user_id, logged_turns(eng));
            let sink = Arc::clone(&chat.sink);
            let mut ui = DesktopChatUi::new(
                sink,
                Arc::clone(&service.pending_perms),
                service.usage_signal.clone(),
            );
            if let Some(pending) = &service.elicitations {
                ui = ui.with_elicitations(Arc::clone(pending));
            }
            eng.attach_images(images);
            let saved_before = session_path(eng);
            let summary = run_turn(eng, &engine_prompt, &mut ui, &cancel).await;
            let providers = provider_statuses(eng);
            let saved_to = session_path(eng);
            let name = session_name(eng);
            // Saved under a new key: someone else (the terminal) saved this session meanwhile.
            let forked = saved_before.is_some() && saved_to != saved_before;
            chat.rewinding().read(eng);

            {
                let mut c = chat
                    .cancel
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner);
                *c = None;
            }
            {
                let mut st = chat.state.lock().unwrap_or_else(PoisonError::into_inner);
                let tool_calls = std::mem::take(&mut st.streaming_tools);
                let thinking_raw = std::mem::take(&mut st.streaming_thinking);
                let thinking = (!thinking_raw.trim().is_empty()).then_some(thinking_raw);
                let route_reason = st.active_route.as_ref().map(|r| r.reason.clone());
                let provider = summary
                    .provider
                    .or_else(|| st.active_route.as_ref().map(|r| r.provider));
                let model = summary
                    .model
                    .or_else(|| st.active_route.as_ref().map(|r| r.model.clone()));
                // A stopped or failed turn keeps what had already streamed in.
                let partial = std::mem::take(&mut st.streaming_text);
                let content =
                    if summary.status == ChatTurnStatus::Answered || partial.trim().is_empty() {
                        summary.text
                    } else {
                        format!("{}\n\n{}", partial.trim_end(), summary.text)
                    };
                st.active_route = None;
                st.pending_permission = None;
                st.pending_elicitation = None;
                st.busy = false;
                st.providers = providers;
                st.session_path = saved_to;
                st.title = name;
                if forked {
                    st.notes.push(String::from(
                        "This session was also continued elsewhere (in the terminal?), so this conversation now carries on as a new session. Both are in the history.",
                    ));
                }
                let msg_id = service.next_id();
                st.messages.push(ChatMessage {
                    id: msg_id,
                    role: ChatRole::Assistant,
                    content,
                    provider,
                    model,
                    route_reason,
                    tool_calls,
                    thinking,
                    changed_files: summary.changed_files,
                    status: summary.status,
                    usage: summary.usage,
                    attachments: Vec::new(),
                    at_ms: None,
                    took_ms: None,
                });
            }
            if let Some(tx) = &service.usage_signal {
                let _ = tx.try_send(SourceId::ClaudeGatewayLog);
            }
            service.emit_full_state();
            if let Some(eng) = eng_guard.as_mut() {
                if let Some(named) = name_session_automatically(eng).await {
                    let saved_to = session_path(eng);
                    let mut st = chat.state.lock().unwrap_or_else(PoisonError::into_inner);
                    st.title = Some(named);
                    st.session_path = saved_to;
                    drop(st);
                    service.emit_full_state();
                }
            }
            drop(eng_guard);
            service.run_next_queued(&chat);
        });
    }

    /// Cancels the front chat's turn if one is running.
    pub fn cancel_turn(&self) -> ChatSessionState {
        let cancel = {
            self.front_chat()
                .cancel
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clone()
        };
        if let Some(token) = cancel {
            token.cancel();
        }
        self.state()
    }

    /// Answers a pending tool approval request.
    pub fn answer_permission(&self, reply: ChatPermissionReply) -> Result<(), CommandError> {
        if resolve_permission(&self.pending_perms, &reply.request_id, reply.decision) {
            let chat = self.front_chat();
            let mut st = chat.state.lock().unwrap_or_else(PoisonError::into_inner);
            if st
                .pending_permission
                .as_ref()
                .is_some_and(|p| p.request_id == reply.request_id)
            {
                st.pending_permission = None;
            }
            drop(st);
            self.emit_full_state();
            Ok(())
        } else {
            Err(CommandError::InvalidArgument)
        }
    }

    /// Answers a pending MCP server question. `InvalidArgument` when it is not waiting, or
    /// when a value does not fit its field (the question then keeps waiting).
    pub fn answer_elicitation(&self, reply: &ChatElicitationReply) -> Result<(), CommandError> {
        let Some(pending) = &self.elicitations else {
            return Err(CommandError::NotEnabled);
        };
        match resolve_elicitation(pending, reply) {
            Ok(true) => {
                let chat = self.front_chat();
                let mut st = chat.state.lock().unwrap_or_else(PoisonError::into_inner);
                if st
                    .pending_elicitation
                    .as_ref()
                    .is_some_and(|p| p.request_id == reply.request_id)
                {
                    st.pending_elicitation = None;
                }
                drop(st);
                self.emit_full_state();
                Ok(())
            }
            Ok(false) | Err(_) => Err(CommandError::InvalidArgument),
        }
    }

    /// Starts a new conversation in another workspace directory, on a new engine. A turn
    /// still running carries on behind it.
    pub async fn set_workspace(&self, path: String) -> Result<ChatSessionState, CommandError> {
        let dir = PathBuf::from(path.trim());
        if !dir.is_dir() {
            return Err(CommandError::InvalidArgument);
        }
        let chat = self.make_way()?;
        let canonical = std::fs::canonicalize(&dir).unwrap_or(dir);
        self.switch_workspace(&chat, canonical).await;
        self.emit_full_state();
        Ok(self.state())
    }

    /// Sets the session's other repositories (a multi-repo session): every later turn may read
    /// and edit them besides the workspace, and routes only to providers that can reach them.
    /// Each must be a folder; the conversation carries on.
    pub async fn set_other_folders(&self, folders: Vec<String>) -> Result<ChatSessionState, CommandError> {
        let mut dirs = Vec::with_capacity(folders.len());
        for folder in folders {
            let dir = PathBuf::from(folder.trim());
            if !dir.is_dir() {
                return Err(CommandError::InvalidArgument);
            }
            dirs.push(std::fs::canonicalize(&dir).unwrap_or(dir));
        }
        let chat = self.front_chat();
        let mut eng_guard = chat.engine.lock().await;
        chat.state.lock().unwrap_or_else(PoisonError::into_inner).other_folders = dirs.iter().map(|d| d.to_string_lossy().into_owned()).collect();
        if let Some(eng) = eng_guard.as_mut() {
            eng.set_session_dirs(dirs);
        }
        drop(eng_guard);
        self.emit_full_state();
        Ok(self.state())
    }

    /// The chat's other repositories, as the engine takes them.
    fn other_folders_of(chat: &OpenChat) -> Vec<PathBuf> {
        chat.state.lock().unwrap_or_else(PoisonError::into_inner).other_folders.iter().map(PathBuf::from).collect()
    }

    /// Starts a fresh engine in `dir` with the current settings and an empty conversation.
    /// The engine is held while the new one is built, so a setting changed meanwhile is kept
    /// for the new engine rather than given to the old one.
    async fn switch_workspace(&self, chat: &OpenChat, dir: PathBuf) {
        let mut eng_guard = chat.engine.lock().await;
        let (mode, orchestrate, pin, routing_enabled) = {
            let mut st = chat.state.lock().unwrap_or_else(PoisonError::into_inner);
            st.workspace = dir.to_string_lossy().into_owned();
            st.other_folders.clear();
            st.gone_folder = None;
            st.messages.clear();
            chat.rewinding().reset(Vec::new());
            Self::reset_title(&mut st);
            st.session_path = None;
            st.notes.clear();
            st.active_route = None;
            Self::settings_for_build(chat, &mut st)
        };
        let built = build_engine(dir, mode, orchestrate, &pin, routing_enabled).await;
        let providers = provider_statuses(&built.engine);
        *eng_guard = Some(built.engine);
        self.apply_pending(chat, &mut eng_guard);
        drop(eng_guard);
        let mut st = chat.state.lock().unwrap_or_else(PoisonError::into_inner);
        st.jev_key_present = built.jev_key_present;
        st.providers = providers;
    }

    /// One page of the saved sessions of every folder, the open one marked: newest first
    /// with the pinned ones on the first page, or with a `query`, the sessions whose words
    /// match it, best match first. `cursor` is the previous page's `next_cursor`.
    pub async fn history(
        &self,
        query: Option<String>,
        cursor: Option<String>,
        limit: usize,
        archived: bool,
    ) -> ChatHistoryPage {
        let current = self.state().session_path.map(PathBuf::from);
        let limit = limit.clamp(1, HISTORY_PAGE_MAX);
        tokio::task::spawn_blocking(move || {
            if archived {
                return archived_history(current.as_deref(), limit);
            }
            history_page(
                current.as_deref(),
                query.as_deref(),
                cursor.as_deref(),
                limit,
            )
        })
        .await
        .unwrap_or(ChatHistoryPage {
            entries: Vec::new(),
            next_cursor: None,
        })
    }

    /// Pins, archives or tags the saved session at `path` (one of [`Self::history`]), in the
    /// session store the terminal's `/sessions` shares. Returns the entry as it is now.
    pub async fn mark_session(
        &self,
        path: String,
        mark: ChatSessionMark,
    ) -> Result<ChatHistoryEntry, String> {
        let current = self.state().session_path;
        tokio::task::spawn_blocking(move || {
            let key = PathBuf::from(&path);
            mark_session(&key, &mark)?;
            let mut entry = history_entry(&key).ok_or("the session is gone")?;
            entry.current = current.as_deref() == Some(path.as_str());
            Ok(entry)
        })
        .await
        .unwrap_or_else(|_| Err(String::from("could not change the session")))
    }

    /// Opens the saved session at `path` (one of [`Self::history`]): moves to its folder when
    /// needed, loads its conversation, and carries on from it with the next message. If the
    /// terminal saves the same session meanwhile, this one continues as a new session rather
    /// than overwrite those turns (the session database tells by revision).
    ///
    /// A session open in a chat already (the front one, or one left behind while its turn
    /// ran) is shown there rather than loaded a second time. A turn still running in the
    /// front chat carries on behind the session opened.
    pub async fn open_session(&self, path: String) -> Result<ChatSessionState, CommandError> {
        if let Some(chat_id) = self.chat_with_session(&path) {
            return self.show(chat_id);
        }
        let wanted = PathBuf::from(&path);
        let entry = tokio::task::spawn_blocking(move || history_entry(&wanted))
            .await
            .map_err(|_| CommandError::Internal)?
            .ok_or(CommandError::InvalidArgument)?;
        let (now, _) = self.workspace_scope();
        let (project, gone_folder) = opening_folder(Path::new(&entry.project), &now, Path::is_dir).ok_or(CommandError::InvalidArgument)?;
        let project = std::fs::canonicalize(&project).unwrap_or(project);
        let chat = self.make_way()?;
        let workspace = chat
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .workspace
            .clone();
        // One engine build at most: in the session's folder straight away, never first in
        // the old folder and then again in the new one.
        if Path::new(&workspace) == project.as_path() {
            let _ = self.ensure_engine_of(&chat).await;
        } else {
            self.switch_workspace(&chat, project).await;
        }
        self.resume_into(&chat, Path::new(&entry.path), Some(entry.title), gone_folder).await
    }

    /// Carries the open session on in `folder` once its worktree has been merged away or
    /// removed: the conversation stays, and later turns run, and save, there.
    pub async fn carry_on_in(&self, folder: String) -> Result<ChatSessionState, CommandError> {
        let dir = PathBuf::from(folder.trim());
        if !dir.is_dir() {
            return Err(CommandError::InvalidArgument);
        }
        let chat = self.front_chat();
        let (path, title, gone) = {
            let st = chat.state.lock().unwrap_or_else(PoisonError::into_inner);
            (st.session_path.clone(), st.title.clone(), st.workspace.clone())
        };
        let canonical = std::fs::canonicalize(&dir).unwrap_or(dir);
        self.switch_workspace(&chat, canonical).await;
        let Some(path) = path else {
            // Nothing was said yet: an empty session in the folder is all there is to carry.
            self.emit_full_state();
            return Ok(self.state());
        };
        self.resume_into(&chat, Path::new(&path), title, Some(gone)).await
    }

    /// Loads the session saved at `path` into `chat`'s engine, already built in the folder it
    /// carries on in; `gone_folder` is the folder it left, when it moved.
    async fn resume_into(&self, chat: &Arc<OpenChat>, path: &Path, title: Option<String>, gone_folder: Option<String>) -> Result<ChatSessionState, CommandError> {
        let mut eng_guard = self.lock_engine_of(chat).await;
        let eng = eng_guard.as_mut().ok_or(CommandError::Internal)?;
        resume_session(eng, path, gone_folder.is_some())?;
        let (messages, logged) = transcript_logged(eng, || self.next_id());
        let saved_to = session_path(eng);
        let name = session_name(eng).or(title);
        {
            let mut rewinding = chat.rewinding();
            rewinding.reset(logged);
            rewinding.read(eng);
        }
        drop(eng_guard);
        {
            let mut st = chat.state.lock().unwrap_or_else(PoisonError::into_inner);
            st.title = name;
            st.gone_folder = gone_folder;
            st.messages = messages;
            st.notes.clear();
            st.session_path = saved_to;
            st.streaming_text.clear();
            st.streaming_thinking.clear();
            st.streaming_tools.clear();
            st.active_route = None;
            st.pending_permission = None;
            st.pending_elicitation = None;
        }
        self.emit_full_state();
        Ok(self.state())
    }

    /// Updates permission mode (`Ask`, `Edit`, `Plan`, `Auto`).
    pub async fn set_mode(&self, mode: ChatMode) -> Result<ChatSessionState, CommandError> {
        Ok(self.change_settings(|st, pending| {
            st.mode = mode;
            pending.mode(mode);
        }))
    }

    /// Updates model routing pin (`Auto`, `Provider`, or `Model`). Pinning a provider whose
    /// backend rerouted an earlier turn runs the next turn on it again (as `/model` does).
    pub async fn set_pin(&self, pin: ChatPin) -> Result<ChatSessionState, CommandError> {
        Ok(self.change_settings(|st, pending| {
            st.pin = pin.clone();
            pending.pin(pin);
        }))
    }

    /// Toggles `/orchestrate` delegation.
    pub async fn set_orchestrate(&self, on: bool) -> Result<ChatSessionState, CommandError> {
        Ok(self.change_settings(|st, pending| {
            st.orchestrate = on;
            pending.orchestrate(on);
        }))
    }

    /// Records a setting change, gives it to the engine now when the engine is free, and
    /// saves it for the next session and start.
    /// When it is busy (booting, or running a turn, which keeps the settings it started
    /// with) the change is kept and applied before the next turn; the returned state says so
    /// with `settings_pending`.
    fn change_settings(
        &self,
        change: impl FnOnce(&mut ChatSessionState, &mut PendingSettings),
    ) -> ChatSessionState {
        let chat = self.front_chat();
        {
            let mut st = chat.state.lock().unwrap_or_else(PoisonError::into_inner);
            change(
                &mut st,
                &mut chat.pending.lock().unwrap_or_else(PoisonError::into_inner),
            );
            st.settings_pending = true;
        }
        if let Ok(mut eng_guard) = chat.engine.try_lock() {
            self.apply_pending(&chat, &mut eng_guard);
        }
        self.emit_full_state();
        self.save_choices();
        self.state()
    }

    /// Saves the mode, Orchestrate switch and pin off the async runtime. Each save writes
    /// the choices as they are when it runs, one save at a time, so the last change made is
    /// the one kept.
    fn save_choices(&self) {
        let service = self.clone();
        self.rt.spawn_blocking(move || {
            let _one_at_a_time = service
                .save_lock
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            let choices = service
                .front_chat()
                .state
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .choices();
            service.choices.save(&choices);
        });
    }

    /// Names the front chat's session (`/rename`), as the person's own name: it is saved with
    /// the session and no automatic name replaces it. An empty `name` takes it away, and the
    /// session is named automatically again. Waits for a running turn to end.
    pub async fn rename_session(&self, name: String) -> Result<ChatSessionState, CommandError> {
        let chat = self.front_chat();
        let (title, saved_to) = {
            let mut eng_guard = self.lock_engine_of(&chat).await;
            let eng = eng_guard.as_mut().ok_or(CommandError::Internal)?;
            rename_session(eng, Some(name.as_str()).filter(|n| !n.trim().is_empty()));
            (session_name(eng), session_path(eng))
        };
        {
            let mut st = chat.state.lock().unwrap_or_else(PoisonError::into_inner);
            st.title = title;
            if saved_to.is_some() {
                st.session_path = saved_to;
            }
        }
        self.emit_full_state();
        Ok(self.state())
    }

    /// Starts a new conversation (`/new`). A turn still running carries on behind it.
    pub async fn new_session(&self) -> Result<ChatSessionState, CommandError> {
        let chat = self.make_way()?;
        {
            let mut eng_guard = self.lock_engine_of(&chat).await;
            match eng_guard.as_mut() {
                Some(eng) => eng.new_session(),
                None => self.boot(&chat),
            }
        }
        {
            let mut st = chat.state.lock().unwrap_or_else(PoisonError::into_inner);
            st.messages.clear();
            chat.rewinding().reset(Vec::new());
            st.gone_folder = None;
            Self::reset_title(&mut st);
            st.session_path = None;
            st.notes.clear();
            st.streaming_text.clear();
            st.streaming_thinking.clear();
            st.streaming_tools.clear();
            st.active_route = None;
            st.pending_permission = None;
            st.pending_elicitation = None;
        }
        self.emit_full_state();
        Ok(self.state())
    }

    /// Lists visible subdirectories under `path` (or the current workspace when `None`).
    pub fn list_dirs(&self, path: Option<String>) -> Result<ChatDirListing, CommandError> {
        let target = match path {
            Some(p) if !p.trim().is_empty() => PathBuf::from(p.trim()),
            _ => PathBuf::from(&self.state().workspace),
        };
        let canonical =
            std::fs::canonicalize(&target).map_err(|_| CommandError::InvalidArgument)?;
        if !canonical.is_dir() {
            return Err(CommandError::InvalidArgument);
        }
        let parent = canonical.parent().map(|p| p.to_string_lossy().into_owned());
        let mut dirs = Vec::new();
        let entries = std::fs::read_dir(&canonical).map_err(|_| CommandError::Io)?;
        for entry in entries.flatten() {
            let child = entry.path();
            if !child.is_dir() {
                continue;
            }
            let Some(name) = child.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if name.starts_with('.') {
                continue;
            }
            dirs.push(child.to_string_lossy().into_owned());
        }
        dirs.sort();
        Ok(ChatDirListing {
            current: canonical.to_string_lossy().into_owned(),
            parent,
            dirs,
        })
    }
}

/// Where a saved session opens: in `saved`, its own folder, while that is a folder; else,
/// when it is gone (its worktree was removed), in `now`, the folder the chat is in, with the
/// gone folder so the app can say so. `None` when neither is a folder.
fn opening_folder(saved: &Path, now: &Path, is_dir: impl Fn(&Path) -> bool) -> Option<(PathBuf, Option<String>)> {
    if is_dir(saved) {
        Some((saved.to_path_buf(), None))
    } else if is_dir(now) {
        Some((now.to_path_buf(), Some(saved.to_string_lossy().into_owned())))
    } else {
        None
    }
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
    use jev_chat_core::ipc::ChatEdit;

    /// Points the engine's state folder (`XDG_STATE_HOME`) at a scratch folder for this test
    /// binary, so engines started by tests never write into the user's real sessions, usage
    /// ledger or logs. Every test that starts an engine calls this first.
    pub(super) fn isolate_state() {
        static STATE: std::sync::OnceLock<tempfile::TempDir> = std::sync::OnceLock::new();
        STATE.get_or_init(|| {
            let dir = tempfile::tempdir().unwrap();
            std::env::set_var("XDG_STATE_HOME", dir.path());
            dir
        });
    }

    fn row(summary: &str, ok: Option<bool>, edit: Option<ChatEdit>) -> ChatToolCall {
        ChatToolCall {
            summary: summary.to_owned(),
            ok,
            output_preview: None,
            edit,
        }
    }

    #[test]
    fn an_edit_waits_for_its_result_on_the_same_row() {
        let edit = ChatEdit {
            path: "a.txt".into(),
            removed: vec![],
            added: vec!["hi".into()],
        };
        let mut tools = Vec::new();
        merge_tool(&mut tools, &row("Write a.txt", None, None));
        merge_tool(&mut tools, &row(TOOL_EDIT, None, Some(edit.clone())));
        assert_eq!(tools.len(), 1);
        assert_eq!(
            tools[0].ok, None,
            "not done before the approval and the result"
        );
        assert_eq!(tools[0].edit.as_ref(), Some(&edit));
        merge_tool(&mut tools, &row(TOOL_RESULT, Some(false), None));
        assert_eq!((tools.len(), tools[0].ok), (1, Some(false)));
    }

    use crate::engine_bridge::{to_engine_mode, to_engine_pin};
    use crate::settings::MemoryChoices;
    use jev_chat_core::choices::ChatChoices;
    use jev_usage_core::provider::ProviderKey;

    /// A service in `dir` that saves its choices in memory, starting from the defaults.
    pub(super) fn start_in(dir: &Path, rt: &tokio::runtime::Runtime) -> ChatServiceHandle {
        let store = Arc::new(MemoryChoices::default());
        ChatServiceHandle::start(dir.to_path_buf(), store, None, rt.handle().clone())
    }

    fn codex() -> ChatPin {
        ChatPin::Provider {
            provider: ProviderKey::Codex,
        }
    }

    /// The engine's own mode, pin and orchestrate, comparable with [`wanted`].
    fn engine_settings(eng: &EngineHandle) -> String {
        format!("{:?} {:?} {}", eng.mode(), eng.pin(), eng.orchestrate())
    }

    /// What the engine has once it runs with these UI settings.
    fn wanted(mode: ChatMode, pin: &ChatPin, on: bool) -> String {
        format!("{:?} {:?} {on}", to_engine_mode(mode), to_engine_pin(pin))
    }

    /// Changes all three away from their defaults (Auto, no pin, Orchestrate on).
    async fn change_all(handle: &ChatServiceHandle) -> ChatSessionState {
        handle.set_mode(ChatMode::Plan).await.unwrap();
        handle.set_pin(codex()).await.unwrap();
        handle.set_orchestrate(false).await.unwrap()
    }

    #[test]
    fn changes_made_during_a_turn_reach_the_next_turn() {
        isolate_state();
        let tmp = tempfile::tempdir().unwrap();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let handle = start_in(tmp.path(), &rt);
        rt.block_on(async {
            handle.ensure_engine_of(&handle.front_chat()).await.unwrap();
            // A running turn holds the engine.
            let turn = Arc::clone(&handle.front_chat().engine).lock_owned().await;
            let st = change_all(&handle).await;
            assert_eq!(
                (st.mode, st.pin.clone(), st.orchestrate),
                (ChatMode::Plan, codex(), false)
            );
            assert!(
                st.settings_pending,
                "the UI is told the change applies from the next turn"
            );
            let running = engine_settings(turn.as_ref().unwrap());
            assert_eq!(
                running,
                wanted(ChatMode::Auto, &ChatPin::Auto, true),
                "the running turn keeps its settings"
            );
            drop(turn);

            // The next turn takes the engine the way `send_prompt` does.
            let next = handle.lock_engine_of(&handle.front_chat()).await;
            assert_eq!(
                engine_settings(next.as_ref().unwrap()),
                wanted(ChatMode::Plan, &codex(), false)
            );
            drop(next);
            assert!(!handle.state().settings_pending);

            // With the engine free, a change applies at once.
            let st = handle.set_mode(ChatMode::Ask).await.unwrap();
            assert!(!st.settings_pending);
            let eng = Arc::clone(&handle.front_chat().engine).lock_owned().await;
            assert_eq!(eng.as_ref().unwrap().mode(), to_engine_mode(ChatMode::Ask));
        });
    }

    #[test]
    fn carrying_on_in_a_folder_with_nothing_said_yet_moves_the_empty_session_there() {
        isolate_state();
        let (from, to) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let rt = tokio::runtime::Runtime::new().unwrap();
        let handle = start_in(from.path(), &rt);
        rt.block_on(async {
            let missing = to.path().join("gone").to_string_lossy().into_owned();
            assert!(matches!(handle.carry_on_in(missing).await, Err(CommandError::InvalidArgument)));
            let st = handle.carry_on_in(to.path().to_string_lossy().into_owned()).await.unwrap();
            assert_eq!(PathBuf::from(&st.workspace), to.path().canonicalize().unwrap());
            assert!(st.messages.is_empty() && st.gone_folder.is_none() && st.session_path.is_none());
        });
    }

    #[test]
    fn a_send_in_a_folder_that_is_gone_is_refused_until_the_session_carries_on_elsewhere() {
        isolate_state();
        let (work, to) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let folder = work.path().join("worktree");
        std::fs::create_dir(&folder).unwrap();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let handle = start_in(&folder, &rt);
        // Removed outside the app, as `git worktree remove` in a terminal would.
        std::fs::remove_dir(&folder).unwrap();
        rt.block_on(async {
            assert!(matches!(handle.send_prompt("yo".into(), Vec::new()).await, Err(CommandError::InvalidArgument)));
            let st = handle.state();
            assert!(!st.busy && st.messages.is_empty(), "no turn ran");
            let st = handle.carry_on_in(to.path().to_string_lossy().into_owned()).await.unwrap();
            assert_eq!(PathBuf::from(&st.workspace), to.path().canonicalize().unwrap());
        });
    }

    #[test]
    fn a_new_install_starts_in_auto_with_orchestrate_on() {
        isolate_state();
        let tmp = tempfile::tempdir().unwrap();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let handle = start_in(tmp.path(), &rt);
        let st = handle.state();
        assert_eq!(
            (st.mode, st.pin, st.orchestrate),
            (ChatMode::Auto, ChatPin::Auto, true)
        );
        rt.block_on(async {
            handle.ensure_engine_of(&handle.front_chat()).await.unwrap();
            let eng = Arc::clone(&handle.front_chat().engine).lock_owned().await;
            assert_eq!(
                engine_settings(eng.as_ref().unwrap()),
                wanted(ChatMode::Auto, &ChatPin::Auto, true)
            );
        });
    }

    #[test]
    fn the_saved_choices_start_the_chat_and_every_change_is_saved() {
        isolate_state();
        let tmp = tempfile::tempdir().unwrap();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let saved = ChatChoices {
            mode: ChatMode::Ask,
            orchestrate: false,
            pin: codex(),
        };
        let store = Arc::new(MemoryChoices::new(saved.clone()));
        let handle = ChatServiceHandle::start(
            tmp.path().to_path_buf(),
            Arc::<MemoryChoices>::clone(&store),
            None,
            rt.handle().clone(),
        );
        assert_eq!(handle.state().choices(), saved);
        let changed = ChatChoices {
            mode: ChatMode::Plan,
            orchestrate: true,
            pin: ChatPin::Auto,
        };
        rt.block_on(async {
            handle.ensure_engine_of(&handle.front_chat()).await.unwrap();
            {
                let eng = Arc::clone(&handle.front_chat().engine).lock_owned().await;
                assert_eq!(
                    engine_settings(eng.as_ref().unwrap()),
                    wanted(ChatMode::Ask, &codex(), false),
                    "the engine boots with the saved choices"
                );
            }

            handle.set_mode(ChatMode::Plan).await.unwrap();
            handle.set_orchestrate(true).await.unwrap();
            handle.set_pin(ChatPin::Auto).await.unwrap();
            for _ in 0..1000 {
                if store.load() == changed {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(1)).await;
            }
            assert_eq!(store.load(), changed);

            // A new session keeps them.
            let st = handle.new_session().await.unwrap();
            assert_eq!(st.choices(), changed);
        });
        // So does the next start.
        let restarted =
            ChatServiceHandle::start(tmp.path().to_path_buf(), store, None, rt.handle().clone());
        assert_eq!(restarted.state().choices(), changed);
    }

    #[test]
    fn changes_made_while_the_engine_boots_reach_the_first_turn() {
        isolate_state();
        let tmp = tempfile::tempdir().unwrap();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let handle = start_in(tmp.path(), &rt);
        rt.block_on(async {
            // Startup boot holds the engine lock with no engine built yet: wait until it does
            // (or has finished), then change everything.
            for _ in 0..1000 {
                if handle.front_chat().engine.try_lock().is_err() {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(1)).await;
            }
            let st = change_all(&handle).await;
            assert_eq!(
                (st.mode, st.pin, st.orchestrate),
                (ChatMode::Plan, codex(), false)
            );
            handle.ensure_engine_of(&handle.front_chat()).await.unwrap();
            // Checked under the bare lock: boot itself handed over the changes.
            let eng = Arc::clone(&handle.front_chat().engine).lock_owned().await;
            assert_eq!(
                engine_settings(eng.as_ref().unwrap()),
                wanted(ChatMode::Plan, &codex(), false)
            );
            drop(eng);
            assert!(!handle.state().settings_pending);
        });
    }

    #[test]
    fn a_change_during_a_workspace_switch_reaches_the_new_engine() {
        isolate_state();
        let tmp = tempfile::tempdir().unwrap();
        let other = tmp.path().join("other");
        std::fs::create_dir(&other).unwrap();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let handle = start_in(tmp.path(), &rt);
        rt.block_on(async {
            handle.ensure_engine_of(&handle.front_chat()).await.unwrap();
            let switching = {
                let h = handle.clone();
                tokio::spawn(async move { h.switch_workspace(&h.front_chat(), other).await })
            };
            for _ in 0..1000 {
                if handle.state().workspace.ends_with("other") {
                    break;
                }
                tokio::time::sleep(std::time::Duration::from_millis(1)).await;
            }
            change_all(&handle).await;
            switching.await.unwrap();
            let eng = Arc::clone(&handle.front_chat().engine).lock_owned().await;
            assert_eq!(
                engine_settings(eng.as_ref().unwrap()),
                wanted(ChatMode::Plan, &codex(), false)
            );
        });
    }

    #[test]
    fn a_message_sent_during_a_turn_is_queued_in_order_and_can_be_taken_back() {
        isolate_state();
        let tmp = tempfile::tempdir().unwrap();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let handle = start_in(tmp.path(), &rt);
        rt.block_on(async {
            // A running turn.
            handle.front_chat().state.lock().unwrap().busy = true;
            handle
                .send_prompt("first".into(), Vec::new())
                .await
                .unwrap();
            let st = handle
                .send_prompt("  second ".into(), Vec::new())
                .await
                .unwrap();
            let queued: Vec<&str> = st.queued.iter().map(|m| m.prompt.as_str()).collect();
            assert_eq!(queued, ["first", "second"]);
            assert!(st.messages.is_empty(), "nothing was sent yet");
            assert!(handle.send_prompt("   ".into(), Vec::new()).await.is_err());
            let first = st.queued[0].id;
            let st = handle.unqueue(first).unwrap();
            assert_eq!(st.queued.len(), 1);
            assert!(handle.unqueue(first).is_err(), "already gone");
            // While busy nothing starts; once free the next one does.
            assert!(!handle.run_next_queued(&handle.front_chat()));
            handle.front_chat().state.lock().unwrap().busy = false;
            assert!(handle.run_next_queued(&handle.front_chat()));
            let st = handle.state();
            assert!(st.busy && st.queued.is_empty());
            assert_eq!(st.messages[0].content, "second");
            handle.cancel_turn();
        });
    }

    /// Marks the front chat as running a turn, as `send_prompt` does, and returns its id.
    fn pretend_a_turn_runs(handle: &ChatServiceHandle) -> u32 {
        let chat = handle.front_chat();
        chat.state.lock().unwrap().busy = true;
        chat.id
    }

    #[test]
    fn a_new_session_while_a_turn_runs_leaves_the_turn_running_behind_it() {
        isolate_state();
        let tmp = tempfile::tempdir().unwrap();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let handle = start_in(tmp.path(), &rt);
        rt.block_on(async {
            handle.set_mode(ChatMode::Plan).await.unwrap();
            let running = pretend_a_turn_runs(&handle);
            handle
                .send_prompt("first".into(), Vec::new())
                .await
                .unwrap();

            let st = handle
                .new_session()
                .await
                .expect("switching is not refused");
            assert!(!st.busy, "the new session is free to talk to");
            assert_ne!(st.chat_id, running);
            assert_eq!(st.mode, ChatMode::Plan, "it keeps the settings");
            assert!(st.queued.is_empty(), "the queue stays with its turn");
            assert_eq!(st.background.len(), 1);
            assert_eq!(st.background[0].chat_id, running);
            assert!(st.background[0].busy);
            assert!(handle.busy(), "quitting still asks first");

            // Back to the running one: its turn and queue are there; the empty one is gone.
            let st = handle.show(running).unwrap();
            assert_eq!(st.chat_id, running);
            assert!(st.busy);
            assert_eq!(st.queued.len(), 1);
            assert!(st.background.is_empty());
            assert!(handle.show(999).is_err());
        });
    }

    #[test]
    fn a_session_whose_worktree_was_removed_opens_in_the_current_folder_and_says_so() {
        let gone = Path::new("/state/worktrees/repo/feat-x");
        let now = Path::new("/home/r/repo");
        let is_dir = |p: &Path| p == now;
        assert_eq!(
            opening_folder(gone, now, is_dir),
            Some((now.to_path_buf(), Some(gone.to_string_lossy().into_owned())))
        );
        assert_eq!(opening_folder(now, gone, is_dir), Some((now.to_path_buf(), None)));
        assert_eq!(opening_folder(gone, gone, is_dir), None);
    }

    #[test]
    fn opening_the_session_a_turn_runs_in_shows_that_chat_instead_of_loading_it_again() {
        isolate_state();
        let tmp = tempfile::tempdir().unwrap();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let handle = start_in(tmp.path(), &rt);
        rt.block_on(async {
            let running = pretend_a_turn_runs(&handle);
            handle.front_chat().state.lock().unwrap().session_path = Some("/saved/a.json".into());
            let st = handle.new_session().await.unwrap();
            assert_ne!(st.chat_id, running);
            assert_eq!(
                st.background[0].session_path.as_deref(),
                Some("/saved/a.json")
            );
            let st = handle.open_session("/saved/a.json".into()).await.unwrap();
            assert_eq!(st.chat_id, running);
            assert!(st.busy);
        });
    }

    #[test]
    fn a_chat_behind_the_front_streams_out_of_sight_but_says_when_it_waits() {
        isolate_state();
        let tmp = tempfile::tempdir().unwrap();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let handle = start_in(tmp.path(), &rt);
        rt.block_on(async {
            pretend_a_turn_runs(&handle);
            let behind = handle.front_chat();
            handle.new_session().await.unwrap();
            let mut events = handle.subscribe();
            while events.try_recv().is_ok() {}

            behind.sink.emit(ChatEvent::TextDelta {
                text: "hidden".into(),
            });
            assert!(
                events.try_recv().is_err(),
                "nothing streams into the front chat"
            );
            assert_eq!(behind.state.lock().unwrap().streaming_text, "hidden");
            assert_eq!(handle.state().streaming_text, "");

            behind.sink.emit(ChatEvent::PermissionRequested {
                prompt: jev_chat_core::ipc::ChatPermissionPrompt {
                    request_id: "perm_1".into(),
                    tool: "Bash".into(),
                    summary: "ls".into(),
                    blocked_path: None,
                    can_always: false,
                    always_label: None,
                    edit: None,
                },
            });
            let Ok(ChatEvent::State { state }) = events.try_recv() else {
                panic!("the front chat's state is sent again");
            };
            assert!(
                state.pending_permission.is_none(),
                "the prompt is not the front's"
            );
            assert!(state.background[0].waiting);
        });
    }

    #[test]
    fn an_mcp_question_is_kept_in_the_chat_it_came_from_and_answered_only_where_shown() {
        isolate_state();
        let tmp = tempfile::tempdir().unwrap();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let reply = jev_chat_core::ipc::ChatElicitationReply {
            request_id: "elicit_1_7".into(),
            action: jev_chat_core::ipc::ChatElicitationAction::Decline,
            values: Vec::new(),
        };
        let plain = start_in(tmp.path(), &rt);
        assert!(
            matches!(plain.answer_elicitation(&reply), Err(CommandError::NotEnabled)),
            "a UI that never asked for MCP questions has none to answer"
        );
        let handle = start_in(tmp.path(), &rt).with_elicitation_prompts();
        rt.block_on(async {
            pretend_a_turn_runs(&handle);
            let behind = handle.front_chat();
            behind.sink.emit(ChatEvent::ElicitationRequested {
                prompt: jev_chat_core::ipc::ChatElicitationPrompt {
                    request_id: "elicit_1_7".into(),
                    server: "deploy".into(),
                    message: "Which app?".into(),
                    fields: Vec::new(),
                    url: None,
                    unsupported: None,
                },
            });
            assert!(handle.state().pending_elicitation.is_some());
            let st = handle.new_session().await.unwrap();
            assert!(st.pending_elicitation.is_none(), "the question is not the new chat's");
            assert!(st.background[0].waiting, "the chat behind says it waits");
            assert!(
                matches!(handle.answer_elicitation(&reply), Err(CommandError::InvalidArgument)),
                "nothing of that id waits in the bridge"
            );
            behind.sink.emit(ChatEvent::ElicitationCleared {
                request_id: "elicit_1_7".into(),
            });
            assert!(behind.state.lock().unwrap().pending_elicitation.is_none());
        });
    }

    #[test]
    fn only_so_many_running_chats_are_kept_behind() {
        isolate_state();
        let tmp = tempfile::tempdir().unwrap();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let handle = start_in(tmp.path(), &rt);
        rt.block_on(async {
            for _ in 0..BACKGROUND_MAX {
                pretend_a_turn_runs(&handle);
                handle.make_way().unwrap();
            }
            pretend_a_turn_runs(&handle);
            assert!(matches!(handle.make_way(), Err(CommandError::Busy)));
            // A finished one makes room.
            handle.chats.lock().unwrap().background[0]
                .state
                .lock()
                .unwrap()
                .busy = false;
            handle.make_way().unwrap();
            assert_eq!(handle.state().background.len(), BACKGROUND_MAX);
        });
    }

    #[test]
    fn attempt_reset_clears_discarded_stream_and_marks_open_tools_failed() {
        isolate_state();
        let tmp = tempfile::tempdir().unwrap();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let handle = start_in(tmp.path(), &rt);
        rt.block_on(async {
            let chat = handle.front_chat();
            chat.sink.emit(ChatEvent::TextDelta {
                text: "Third-party quota reached.".into(),
            });
            chat.sink.emit(ChatEvent::ThinkingDelta {
                text: "checking...".into(),
            });
            chat.sink.emit(ChatEvent::ToolActivity {
                tool: ChatToolCall {
                    summary: "Read Cargo.toml".into(),
                    ok: None,
                    output_preview: None,
                    edit: None,
                },
            });
            chat.sink.emit(ChatEvent::AttemptReset);
            let st = handle.state();
            assert!(st.streaming_text.is_empty());
            assert!(st.streaming_thinking.is_empty());
            assert_eq!(st.streaming_tools.len(), 1);
            assert_eq!(st.streaming_tools[0].ok, Some(false));
        });
    }

    #[test]
    fn an_edit_with_no_tool_row_gets_its_own() {
        let edit = ChatEdit {
            path: "b.rs".into(),
            removed: vec![],
            added: vec![],
        };
        let mut tools = Vec::new();
        merge_tool(&mut tools, &row(TOOL_EDIT, None, Some(edit)));
        assert_eq!(tools[0].summary, "Edit b.rs");
    }
}
