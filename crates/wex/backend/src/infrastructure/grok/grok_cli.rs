//! xAI Grok Build backend: `grok --single=<prompt> --output-format streaming-messages-json`,
//! or for a delegated worker `grok agent stdio` over ACP (see [`GrokBackend::over_acp`]).
//!
//! Written from the official docs only, never against a recorded run (see
//! `tests/fixtures/grok/README.md`). Two choices follow from the docs:
//! - Headless Grok does not read stdin, so the prompt travels in the args. A prompt
//!   too long for one argument goes through the documented `--prompt-file <PATH>`
//!   instead (user guide 14-headless-mode.md), see [`PromptFiles`].
//! - `streaming-messages-json` is used instead of `streaming-json` because only it
//!   has one line holding the whole answer (`result`). `streaming-json` sends the
//!   answer as `text` fragments and its `end` line has no text, which a stateless
//!   [`Backend::parse_line`] cannot assemble without sharing state between turns.

use std::path::Path;
use std::sync::{Mutex, MutexGuard, PoisonError};

use tokio::process::Command;

use crate::infrastructure::plugin_hold::Holds;
use crate::infrastructure::protocol::acp::{Acp, Agent};
use crate::{Backend, Decision, ErrorKind, Event, PermissionRequest, PromptFiles, ProviderId, TurnRequest};
use self::saved::Known;

mod command;
mod errors;
pub mod key_home;
mod plugin_home;
mod saved;
mod stream_events;
#[cfg(test)]
pub(in crate::infrastructure) mod tests;


/// The variable the Grok CLI reads an xAI API key from, as an alternative to `grok login`.
pub const API_KEY_ENV: &str = "XAI_API_KEY";

/// How Grok starts a prompt whose MCP servers are not up yet. Left alone it begins at once and
/// refuses calls to them, and every turn is a new process with new servers; `blocking` has it
/// wait for them, 2 seconds at most (`MCP_STARTUP_GRACE` in Grok's source, not in its docs).
const MCP_START_ENV: &str = "MCP_INIT_STRATEGY";

pub struct GrokBackend {
    pub bin: String,
    /// Prompt files of the current turn; one instance serves one turn.
    prompts: PromptFiles,
    /// Variables the child needs that may live only in `~/.kael.env` (the API key),
    /// which the child process would not otherwise see.
    extra_env: Vec<(String, String)>,
    /// `Some` when the turn runs over ACP (`grok agent stdio`, see [`GrokBackend::over_acp`]):
    /// its tool questions then reach the host's approver instead of being decided by the CLI.
    acp: Option<Mutex<Acp>>,
    /// `--reasoning-effort` for a headless turn, when the person set one; over ACP the same
    /// level is handed to [`Acp::set_effort`].
    effort: Option<crate::Effort>,
    /// A headless turn goes on in a copy of its session; over ACP [`Acp::copy_session`] knows.
    copies: bool,
    /// Why the turn that was asked for last must not start.
    refused: Mutex<Option<String>>,
}

impl GrokBackend {
    pub fn new(bin: impl Into<String>) -> Self {
        Self { bin: bin.into(), prompts: PromptFiles::default(), extra_env: Vec::new(), acp: None, effort: None, copies: false, refused: Mutex::default() }
    }

    /// Run over ACP (`grok agent stdio`) instead of headless `--single`. Headless Grok decides
    /// shell commands itself and denies them with nobody to ask; over ACP each question goes to
    /// the host's approver, so interactive sessions and delegated workers use ACP while
    /// non-interactive runs (`-p`, piped input) keep headless `--single`.
    pub fn over_acp(mut self) -> Self {
        self.acp = Some(Mutex::new(Acp::for_agent(Agent::Grok)));
        self
    }

    /// A poisoned lock only means an earlier parse panicked; `start` resets the state.
    fn acp(&self) -> Option<MutexGuard<'_, Acp>> {
        self.acp.as_ref().map(|m| m.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// Pass these variables to the CLI (see `extra_env`).
    pub fn with_env(mut self, env: Vec<(String, String)>) -> Self {
        self.extra_env = env;
        self
    }

    /// The variables of a turn: it goes without the plugins that wait for the person's yes.
    /// Where that can't be done, or Grok wouldn't start that way, the turn is refused.
    fn env(&self, req: &TurnRequest) -> Vec<(String, String)> {
        let holds = Holds::of(&req.dir, &req.extra_dirs);
        let held = holds.grok;
        let mut why = None;
        let without = plugin_home::without(&held, &Known::of(&req.dir, &holds.servers_of_groks), &self.extra_env).unwrap_or_else(|error| {
            why = Some(format!("Grok has to go without {}, which waits for your yes, but {error}", held.join(", ")));
            Vec::new()
        });
        let has_key_home = self.extra_env.iter().any(|(name, _)| name == key_home::HOME_ENV);
        if let Some(profile) = Some(()).filter(|()| has_key_home || !held.is_empty()).and_then(|()| plugin_home::sandbox(&self.extra_env)) {
            why = Some(match held.is_empty() {
                true => format!("Grok doesn't start in its sandbox ({profile}) with your XAI_API_KEY while you're signed in to Grok too: sign out with `grok logout`, or take the key out"),
                false => format!("Grok doesn't start in its sandbox ({profile}) while Kael keeps a plugin from it. Look at {} in /plugins and say yes, or turn it off in Grok", held.join(", ")),
            });
        }
        *self.refused.lock().unwrap_or_else(PoisonError::into_inner) = why;
        [self.extra_env.clone(), without].concat()
    }

    /// Grok Build with the user's own login or `XAI_API_KEY`; the binary can be
    /// overridden with `GROK_BIN`.
    pub fn grok() -> Self {
        Self::new(kael_shared::infrastructure::env_file::lookup("GROK_BIN").unwrap_or_else(|| "grok".into()))
    }
}

/// `XAI_API_KEY` when it is set in the environment OR in `~/.kael.env`, so a key
/// kept only in that file still reaches the CLI (and the probe agrees).
pub fn auth_env(lookup: &dyn Fn(&str) -> Option<String>) -> Vec<(String, String)> {
    lookup(API_KEY_ENV).filter(|v| !v.trim().is_empty()).map(|v| (API_KEY_ENV.to_string(), v)).into_iter().collect()
}

/// Whether Grok has ever stored state for this user (`<home>/.grok`). Lets an
/// availability probe guess "installed and used" without running the binary,
/// which is a lazy installer on some machines. `GROK_HOME` is not consulted.
pub fn session_dir_exists(home: &Path) -> bool {
    home.join(".grok").exists()
}

impl Backend for GrokBackend {
    fn provider(&self) -> ProviderId {
        ProviderId::Grok
    }

