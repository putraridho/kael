//! Gemini backend. Google ships two headless CLIs for Gemini models and a user may
//! have either logged in: `gemini` (Gemini CLI) and `agy` (Antigravity CLI, which
//! replaced Gemini CLI for free-tier and Google One users on 2026-06-18). Both are
//! one provider ([`ProviderId::Gemini`]), so one struct serves both and only the
//! flags and event shapes that genuinely differ branch on [`Flavor`].
//!
//! Gemini CLI uses headless stream-json. Antigravity uses ACP so tool approvals
//! reach the host instead of being silently denied by print mode. The legacy
//! headless fixtures remain as regression evidence; see `tests/fixtures/agy/README.md`.

use std::sync::{Mutex, MutexGuard, PoisonError};

use tokio::process::Command;

use crate::{classify_common, Backend, Decision, ErrorKind, Event, PermissionRequest, ProviderId, TurnRequest};

pub mod auth;
mod command;
pub(in crate::infrastructure) mod errors;
pub(in crate::infrastructure) mod stream_events;

use command::{bin_from_env, gemini_args};
use errors::{classify_text, is_third_party_quota, reset_after};

#[cfg(test)]
mod tests;

/// Which of Google's two CLIs a [`GeminiBackend`] drives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flavor {
    GeminiCli,
    Antigravity,
}

/// What a blank answer is called, so [`classify_text`] can map it to `Empty`.
const EMPTY_ANSWER: &str = "the CLI returned an empty response";

/// What the current turn has said so far. Gemini CLI's `result` event carries no
/// answer text, only stats, so the answer must be rebuilt from the `message`
/// deltas that came before it.
#[derive(Default)]
struct Pending {
    /// Assistant text since the last tool call (the final answer once `result` arrives).
    text: String,
    session_id: Option<String>,
    /// Last `error` event, kept because an empty reply ends with a bare error `result`.
    notice: Option<String>,
}

/// A Gemini CLI or Antigravity CLI turn runner.
///
/// Holds per-turn parse state (Gemini CLI streams the answer in pieces, and
/// [`Backend::parse_line`] takes `&self`), so use one instance per turn: a second
/// turn running at the same time on the same instance would mix their text. The
/// constructors are cheap. Build with [`GeminiBackend::new`] or the `gemini_cli` /
/// `antigravity` constructors, not a struct literal.
pub struct GeminiBackend {
    pub flavor: Flavor,
    pub bin: String,
    pending: Mutex<Pending>,
    acp: Mutex<crate::infrastructure::protocol::acp::Acp>,
    /// Variables the child needs that may live only in `~/.kael.env` (an API key),
    /// which the child process would not otherwise see.
    extra_env: Vec<(String, String)>,
    /// Antigravity only: where the model's `ask_user` questions arrive (see
    /// [`GeminiBackend::with_questions`]).
    ask: Option<crate::infrastructure::ask_mcp::AskChannel>,
}

impl GeminiBackend {
    pub fn new(flavor: Flavor, bin: impl Into<String>) -> Self {
        Self {
            flavor,
            bin: bin.into(),
            pending: Mutex::new(Pending::default()),
            acp: Mutex::default(),
            extra_env: Vec::new(),
            ask: None,
        }
    }

