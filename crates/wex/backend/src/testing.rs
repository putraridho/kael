//! The scripted fake backend: a "CLI" that is a shell script printing canned lines, so the
//! runner, the turn engine, the delegator and the REPL are tested without any real CLI.
//!
//! Line grammar: `FIN:text` (finish), `COPIED:id` (the copy it was told to make), `FAIL:message`, `TOOL:summary`, `RESULT:ok` or
//! `RESULT:failed` (what the last tool call returned), `TEXT:text`,
//! `SWAP:served|requested` (the backend served another model than asked); any other line is
//! ignored. What differs between tests is set on the [`ScriptedCli`] itself.

use std::sync::{Arc, Mutex};

use tokio::process::Command;

use crate::Effort;
use crate::{classify, Backend, ErrorKind, Event, Finish, McpAttachment, ProviderId, TurnRequest, Usage};

/// What the session id of a finished turn is.
#[derive(Clone)]
pub enum SessionId {
    /// No session id.
    Absent,
    /// The same id for every provider.
    Fixed(&'static str),
    /// `sess-<provider>`.
    PerProvider,
}

type OnStart = Box<dyn Fn(&TurnRequest) + Send + Sync>;
type OnFail = Box<dyn Fn() + Send + Sync>;

/// MCP attachments a fake backend was given, with the provider that got each.
pub type Attached = Arc<Mutex<Vec<(ProviderId, McpAttachment)>>>;

/// A backend whose CLI is `sh -c <script>` in the request's directory.
pub struct ScriptedCli {
    provider: ProviderId,
    script: String,
    session_id: SessionId,
    usage: Usage,
    prompt_env: bool,
    on_start: Option<OnStart>,
    on_fail: Option<OnFail>,
    attached: Option<Attached>,
    steering: bool,
    asks: bool,
    effort: Option<Arc<Mutex<Vec<Effort>>>>,
    copies: Option<Arc<Mutex<Vec<ProviderId>>>>,
}

impl ScriptedCli {
    /// A fake of `provider` running `script`. A finished turn has session id `s1` and
    /// 7 output tokens, as the runner's own tests expect.
    pub fn new(provider: ProviderId, script: impl Into<String>) -> Self {
        Self {
            provider,
            script: script.into(),
            session_id: SessionId::Fixed("s1"),
            usage: Usage { output_tokens: 7, ..Usage::default() },
            prompt_env: false,
            on_start: None,
            on_fail: None,
            attached: None,
            steering: false,
            asks: false,
            effort: None,
            copies: None,
        }
    }

    /// Take messages mid-turn on stdin, each as a line `MSG:<text>`; the script reports one it
    /// took by printing `ECHO:<text>`.
    pub fn steering(mut self) -> Self {
        self.steering = true;
        self
    }

    /// Behave like a Grok whose questions about tools reach the person.
    pub fn asking(mut self) -> Self {
        self.asks = true;
        self
    }

    /// The session id a finished turn reports.
    pub fn session_id(mut self, id: SessionId) -> Self {
        self.session_id = id;
        self
    }

    /// The usage a finished turn reports.
    pub fn usage(mut self, usage: Usage) -> Self {
        self.usage = usage;
        self
    }

    /// Give the script the prompt and the session it was asked to resume, as `FAKE_PROMPT`
    /// and `FAKE_SESSION_ID`.
    pub fn with_prompt_env(mut self) -> Self {
        self.prompt_env = true;
        self
    }

    /// Call `f` with each request, as the command for it is built.
    pub fn on_start(mut self, f: impl Fn(&TurnRequest) + Send + Sync + 'static) -> Self {
        self.on_start = Some(Box::new(f));
        self
    }

    /// Call `f` each time the script prints a `FAIL:` line.
    pub fn on_fail(mut self, f: impl Fn() + Send + Sync + 'static) -> Self {
        self.on_fail = Some(Box::new(f));
        self
    }

    /// Behave like a CLI with an effort control, and record each level it is given.
    pub fn recording_effort(mut self, given: Arc<Mutex<Vec<Effort>>>) -> Self {
        self.effort = Some(given);
        self
    }

