//! Codex backend: `codex app-server`, Codex's two-way protocol (see `app_server`). The server
//! asks before anything its approval policy reserves for a person, and jev's approver answers;
//! `codex exec --json` could not, it rejected every such request. A turn streams `item/*`
//! notifications and ends with `turn/completed`, which carries neither the answer nor the
//! thread id, so the backend remembers both while the turn streams.
//!
//! Availability: with a missing or expired login codex does not fail fast, it retries
//! the 401 for about 35 seconds. An availability probe must therefore ask
//! `codex login status` instead of discovering this by running a turn.

use std::sync::atomic::AtomicBool;
use std::sync::{Mutex, MutexGuard};

use serde_json::Value;
use tokio::process::Command;

use crate::{Backend, Decision, ElicitationAnswer, ElicitationRequest, ErrorKind, Event, McpAttachment, PermissionRequest, ProviderId, TurnRequest};

pub mod app_server;
mod command;
mod controller_swap;
mod errors;
pub mod models;
mod stream_events;

use command::DEFAULT_SANDBOX;

#[cfg(test)]
mod tests;

/// What one turn's conversation with the app server has gathered so far.
#[derive(Default)]
struct TurnState {
    /// The turn being run, set by [`Backend::stdin_payload`].
    request: Option<TurnRequest>,
    /// The server's version, or nothing where it didn't say one.
    version: String,
    thread_id: Option<String>,
    turn_id: Option<String>,
    /// The reasoning summary this turn asks for (see [`app_server::summary_for`]); `None` leaves
    /// it to Codex.
    summary: Option<String>,
    /// Kael asked for that summary, not the person's own Codex settings.
    summary_is_kaels: bool,
    /// The last `agent_message` text: codex's final answer.
    answer: String,
    /// The sandbox hint (see `stream_events::blocked_by_sandbox`) went out already this turn.
    sandbox_hinted: bool,
    /// Protocol messages to send before the next line is read (see [`Backend::take_responses`]).
    outbound: Vec<String>,
    /// The last `thread/tokenUsage/updated`.
    token_usage: Value,
    /// What a resumed thread had consumed before this turn (see [`CodexBackend::turn_usage`]).
    used_before: Value,
    /// The last error the server will not retry, for a turn that fails without one.
    last_error: Option<String>,
    /// The files each patch changes, by item id, for its approval question.
    file_changes: std::collections::HashMap<String, Vec<Value>>,
    /// The server's questions waiting for an answer, by the id jev's request carries.
    pending: std::collections::HashMap<String, app_server::approvals::Pending>,
    /// A spawned sub-agent's name, once `thread/read` resolved it, by its agent (thread) id.
    /// Codex gives the nickname only on the agent's own thread, not on the `collabAgentToolCall`
    /// item, so the backend asks for it once per agent id and keeps the answer (`None` once
    /// asked and not yet back, or when the agent has none) for every later row of that agent.
    agent_nicknames: std::collections::HashMap<String, Option<String>>,
    /// A `thread/read` lookup in flight: jev's request id to the agent id it asks about, so the
    /// matching response (routed by id, not by shape) can be told from `initialize`/`thread/
    /// start`/`turn/start`'s own responses and stored under the right agent.
    agent_lookups: std::collections::HashMap<u64, String>,
    /// How many `thread/read` lookups this turn has sent; added to
    /// [`app_server::FIRST_LOOKUP_ID`] for each one's id, so it never collides with jev's own
    /// fixed-id requests.
    next_lookup_id: u64,
    /// Messages typed during the turn and sent as `turn/steer`, by request id, until the server
    /// answers (see [`app_server::FIRST_STEER_ID`]).
    steers: std::collections::HashMap<u64, String>,
    /// How many `turn/steer` requests this turn has sent.
    next_steer_id: u64,
    /// See [`Backend::set_unattended`]; `None`: as the turn's mode says.
    unattended: Option<bool>,
}

/// `on`, `true`, `yes` or `1`, in any case.
fn is_on(value: &str) -> bool {
    matches!(value.trim().to_ascii_lowercase().as_str(), "on" | "true" | "yes" | "1")
}