    /// Antigravity: give the model the `ask_user` tool, whose questions reach the question card,
    /// when someone can answer them (`on`) and this program can serve the tool. Antigravity has
    /// no question tool of its own. Gemini CLI's headless mode takes no MCP server, so it stays
    /// without one.
    pub fn with_questions(mut self, on: bool) -> Self {
        if on && self.flavor == Flavor::Antigravity {
            if let Some((channel, mcp)) = crate::infrastructure::ask_mcp::mount() {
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

    /// Gemini CLI; the binary is `GEMINI_BIN` else `gemini`.
    pub fn gemini_cli() -> Self {
        Self::new(Flavor::GeminiCli, bin_from_env("GEMINI_BIN", "gemini"))
    }

    /// Antigravity CLI; the binary is `AGY_BIN` else `agy`.
    pub fn antigravity() -> Self {
        Self::new(Flavor::Antigravity, bin_from_env("AGY_BIN", "agy"))
    }

    /// A poisoned lock only means an earlier parse panicked; the state is plain
    /// text and every `init` resets it, so carrying on is safe.
    fn pending(&self) -> MutexGuard<'_, Pending> {
        self.pending.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn args(&self, req: &TurnRequest) -> Vec<String> {
        match self.flavor {
            Flavor::GeminiCli => gemini_args(req),
            Flavor::Antigravity => {
                let mut args = vec!["acp".into()];
                for dir in &req.extra_dirs {
                    args.push("--add-dir".into());
                    args.push(dir.to_string_lossy().into_owned());
                }
                args
            }
        }
    }
}

impl Backend for GeminiBackend {
    fn provider(&self) -> ProviderId {
        ProviderId::Gemini
    }

    fn command(&self, req: &TurnRequest) -> Command {
        let mut cmd = Command::new(&self.bin);
        cmd.args(self.args(req)).current_dir(&req.dir);
        cmd.envs(self.extra_env.iter().map(|(k, v)| (k.as_str(), v.as_str())));
        cmd
    }

    fn stdin_payload(&self, req: &TurnRequest) -> Option<String> {
        match self.flavor {
            Flavor::GeminiCli => Some(crate::prompt_with_images(req)),
            Flavor::Antigravity => Some(self.acp.lock().unwrap_or_else(PoisonError::into_inner).start(req)),
        }
    }

    fn parse_line(&self, line: &str) -> Vec<Event> {
        match self.flavor {
            Flavor::GeminiCli => self.gemini_line(line),
            Flavor::Antigravity => self.acp.lock().unwrap_or_else(PoisonError::into_inner).parse_line(line),
        }
    }

    /// Gemini CLI takes `--include-directories`; Antigravity takes ACP's
    /// `additionalDirectories` when it advertises it.
    fn reaches_extra_dirs(&self) -> bool {
        true
    }

    /// Antigravity mounts the delegate tool from ACP's `mcpServers`, which every ACP agent must
    /// take over stdio; Gemini CLI's headless mode has no way to be given it. If `agy` refuses
    /// it, the turn opens its session again without it and runs without workers.
    fn supports_mcp(&self) -> bool {
        self.flavor == Flavor::Antigravity
    }

    fn attach_mcp(&mut self, mcp: &crate::McpAttachment) {
        if self.flavor == Flavor::Antigravity {
            self.acp.lock().unwrap_or_else(PoisonError::into_inner).attach_mcp(mcp);
        }
    }

    fn interactive(&self) -> bool {
        self.flavor == Flavor::Antigravity
    }

    fn refine_capabilities(&self, capabilities: &mut crate::Capabilities) {
        if self.flavor == Flavor::Antigravity {
            self.acp.lock().unwrap_or_else(PoisonError::into_inner).refine_capabilities(capabilities);
            return;
        }
        let supported = crate::Capability::from_legacy(true);
        let unsupported = crate::Capability::from_legacy(false);
        capabilities.streaming = supported;
        capabilities.questions = unsupported;
        capabilities.elicitation = unsupported;
        capabilities.multiselect = unsupported;
        capabilities.session_create = supported;
        capabilities.session_resume = supported;
        capabilities.images = unsupported;
        capabilities.effort = unsupported;
        capabilities.models = supported;
        capabilities.usage = supported;
        capabilities.persistent_execution = unsupported;
    }

    fn take_responses(&self) -> Vec<String> {
        self.acp.lock().unwrap_or_else(PoisonError::into_inner).drain()
    }

    fn set_unattended(&self, unattended: Option<bool>) {
        self.acp.lock().unwrap_or_else(PoisonError::into_inner).set_unattended(unattended);
    }

    fn consumed(&self) -> Option<crate::Usage> {
        self.acp.lock().unwrap_or_else(PoisonError::into_inner).consumed()
    }

    fn permission_response(&self, req: &PermissionRequest, decision: &Decision) -> Option<String> {
        self.acp.lock().unwrap_or_else(PoisonError::into_inner).answer(req, decision)
            .map(|line| line.trim_end_matches('\n').to_string())
    }

    fn question_response(&self, req: &kael_approval::domain::question::QuestionRequest, answers: &[kael_approval::domain::question::Answer]) -> Option<String> {
        if let Some(channel) = &self.ask {
            channel.answer(req, answers);
        }
        None
    }

    fn side_questions(&self) -> Vec<Event> {
        crate::infrastructure::ask_mcp::side_questions(self.ask.as_ref())
    }

    fn has_side_questions(&self) -> bool {
        self.ask.is_some()
    }

    fn elicitation_response(&self, req: &crate::ElicitationRequest, answer: &crate::ElicitationAnswer) -> Option<String> {
        self.acp.lock().unwrap_or_else(PoisonError::into_inner).elicitation_answer(req, answer)
    }

    /// Antigravity copies a conversation over ACP (since agy 1.5.23). Gemini CLI has no way to.
    fn copy_session(&mut self, started_in: Option<&std::path::Path>) -> bool {
        let copies = self.flavor == Flavor::Antigravity;
        if copies {
            self.acp.lock().unwrap_or_else(PoisonError::into_inner).copy_session(started_in);
        }
        copies
    }

    /// Antigravity sets it over ACP when its session advertises an effort option; Gemini CLI has
    /// no effort control, so its turns keep the CLI's default.
    fn set_effort(&mut self, effort: crate::Effort) {
        if self.flavor == Flavor::Antigravity {
            self.acp.lock().unwrap_or_else(PoisonError::into_inner).set_effort(effort);
        }
    }

    fn classify_error(&self, message: &str) -> ErrorKind {
        if is_third_party_quota(message) {
            return ErrorKind::ModelQuota { resets_at: reset_after(message).map(String::into_boxed_str) };
        }
        match classify_common(message).or_else(|| classify_text(message)) {
            Some(ErrorKind::Quota { resets_at: None }) => ErrorKind::Quota { resets_at: reset_after(message) },
            Some(kind) => kind,
            None => crate::classify_fallback(message),
        }
    }
}
