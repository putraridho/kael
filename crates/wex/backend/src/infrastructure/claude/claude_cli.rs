//! Claude Code backend: `claude -p --output-format stream-json --verbose`. The same
//! CLI also serves Anthropic-compatible APIs (DeepSeek) when started with extra env
//! vars, so one struct covers every provider that speaks Claude Code's stream.
//!
//! In a session ([`ClaudeBackend::in_session`], what `kael` uses) the CLI runs with
//! `--input-format stream-json --permission-prompt-tool stdio`: instead of denying a tool
//! call that needs approval it sends a `control_request` (`can_use_tool`) on stdout and
//! waits for a `control_response` on stdin, so `kael` can ask the person. Recorded
//! lines are in `tests/fixtures/claude/`. The CLI can withdraw a question it asked
//! (`{"type":"control_cancel_request","request_id":...}`, from the protocol schema) when the
//! turn is interrupted or something else settled it; no answer is sent for it then.
//! Headless uses (the gateway, workers, `ask`) and a `kael` run nobody can answer
//! (`kael -p`, piped input; see [`kael_providers::application::provider_registry::run_backends`]) keep plain `-p`,
//! where the CLI itself denies what is not allowed.


use kael_shared::domain::kbd::{text, word};
use std::future::Future;
use std::pin::Pin;

use serde_json::{json, Value};
use tokio::process::Command;

use crate::{
    classify, Backend, Decision, ErrorKind, Event, McpAttachment, PermissionRequest, ProviderId, TurnError, TurnRequest,
};

pub mod builtin_tools;
mod command;
mod elicitation_wire;
mod hidden_tools;
pub mod mcp_config;
mod permission_wire;
mod question_wire;
mod service;
mod stream_events;
mod stream_input;
pub mod tool_summary;

use super::service_relay::{Door, STOPPED, UNREACHED};
use permission_wire::{permission_request, withdrawn_request};
use stream_events::{assistant_events, compaction_note, plan_of, result_event, stream_delta, stream_delta_line, user_events};

#[cfg(test)]
mod tests;

/// The note in full, with `$questions`: what the model is told about asking the user.
macro_rules! session_note {
    ($questions:literal) => {
        text!(
            "You are running inside Kael, a terminal router for coding models, not in the Claude Code terminal UI. ",
            "When a tool call needs approval, Kael asks the user in the terminal by itself: just make the call, and if it is denied, say what you need and why. ",
            "The user manages permission rules with Kael's /permissions command and the permission mode (ask, edit, plan, auto) with /mode or ", word::SHIFT_TAB, ". ",
            "Never tell the user to use Claude Code interface features such as /config or plugin commands: Kael does not have them. ",
            "Read and change files with Read and Edit, not sed or heredocs; search with Grep or Glob if you have them, else grep or find. Keep shell commands plain: scripts are asked about every time. ",
            $questions,
            " Wait for commands to finish before you answer: you cannot speak again until the user writes, so never promise to report back later."
        )
    };
}

/// What the model is told about where it runs. A constant, so the text is byte-identical
/// on every turn and the prompt cache holds.
pub const SESSION_NOTE: &str = session_note!("Ask the user questions in your reply, not with a tool.");

/// [`SESSION_NOTE`] for a session that shows the `AskUserQuestion` tool to the person
/// ([`ClaudeBackend::asking_questions`]).
pub const SESSION_NOTE_ASKING: &str = session_note!("When you need the user to choose between options, you may use the AskUserQuestion tool: Kael shows it in the terminal. Otherwise ask in your reply.");

/// The environment variable that sets Claude Code's thinking budget in tokens.
const THINKING_ENV: &str = "MAX_THINKING_TOKENS";
/// What ran Claude Code, which it writes into each chat. Where Kael itself runs in a Claude Code
/// session it is set for that one, and Kael's own turns would pass for the person's.
const ENTRYPOINT_ENV: &str = "CLAUDE_CODE_ENTRYPOINT";

/// Where a turn's model sends the CLI when the address depends on the model (uncensored turns'
/// hosts): the id to pass with `--model` and the environment that points at the API.
pub type Route = fn(&str) -> (String, Vec<(String, String)>);

/// Asks a provider's own service about a failed turn (see [`Backend::settle_error`]).
pub type Settle = fn(TurnError) -> Pin<Box<dyn Future<Output = TurnError> + Send>>;