    /// Behave like a CLI that can copy a conversation, and record each time it is told to.
    pub fn copying(mut self, told: Arc<Mutex<Vec<ProviderId>>>) -> Self {
        self.copies = Some(told);
        self
    }

    /// Behave like a CLI that can take an MCP server (claude, deepseek, codex), and record
    /// each attachment in `attached`.
    pub fn recording_mcp(mut self, attached: Attached) -> Self {
        self.attached = Some(attached);
        self
    }
}

impl Backend for ScriptedCli {
    fn provider(&self) -> ProviderId {
        self.provider
    }

    fn command(&self, req: &TurnRequest) -> Command {
        if let Some(f) = &self.on_start {
            f(req);
        }
        let mut c = Command::new("sh");
        c.arg("-c").arg(&self.script).current_dir(&req.dir).env("JEV_FAILURE_LOG", "");
        if self.prompt_env {
            c.env("FAKE_PROMPT", &req.prompt).env("FAKE_SESSION_ID", req.session_id.as_deref().unwrap_or(""));
        }
        c
    }

    fn parse_line(&self, line: &str) -> Vec<Event> {
        let ev = match line.trim_end().split_once(':') {
            Some(("COPIED", id)) => Event::Copied(id.into()),
            Some(("FIN", t)) => Event::Finished(Finish {
                text: t.into(),
                session_id: match &self.session_id {
                    SessionId::Absent => None,
                    SessionId::Fixed(id) => Some((*id).into()),
                    SessionId::PerProvider => Some(format!("sess-{}", self.provider)),
                },
                usage: self.usage,
            }),
            Some(("FAIL", m)) => {
                if let Some(f) = &self.on_fail {
                    f();
                }
                Event::Failed { message: m.into() }
            }
            Some(("TOOL", t)) => Event::Tool(t.into()),
            Some(("RESULT", t)) => Event::ToolResult { ok: t != "failed", text: String::new(), exit: None },
            Some(("FAILED", t)) => Event::ToolResult { ok: false, text: t.into(), exit: None },
            Some(("TEXT", t)) => Event::Text(t.into()),
            Some(("ECHO", t)) => Event::Steered(t.into()),
            Some(("SWAP", t)) => match t.split_once('|') {
                Some((served, requested)) => Event::ModelSwap(crate::ModelSwap { served: served.into(), requested: requested.into() }),
                None => return vec![],
            },
            _ => return vec![],
        };
        vec![ev]
    }

    fn classify_error(&self, message: &str) -> ErrorKind {
        classify(message)
    }

    fn steerable(&self) -> bool {
        self.steering
    }

    fn steer_line(&self, text: &str) -> Option<String> {
        self.steering.then(|| format!("MSG:{text}"))
    }

    /// A CLI that takes lines on stdin ends its prompt with one, as the real ones do.
    fn stdin_payload(&self, req: &TurnRequest) -> Option<String> {
        Some(if self.steering { format!("{}\n", req.prompt) } else { req.prompt.clone() })
    }

    fn refine_capabilities(&self, capabilities: &mut crate::Capabilities) {
        capabilities.effort = crate::Capability::from_legacy(self.effort.is_some());
    }

    fn set_effort(&mut self, effort: Effort) {
        if let Some(given) = &self.effort {
            given.lock().unwrap().push(effort);
        }
    }

    fn copy_session(&mut self, _started_in: Option<&std::path::Path>) -> bool {
        if let Some(told) = &self.copies {
            told.lock().unwrap().push(self.provider);
        }
        self.copies.is_some()
    }

    fn supports_mcp(&self) -> bool {
        self.attached.is_some() && matches!(self.provider, ProviderId::Claude | ProviderId::DeepSeek | ProviderId::OpenCodeGo | ProviderId::Codex) || self.asks
    }

    /// Like the real CLIs: Grok's headless CLI has no flag for extra folders.
    fn reaches_extra_dirs(&self) -> bool {
        self.provider != ProviderId::Grok
    }

    fn attach_mcp(&mut self, mcp: &McpAttachment) {
        if let Some(attached) = &self.attached {
            attached.lock().unwrap().push((self.provider, mcp.clone()));
        }
    }
}