pub struct CodexBackend {
    pub bin: String,
    /// `read-only` or `workspace-write`; see [`CodexBackend::sandbox_arg`].
    pub sandbox: String,
    /// Let commands in the `workspace-write` sandbox use the network and open local ports
    /// (`CODEX_NETWORK`). On unless set to a value other than on; see
    /// [`CodexBackend::workspace_write_config`].
    network: bool,
    /// Let commands in the `workspace-write` sandbox write the repository's git folder, so
    /// `git add` and `git commit` work (`CODEX_GIT_WRITE`). On unless set to a value other than on;
    /// it also opens `.git/hooks` and `.git/config`, which `auto_guard` checks in `auto` mode. See
    /// [`CodexBackend::workspace_write_config`].
    git_write: bool,
    /// Interior mutability because [`Backend::parse_line`] takes `&self`. It is reset by
    /// every [`Backend::stdin_payload`], so use one backend per turn: two turns streaming
    /// through the same instance at once would mix their answers.
    state: Mutex<TurnState>,
    /// The server can go without one plugin and have the others (see [`super::leaves_out`]).
    leaves_out_one: AtomicBool,
    /// The held plugins because of which the thread goes without all, since this Codex can't go without only them.
    misses_plugins: Mutex<Vec<String>>,
    /// The attached servers (the planner's delegate tool, the plan), sent in the thread's
    /// `config`.
    mcp: Vec<McpAttachment>,
    /// `model_reasoning_effort`, when the person set one.
    effort: Option<crate::Effort>,
    /// Persistent mode (`CODEX_PERSISTENT`, or `/persistent`): the thread's reasoning effort
    /// becomes `persistent`, in place of [`CodexBackend::effort`], since Codex takes one or
    /// the other. See [`crate::domain::persistent`].
    persistent: bool,
    /// Ask for streamed `item/agentMessage/delta` previews.
    streaming: bool,
    /// The turn goes on in a copy of its thread (see [`Backend::copy_session`]).
    copies: bool,
    /// Whether the person reads the reasoning (`/thinking`); `None` leaves it to Codex.
    show_thinking: Option<bool>,
    /// Codex's `sessions` folder, where each thread's rollout records the size of its last
    /// request (see `codex_context`). `None` leaves the context size at the turn's total.
    sessions_dir: Option<std::path::PathBuf>,
    /// Remember what the settings files name before the turn can write them, see
    /// [`before_codex_writes`](kael_approval::infrastructure::claude_settings_file::before_codex_writes).
    /// Off in a backend made for a test, which must not write to the state folder.
    watch_settings: bool,
}

impl CodexBackend {
    /// Codex with the user's own ChatGPT login. Binary and sandbox come from the
    /// environment so every front end (code, gateway workers) behaves the same.
    pub fn codex() -> Self {
        let codex = Self::new(
            kael_shared::infrastructure::env_file::lookup("CODEX_BIN").unwrap_or_else(|| "codex".into()),
            kael_shared::infrastructure::env_file::lookup("CODEX_SANDBOX").unwrap_or_else(|| DEFAULT_SANDBOX.into()),
        )
        .with_network(kael_shared::infrastructure::env_file::lookup("CODEX_NETWORK").is_none_or(|v| is_on(&v)))
        .with_git_write(kael_shared::infrastructure::env_file::lookup("CODEX_GIT_WRITE").is_none_or(|v| is_on(&v)))
        .with_persistent(kael_shared::infrastructure::env_file::lookup("CODEX_PERSISTENT").is_some_and(|v| is_on(&v)))
        .with_sessions_dir(super::codex_plan::codex_home().map(|h| h.join("sessions")));
        Self { watch_settings: true, ..codex }
    }

    /// Explicit binary and sandbox, for tests and callers that do not read the env.
    pub fn new(bin: impl Into<String>, sandbox: impl Into<String>) -> Self {
        Self { bin: bin.into(), sandbox: sandbox.into(), network: false, git_write: false, state: Mutex::new(TurnState::default()), leaves_out_one: AtomicBool::new(false), misses_plugins: Mutex::default(), mcp: Vec::new(), effort: None, persistent: false, streaming: false, copies: false, show_thinking: None, sessions_dir: None, watch_settings: false }
    }

    /// Allow network access inside the `workspace-write` sandbox.
    pub fn with_network(mut self, on: bool) -> Self {
        self.network = on;
        self
    }