    fn command(&self, req: &TurnRequest) -> Command {
        if self.acp.is_none() {
            return self.turn_command(req);
        }
        let mut cmd = Command::new(&self.bin);
        let env = self.env(req);
        let is_held = env.len() > self.extra_env.len();
        cmd.args(if is_held { &["agent", "--no-leader", "stdio"][..] } else { &["agent", "stdio"] }).current_dir(&req.dir).envs(env);
        if std::env::var_os(MCP_START_ENV).is_none() {
            cmd.env(MCP_START_ENV, "blocking");
        }
        cmd
    }

    /// Headless Grok ignores piped stdin (the prompt is in the args); over ACP stdin carries
    /// the protocol, starting with `initialize`.
    fn stdin_payload(&self, req: &TurnRequest) -> Option<String> {
        self.acp().map(|mut acp| acp.start(req))
    }

    fn refusal(&self) -> Option<crate::TurnError> {
        let why = self.refused.lock().unwrap_or_else(PoisonError::into_inner).clone();
        Some(crate::TurnError::new(ErrorKind::Other, why?))
    }

    fn afterwards(&self) -> Option<String> {
        plugin_home::told(&self.extra_env)
    }

    fn cleanup(&self) {
        self.prompts.cleanup();
    }

    fn parse_line(&self, line: &str) -> Vec<Event> {
        match self.acp() {
            Some(mut acp) => acp.parse_line(line),
            None => stream_events::parse_line(line, self.copies),
        }
    }

    /// Only through ACP (`grok agent stdio`), once the session advertises `additionalDirectories`:
    /// headless Grok has no flag for extra folders, and unadvertised ACP sessions cannot reach them.
    fn reaches_extra_dirs(&self) -> bool {
        self.acp().is_some_and(|acp| acp.takes_dirs())
    }

    fn interactive(&self) -> bool {
        self.acp.is_some()
    }

    fn supports_mcp(&self) -> bool {
        self.acp.is_some()
    }

    fn attach_mcp(&mut self, mcp: &crate::McpAttachment) {
        if let Some(mut acp) = self.acp() {
            acp.attach_mcp(mcp);
        }
    }

    fn refine_capabilities(&self, capabilities: &mut crate::Capabilities) {
        if let Some(acp) = self.acp() {
            acp.refine_capabilities(capabilities);
            return;
        }
        let supported = crate::Capability::from_legacy(true);
        let unsupported = crate::Capability::from_legacy(false);
        capabilities.streaming = unsupported;
        capabilities.questions = unsupported;
        capabilities.elicitation = unsupported;
        capabilities.multiselect = unsupported;
        capabilities.session_create = supported;
        capabilities.session_resume = supported;
        capabilities.images = unsupported;
        capabilities.effort = supported;
        capabilities.models = supported;
        capabilities.usage = supported;
        capabilities.persistent_execution = unsupported;
    }

    fn take_responses(&self) -> Vec<String> {
        self.acp().map(|mut acp| acp.drain()).unwrap_or_default()
    }

    fn permission_response(&self, req: &PermissionRequest, decision: &Decision) -> Option<String> {
        self.acp()?.answer(req, decision).map(|line| line.trim_end_matches('\n').to_string())
    }

    fn elicitation_response(&self, req: &crate::ElicitationRequest, answer: &crate::ElicitationAnswer) -> Option<String> {
        self.acp()?.elicitation_answer(req, answer)
    }

    fn classify_error(&self, message: &str) -> ErrorKind {
        errors::classify(message)
    }

    fn copy_session(&mut self, started_in: Option<&std::path::Path>) -> bool {
        self.copies = true;
        if let Some(mut acp) = self.acp() {
            acp.copy_session(started_in);
        }
        true
    }

    fn set_effort(&mut self, effort: crate::Effort) {
        self.effort = Some(effort);
        if let Some(mut acp) = self.acp() {
            acp.set_effort(effort);
        }
    }
}
