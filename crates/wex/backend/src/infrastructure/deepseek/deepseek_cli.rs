//! DeepSeek Harness backend: `dsh --profile acp` over ACP.
//!
//! DeepSeek's own harness (`dsh`) is what serves the two DeepSeek models. It speaks ACP over
//! stdio, so tool approvals reach the host's approver and a session may be resumed. Unlike
//! Antigravity and Grok, `dsh` has no `session/set_model` or `session/set_mode`: the model and
//! the reasoning effort are `session/set_config_option` requests (see [`Acp::parse_deepseek`]).
//!
//! The `claude` CLI pointed at `https://api.deepseek.com/anthropic` remains the fallback on a
//! machine without `dsh` (see [`kael_backend::infrastructure::select::deepseek_env`]); the
//! factory chooses between them with [`choose_deepseek_flavor`].

use std::sync::{Mutex, MutexGuard, PoisonError};

use tokio::process::Command;

use crate::infrastructure::ask_mcp::{self, AskChannel};
use crate::infrastructure::protocol::acp::{Acp, Agent};
use crate::{Backend, Decision, ErrorKind, Event, McpAttachment, PermissionRequest, ProviderId, TurnRequest};

mod errors;

/// The variable the DeepSeek Harness reads an API key from (`deepseek-official` route).
pub const API_KEY_ENV: &str = "DEEPSEEK_API_KEY";

/// A `dsh --profile acp` turn runner. One instance serves one turn, like [`GeminiBackend`] and
/// [`GrokBackend`]: the ACP state is per-turn and `Backend::parse_line` takes `&self`.
pub struct DeepSeekBackend {
    pub bin: String,
    acp: Mutex<Acp>,
    /// Variables the child needs that may live only in `~/.kael.env` (the API key),
    /// which the child process would not otherwise see.
    extra_env: Vec<(String, String)>,
    /// Where the model's `ask_user` questions arrive (see [`DeepSeekBackend::with_questions`]).
    ask: Option<AskChannel>,
}

impl DeepSeekBackend {
    pub fn new(bin: impl Into<String>) -> Self {
        Self { bin: bin.into(), acp: Mutex::new(Acp::for_agent(Agent::DeepSeek)), extra_env: Vec::new(), ask: None }
    }

    /// Give the model the `ask_user` tool, whose questions reach the question card, when
    /// someone can answer them (`on`) and this program can serve the tool: the harness has no
    /// question tool of its own.
    pub fn with_questions(mut self, on: bool) -> Self {
        if on {
            if let Some((channel, mcp)) = ask_mcp::mount() {
                self.acp.get_mut().unwrap_or_else(PoisonError::into_inner).attach_mcp(&mcp);
                self.ask = Some(channel);
            }
        }
        self
    }

    /// Pass these variables to the CLI (see `extra_env`).
    pub fn with_env(mut self, env: Vec<(String, String)>) -> Self {
        self.extra_env = env;
        self
    }

    /// The DeepSeek Harness; the binary is `DSH_BIN` else `dsh`.
    pub fn dsh() -> Self {
        Self::new(kael_shared::infrastructure::env_file::lookup("DSH_BIN").unwrap_or_else(|| "dsh".into()))
    }

    /// A poisoned lock only means an earlier parse panicked; `start` resets the state.
    fn acp(&self) -> MutexGuard<'_, Acp> {
        self.acp.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// `DEEPSEEK_API_KEY` when it is set in the environment OR in `~/.kael.env`, so a key
/// kept only in that file still reaches the CLI (and the probe agrees).
pub fn auth_env(lookup: &dyn Fn(&str) -> Option<String>) -> Vec<(String, String)> {
    lookup(API_KEY_ENV).filter(|v| !v.trim().is_empty()).map(|v| (API_KEY_ENV.to_string(), v)).into_iter().collect()
}

impl Backend for DeepSeekBackend {
    fn provider(&self) -> ProviderId {
        ProviderId::DeepSeek
    }

    fn command(&self, req: &TurnRequest) -> Command {
        let mut cmd = Command::new(&self.bin);
        cmd.args(["--profile", "acp"]).current_dir(&req.dir).envs(self.extra_env.iter().map(|(k, v)| (k.as_str(), v.as_str())));
        cmd
    }

    fn stdin_payload(&self, req: &TurnRequest) -> Option<String> {
        Some(self.acp().start(req))
    }

    fn parse_line(&self, line: &str) -> Vec<Event> {
        self.acp().parse_line(line)
    }

    fn interactive(&self) -> bool {
        true
    }

    fn refine_capabilities(&self, capabilities: &mut crate::Capabilities) {
        self.acp().refine_capabilities(capabilities);
    }

    /// `dsh --profile acp` mounts the delegate tool from `session/new`'s `mcpServers`, so the
    /// DeepSeek planner can delegate like Claude and Codex can.
    /// Through ACP's `additionalDirectories`, when `dsh` advertises it.
    fn reaches_extra_dirs(&self) -> bool {
        true
    }

    fn supports_mcp(&self) -> bool {
        true
    }

    fn attach_mcp(&mut self, mcp: &McpAttachment) {
        let mut acp = self.acp();
        acp.attach_mcp(mcp);
    }

    fn take_responses(&self) -> Vec<String> {
        self.acp().drain()
    }

    fn set_unattended(&self, unattended: Option<bool>) {
        self.acp().set_unattended(unattended);
    }

    fn consumed(&self) -> Option<crate::Usage> {
        self.acp().consumed()
    }

    fn permission_response(&self, req: &PermissionRequest, decision: &Decision) -> Option<String> {
        self.acp().answer(req, decision).map(|line| line.trim_end_matches('\n').to_string())
    }

    fn question_response(&self, req: &kael_approval::domain::question::QuestionRequest, answers: &[kael_approval::domain::question::Answer]) -> Option<String> {
        if let Some(channel) = &self.ask {
            channel.answer(req, answers);
        }
        None
    }

    fn side_questions(&self) -> Vec<Event> {
        ask_mcp::side_questions(self.ask.as_ref())
    }

    fn has_side_questions(&self) -> bool {
        self.ask.is_some()
    }

    fn elicitation_response(&self, req: &crate::ElicitationRequest, answer: &crate::ElicitationAnswer) -> Option<String> {
        self.acp().elicitation_answer(req, answer)
    }

    fn classify_error(&self, message: &str) -> ErrorKind {
        errors::classify(message)
    }

    fn set_effort(&mut self, effort: crate::Effort) {
        let mut acp = self.acp();
        acp.set_effort(effort);
    }
}