    /// Allow writing the repository's git folder inside the `workspace-write` sandbox.
    pub fn with_git_write(mut self, on: bool) -> Self {
        self.git_write = on;
        self
    }

    /// Run turns in persistent mode.
    pub fn with_persistent(mut self, on: bool) -> Self {
        self.persistent = on;
        self
    }

    /// Where to find thread rollouts, for the real context size of a turn.
    pub fn with_sessions_dir(mut self, dir: Option<std::path::PathBuf>) -> Self {
        self.sessions_dir = dir;
        self
    }

    /// What the rollout records about the thread's last request: its size and the window
    /// Codex reported for the model that served it. One read of the rollout gives both.
    fn last_request(&self, thread_id: Option<&str>) -> Option<super::codex_context::RequestFacts> {
        super::codex_context::latest_request(self.sessions_dir.as_deref()?, thread_id?)
    }

    /// A poisoned lock only means another thread panicked mid-update; the state is
    /// plain data and the next turn resets it, so keep going.
    fn state(&self) -> MutexGuard<'_, TurnState> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl Backend for CodexBackend {
    fn provider(&self) -> ProviderId {
        ProviderId::Codex
    }

    fn command(&self, req: &TurnRequest) -> Command {
        let mut cmd = Command::new(&self.bin);
        self.app_server_args(&mut cmd, &req.dir);
        cmd.current_dir(&req.dir);
        cmd
    }

    /// They are writable roots of the sandbox (see [`CodexBackend::workspace_write_config`]).
    fn reaches_extra_dirs(&self) -> bool {
        true
    }

    fn supports_mcp(&self) -> bool {
        true
    }

    /// The `initialize` request; the prompt follows in `turn/start` once the thread is open.
    fn stdin_payload(&self, req: &TurnRequest) -> Option<String> {
        Some(self.start(req))
    }

    fn interactive(&self) -> bool {
        true
    }

    fn set_unattended(&self, unattended: Option<bool>) {
        self.state().unattended = unattended;
    }

    /// `turn/steer` adds a typed message to the running turn, as Claude Code's stdin does.
    fn steerable(&self) -> bool {
        true
    }

    fn steer_line(&self, text: &str) -> Option<String> {
        self.steer_request(text)
    }

    fn refine_capabilities(&self, capabilities: &mut crate::Capabilities) {
        let supported = crate::Capability::from_legacy(true);
        capabilities.streaming = supported;
        capabilities.questions = supported;
        capabilities.elicitation = supported;
        capabilities.session_create = supported;
        capabilities.session_resume = supported;
        capabilities.images = supported;
        capabilities.effort = supported;
        capabilities.models = supported;
        capabilities.usage = supported;
        capabilities.persistent_execution = crate::Capability::from_legacy(false);
    }

    fn permission_response(&self, req: &PermissionRequest, decision: &Decision) -> Option<String> {
        self.permission_answer(req, decision)
    }

    fn elicitation_response(&self, req: &ElicitationRequest, answer: &ElicitationAnswer) -> Option<String> {
        self.elicitation_answer(req, answer)
    }

    fn question_response(&self, req: &kael_approval::domain::question::QuestionRequest, answers: &[kael_approval::domain::question::Answer]) -> Option<String> {
        self.question_answer(req, answers)
    }

    fn take_responses(&self) -> Vec<String> {
        std::mem::take(&mut self.state().outbound)
    }

    fn attach_mcp(&mut self, mcp: &McpAttachment) {
        self.mcp.push(mcp.clone());
    }

    fn copy_session(&mut self, _started_in: Option<&std::path::Path>) -> bool {
        self.copies = true;
        true
    }

    fn set_effort(&mut self, effort: crate::Effort) {
        self.effort = Some(effort);
    }

    fn set_persistent(&mut self, on: bool) {
        self.persistent = on;
    }

    fn persistent(&self) -> bool {
        self.persistent
    }

    fn set_streaming(&mut self, on: bool) {
        self.streaming = on;
    }

    fn set_show_thinking(&mut self, on: bool) {
        self.show_thinking = Some(on);
    }

    fn parse_line(&self, line: &str) -> Vec<Event> {
        let Ok(message) = serde_json::from_str::<Value>(line) else { return vec![] };
        self.on_message(&message)
    }

    fn classify_error(&self, message: &str) -> ErrorKind {
        errors::classify_error(message)
    }
}