pub struct ClaudeBackend {
    pub bin: String,
    pub provider: ProviderId,
    /// The service and key of another provider, as the variables that name them (`ANTHROPIC_BASE_URL`
    /// and so on; the child gets Kael's relay in their place, see [`service`]), and whatever else
    /// its child gets.
    pub env: Vec<(String, String)>,
    /// Set for a profile whose API depends on the turn's model; then [`ClaudeBackend::env`]
    /// is not used.
    route: Option<Route>,
    settle: Option<Settle>,
    pub allowed_tools: Option<String>,
    /// The built-in tools offered to the model (`--tools`), from `CODE_CLAUDE_TOOLS`.
    pub builtin_tools: builtin_tools::BuiltinTools,
    /// The attached servers (the orchestration planner's delegate tool, the plan): their config
    /// files go to `--mcp-config`, their names say which tools need no prompt.
    mcp: Vec<McpAttachment>,
    /// The calls of the turn whose rows and results are not shown.
    hidden: hidden_tools::HiddenCalls,
    /// Run as a `kael` session: tool approvals are asked to the host and the model is
    /// told where it runs.
    interactive: bool,
    /// Stdin stays open for messages typed during the turn, without the host prompt protocol:
    /// a delegated worker the person may steer, whose tool calls Claude Code still decides
    /// alone (see [`ClaudeBackend::steering_only`]).
    steering: bool,
    /// The person is shown `AskUserQuestion` (a session with a screen for it): the tool stays
    /// on and its requests go to the approver's questioner. Only with `interactive`.
    questions: bool,
    /// Ask for partial assistant text (`--include-partial-messages`), for the live screen.
    streaming: bool,
    /// Ask for a summary of the model's thinking (see [`command::settings_arg`]).
    show_thinking: bool,
    /// The effort of later turns (see [`Backend::set_effort`]).
    effort: Option<crate::Effort>,
    /// The turn goes on in a copy of its conversation (see [`Backend::copy_session`]).
    copies: bool,
    /// Protocol replies queued while parsing stdout (e.g. errors for unknown `control_request` subtypes).
    outbound: std::sync::Mutex<Vec<String>>,
    /// The turn's way to the service it runs for (see [`service`]), closed when the turn ends, or
    /// why the turn must not start.
    door: std::sync::Mutex<Option<Result<Door, String>>>,
}

impl ClaudeBackend {
    /// Claude Code with the user's own login. Binary and permissions come from the
    /// environment so every front end (code, gateway workers) behaves the same.
    pub fn claude() -> Self {
        Self::with_profile(ProviderId::Claude, Vec::new())
    }

    /// The same CLI for another provider, pointed at its API through `env`.
    pub fn with_profile(provider: ProviderId, env: Vec<(String, String)>) -> Self {
        Self {
            bin: kael_shared::infrastructure::env_file::lookup("CLAUDE_BIN").unwrap_or_else(|| "claude".into()),
            provider,
            env,
            route: None,
            settle: None,
            allowed_tools: kael_shared::infrastructure::env_file::lookup("CODE_ALLOWED_TOOLS"),
            builtin_tools: builtin_tools::BuiltinTools::from_setting(kael_shared::infrastructure::env_file::lookup(builtin_tools::SETTING).as_deref()),
            mcp: Vec::new(),
            hidden: Default::default(),
            copies: false,
            interactive: false,
            steering: false,
            questions: false,
            streaming: false,
            show_thinking: false,
            effort: None,
            outbound: std::sync::Mutex::new(Vec::new()),
            door: std::sync::Mutex::new(None),
        }
    }

    /// The same CLI for a provider whose API comes with each turn's model (see [`Route`]).
    pub fn with_route(provider: ProviderId, route: Route) -> Self {
        Self { route: Some(route), ..Self::with_profile(provider, Vec::new()) }
    }

    /// Have `settle` look at each failed turn.
    pub fn settling_errors(mut self, settle: Settle) -> Self {
        self.settle = Some(settle);
        self
    }

    /// For a `kael` session: the CLI asks the host before a tool that needs approval
    /// (see the module docs) instead of denying it.
    pub fn in_session(mut self) -> Self {
        self.interactive = true;
        self
    }

    /// A session that shows the model's `AskUserQuestion` to the person instead of switching
    /// the tool off. Only where something is wired to ask (the terminal screen).
    /// Take messages typed during the turn (stream-json input, stdin left open) and nothing
    /// else of a session: no permission prompts reach the host, so the CLI decides its tool
    /// calls as in a plain run. For a delegated worker the person may steer.
    pub fn steering_only(mut self) -> Self {
        self.steering = true;
        self
    }

    pub fn asking_questions(mut self) -> Self {
        self.interactive = true;
        self.questions = true;
        self
    }
}

/// The reason for a turn that the relay ended, for the screen: the turn may go on with another
/// provider, and that line names only the kind of a failure. A line of the screen holds one line of
/// it. Older versions show an error as the JSON it came in.
fn said_by_the_relay(result: &Event) -> Vec<Event> {
    let Event::Failed { message } = result else { return Vec::new() };
    let Some(at) = [STOPPED, UNREACHED].iter().find_map(|start| message.find(start)) else { return Vec::new() };
    let said = message[at..].split('"').next().unwrap_or_default().replace("\\n", "\n");
    crate::domain::event::hints(&said)
}

impl Backend for ClaudeBackend {
    fn provider(&self) -> ProviderId {
        self.provider
    }

    fn command(&self, req: &TurnRequest) -> Command {
        self.build_command(req)
    }

    /// Stream-json input is one JSON message per line, not the bare prompt.
    fn stdin_payload(&self, req: &TurnRequest) -> Option<String> {
        self.stdin_message(req)
    }

    fn interactive(&self) -> bool {
        self.interactive
    }

    /// Always in Plan mode: Claude Code's own plan mode runs shell commands that the person's
    /// rules allow or that its classifier takes for harmless, so there Kael judges every one.
    /// And always in Auto, where Kael says yes: left alone, Claude Code would refuse what its
    /// accept-edits mode does not cover.
    fn asks_host(&self, mode: crate::Mode) -> bool {
        self.interactive || matches!(mode, crate::Mode::Plan | crate::Mode::Auto)
    }

    fn steerable(&self) -> bool {
        self.interactive || self.steering
    }

    fn refine_capabilities(&self, capabilities: &mut crate::Capabilities) {
        let supported = crate::Capability::from_legacy(true);
        capabilities.streaming = supported;
        capabilities.questions = crate::Capability::from_legacy(self.interactive && self.questions);
        capabilities.elicitation = crate::Capability::from_legacy(self.interactive);
        capabilities.multiselect = capabilities.questions;
        capabilities.session_create = supported;
        capabilities.session_resume = supported;
        capabilities.effort = supported;
        capabilities.models = supported;
        capabilities.usage = supported;
        capabilities.persistent_execution = crate::Capability::from_legacy(false);
        if self.provider == ProviderId::Claude { capabilities.images = supported; }
    }

    fn steer_line(&self, text: &str) -> Option<String> {
        if !self.steerable() {
            return None;
        }
        self.steer_message(text)
    }

    fn elicitation_response(&self, req: &crate::ElicitationRequest, answer: &crate::ElicitationAnswer) -> Option<String> {
        Some(elicitation_wire::response(req, answer))
    }

    fn question_response(&self, req: &kael_approval::domain::question::QuestionRequest, answers: &[kael_approval::domain::question::Answer]) -> Option<String> {
        Some(question_wire::response(req, answers))
    }

    fn take_responses(&self) -> Vec<String> {
        std::mem::take(&mut self.outbound.lock().unwrap_or_else(std::sync::PoisonError::into_inner))
    }

    fn permission_response(&self, req: &PermissionRequest, decision: &Decision) -> Option<String> {
        let answer = match decision {
            Decision::Allow | Decision::AllowAlways => json!({ "behavior": "allow", "updatedInput": kael_approval::infrastructure::tool_input_wire::tool_input_to_json(&req.input) }),
            Decision::Deny { reason } => json!({ "behavior": "deny", "message": reason }),
        };
        let line = json!({ "type": "control_response", "response": { "subtype": "success", "request_id": req.id, "response": answer } });
        Some(line.to_string())
    }

    /// DeepSeek runs through the same CLI, so it can have the tool attached too.
    /// Each is an `--add-dir`.
    fn reaches_extra_dirs(&self) -> bool {
        true
    }

    fn supports_mcp(&self) -> bool {
        true
    }

    fn attach_mcp(&mut self, mcp: &McpAttachment) {
        self.mcp.push(mcp.clone());
    }

    fn copy_session(&mut self, _started_in: Option<&std::path::Path>) -> bool {
        self.copies = true;
        true
    }

    /// Claude Code takes `--effort <level>` (checked against its `--help`), and so does OpenCode Go;
    /// the other providers that borrow its CLI have no such level. All of them get
    /// `MAX_THINKING_TOKENS`: newer versions of the CLI no longer read it for a model they don't know.
    fn set_effort(&mut self, effort: crate::Effort) {
        self.effort = Some(effort);
        self.env.retain(|(k, _)| k != THINKING_ENV);
        if self.provider != ProviderId::Claude {
            self.env.push((THINKING_ENV.to_string(), effort.thinking_tokens().to_string()));
        }
    }

    fn set_streaming(&mut self, on: bool) {
        self.streaming = on;
    }

    /// Only Claude itself: the APIs others put behind this CLI may refuse the field it sends.
    fn set_show_thinking(&mut self, on: bool) {
        self.show_thinking = on && self.provider == ProviderId::Claude;
    }

    fn parse_line(&self, line: &str) -> Vec<Event> {
        if let Some(events) = stream_delta_line(line) {
            return events;
        }
        let Ok(mut ev) = serde_json::from_str::<Value>(line) else { return vec![] };
        let from_hidden = self.hidden.take_out(&mut ev, &self.mcp);
        let mut events = match ev["type"].as_str() {
            Some("assistant") => assistant_events(&ev),
            Some("stream_event") => stream_delta(&ev),
            Some("user") => user_events(&ev),
            Some("system") if ev["subtype"] == "permission_denied" => vec![Event::Hint(format!(
                "\u{2717} denied {} \u{2014} allow it via CODE_ALLOWED_TOOLS or your Claude Code settings",
                ev["tool_name"].as_str().unwrap_or("tool")
            ))],
            Some("system") if ev["subtype"] == "init" && self.copies => ev["session_id"].as_str().map(|id| Event::Copied(id.into())).into_iter().collect(),
            Some("system") if ev["subtype"] == "compact_boundary" => vec![compaction_note(&ev)],
            Some("result") => {
                let result = result_event(&ev);
                said_by_the_relay(&result).into_iter().chain([result]).collect()
            }
            Some("control_request") => match elicitation_wire::request(&ev)
                .map(Event::ElicitationRequest)
                .or_else(|| question_wire::request(&ev).map(Event::QuestionRequest))
                .or_else(|| permission_request(&ev).map(Event::PermissionRequest))
            {
                Some(event) => vec![event],
                None => {
                    if let Some(request_id) = ev["request_id"].as_str() {
                        let reply = json!({
                            "type": "control_response",
                            "response": {
                                "subtype": "error",
                                "request_id": request_id,
                                "error": "unsupported control_request subtype",
                            }
                        });
                        self.outbound.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(format!("{reply}\n"));
                    }
                    vec![]
                }
            },
            Some("control_cancel_request") => withdrawn_request(&ev).into_iter().collect(),
            Some("rate_limit_event") => plan_of(&ev).map(Event::Plan).into_iter().collect(),
            _ => vec![],
        };
        events.extend(from_hidden);
        events
    }

    fn refusal(&self) -> Option<TurnError> {
        let door = self.door.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        Some(TurnError::new(ErrorKind::Other, door.as_ref()?.as_ref().err()?))
    }

    fn cleanup(&self) {
        *self.door.lock().unwrap_or_else(std::sync::PoisonError::into_inner) = None;
    }

    fn settle_error<'a>(&'a self, error: TurnError) -> Pin<Box<dyn Future<Output = TurnError> + Send + 'a>> {
        match self.settle {
            Some(settle) => settle(error),
            None => Box::pin(std::future::ready(error)),
        }
    }

    fn classify_error(&self, message: &str) -> ErrorKind {
        if self.provider == ProviderId::Oathbreaker
            && message.to_ascii_lowercase().contains("provide between 1 and 128 function tools")
        {
            return ErrorKind::Denied;
        }
        classify(message)
    }
}
