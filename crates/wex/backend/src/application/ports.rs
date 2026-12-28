//! What a turn needs from the outside: a CLI to run ([`Backend`]), someone to ask about
//! tools ([`Approver`]), a way to build a backend per provider, and messages typed mid-turn.

use std::future::Future;
use std::pin::Pin;

use tokio::process::Command;
use tokio::sync::mpsc;

use kael_approval::domain::permission_request::{Decision, PermissionRequest};
use kael_approval::domain::question::{Answer, QuestionRequest};
use crate::domain::effort::Effort;
use crate::domain::elicitation::{ElicitationRequest, ElicitationAnswer};
use crate::domain::error_kind::ErrorKind;
use crate::domain::event::Event;
use crate::domain::mcp_attachment::McpAttachment;
use crate::domain::turn_error::TurnError;
use crate::domain::turn_request::TurnRequest;
use kael_shared::ProviderId;

/// Why a request is denied when nobody can be asked.
pub const NO_ONE_TO_ASK: &str = "no one to ask: this session has no terminal to approve tool calls";

/// Whoever answers tool permissions and MCP elicitation while a turn runs. The turn waits for the answer
/// without any idle timeout: a person can take as long as they need. The turn keeps reading
/// the CLI meanwhile, so the decision may be abandoned: the future is dropped and
/// [`Approver::withdrawn`] follows. Only a future that yields can be abandoned, so an
/// implementation that waits for a person must wait asynchronously.
pub trait Approver: Send + Sync {
    fn decide<'a>(&'a self, req: &'a PermissionRequest) -> Pin<Box<dyn Future<Output = Decision> + Send + 'a>>;

    /// The question for `req` was asked and then dropped without an answer: the CLI withdrew
    /// it, finished, or died. Take the question off the screen. Called after the `decide`
    /// future is dropped, once per such question, never for one that was answered.
    fn withdrawn(&self, _req: &PermissionRequest) {}

    /// Ask the person directly. Remembered tool rules do not answer it, and in auto mode, where
    /// nobody is there, it is declined.
    fn elicit<'a>(&'a self, _req: &'a ElicitationRequest) -> Pin<Box<dyn Future<Output = ElicitationAnswer> + Send + 'a>> {
        Box::pin(std::future::ready(ElicitationAnswer::Cancel))
    }

    fn elicitation_withdrawn(&self, _req: &ElicitationRequest) {}

    /// Whether nobody is there to answer now, whatever mode the turn began in; `None` when that
    /// mode says it. Each no is then auto mode's, a hook's or a rule's, so the model is told the
    /// reason and goes on.
    fn unattended(&self) -> Option<bool> {
        None
    }

    /// Whoever answers the model's questions. Apart from [`Approver`]'s own methods: a
    /// question is no tool approval. The default is [`NobodyToAnswer`].
    fn questioner(&self) -> &dyn Questioner {
        &NobodyToAnswer
    }
}

/// Whoever answers the questions the model asks, one [`Answer`]
/// per question in the order asked. Waits for a person without an idle timeout, and can be
/// abandoned like [`Approver::decide`]: the future is dropped and [`Questioner::withdrawn`]
/// follows.
pub trait Questioner: Send + Sync {
    fn ask<'a>(&'a self, req: &'a QuestionRequest) -> Pin<Box<dyn Future<Output = Vec<Answer>> + Send + 'a>>;

    /// The questions were asked and then dropped without an answer: take them off the screen.
    fn withdrawn(&self, _req: &QuestionRequest) {}
}

/// The questioner of a run that has no one to ask: the questions are refused at once.
pub struct NobodyToAnswer;

impl Questioner for NobodyToAnswer {
    fn ask<'a>(&'a self, _: &'a QuestionRequest) -> Pin<Box<dyn Future<Output = Vec<Answer>> + Send + 'a>> {
        Box::pin(std::future::ready(vec![Answer::NobodyThere]))
    }
}

/// The approver of a run that has no one to ask: every request is denied at once.
pub struct NoApprover;

impl Approver for NoApprover {
    fn decide<'a>(&'a self, _: &'a PermissionRequest) -> Pin<Box<dyn Future<Output = Decision> + Send + 'a>> {
        Box::pin(async { Decision::Deny { reason: NO_ONE_TO_ASK.to_string() } })
    }
}

/// What one CLI contributes. Object-safe and synchronous on purpose: the only
/// async part (process IO) is the same for every CLI and lives in [`run_turn`].
pub trait Backend: Send + Sync {
    fn provider(&self) -> ProviderId;

    /// Capability evidence known for this configured backend.
    fn capabilities(&self) -> crate::Capabilities {
        let mut capabilities = crate::Capabilities {
            steering: crate::Capability::from_legacy(self.steerable()),
            approvals: crate::Capability::from_legacy(self.interactive()),
            mcp: crate::Capability::from_legacy(self.supports_mcp()),
            extra_dirs: crate::Capability::from_legacy(self.reaches_extra_dirs()),
            ..Default::default()
        };
        self.refine_capabilities(&mut capabilities);
        capabilities
    }

    /// Refine the legacy-compatible snapshot with adapter configuration or negotiated
    /// evidence. Must not perform IO or change the backend's state.
    fn refine_capabilities(&self, _capabilities: &mut crate::Capabilities) {}

    /// Fully configured command (program, args, env, `current_dir = req.dir`).
    /// Stdin, stdout and stderr are NOT set; the runner pipes all three.
    fn command(&self, req: &TurnRequest) -> Command;

    /// Text written to the child's stdin, which is then closed. `None` when the
    /// prompt travels in the args instead.
    fn stdin_payload(&self, req: &TurnRequest) -> Option<String> {
        Some(req.prompt.clone())
    }

    /// Parse ONE stdout line. Non-JSON or irrelevant lines give an empty Vec.
    fn parse_line(&self, line: &str) -> Vec<Event>;

    /// Whether this CLI asks the host before running a tool ([`Event::PermissionRequest`])
    /// and waits for [`Backend::permission_response`] on stdin. Such a CLI keeps stdin open
    /// until it has answered the turn; every other CLI gets its prompt and EOF at once.
    fn interactive(&self) -> bool {
        false
    }

    /// [`Backend::interactive`] for a turn in `mode`: a CLI that otherwise decides alone may still
    /// ask the host in Plan mode, where Kael refuses whatever would change something.
    fn asks_host(&self, _mode: crate::Mode) -> bool {
        self.interactive()
    }

    /// What [`Approver::unattended`] says, when a run begins and before each answer.
    fn set_unattended(&self, _unattended: Option<bool>) {}

    /// What the turn consumed so far, for one that fails after a part of it was reported.
    fn consumed(&self) -> Option<crate::Usage> {
        None
    }

    /// The line (without the newline) that answers `req` on the CLI's stdin. Only called
    /// when [`Backend::asks_host`].
    fn permission_response(&self, _req: &PermissionRequest, _decision: &Decision) -> Option<String> {
        None
    }

    /// Reply to a server's question on the provider control channel.
    fn elicitation_response(&self, _req: &ElicitationRequest, _answer: &ElicitationAnswer) -> Option<String> {
        None
    }

    /// The line (without the newline) that answers the model's questions on the CLI's stdin.
    fn question_response(&self, _req: &QuestionRequest, _answers: &[Answer]) -> Option<String> {
        None
    }

    /// Questions the model asked through a channel beside stdout (the `ask_user` tool's MCP
    /// server, see [`crate::infrastructure::ask_mcp`]), read while the turn waits for output.
    /// Their answers go back through [`Backend::question_response`], which then writes nothing
    /// to stdin.
    fn side_questions(&self) -> Vec<Event> {
        Vec::new()
    }

    /// Whether [`Backend::side_questions`] can give anything, so the reader looks for them.
    fn has_side_questions(&self) -> bool {
        false
    }

    /// The line (without the newline) that adds `text` as a message from the person to the turn
    /// that is running, or `None` when this CLI cannot take one mid-turn. Only a backend that is
    /// [`Backend::interactive`] can: its stdin stays open. The CLI answers with
    /// [`Event::Steered`] once the model has the message, which is at the next step of the
    /// turn, not at once.
    fn steer_line(&self, _text: &str) -> Option<String> {
        None
    }

    /// Whether [`Backend::steer_line`] works for this backend as configured.
    fn steerable(&self) -> bool {
        false
    }

    /// Protocol messages produced while parsing stdout (for example ACP setup replies).
    /// Each includes its framing, and is sent before reading the next stdout line.
    fn take_responses(&self) -> Vec<String> {
        Vec::new()
    }

    /// Whether [`Backend::attach_mcp`] works for this CLI. Orchestration only picks a
    /// planner among providers that say yes: a planner that cannot call the delegate
    /// tool could not delegate anything. Gemini CLI says no, and so does a Grok
    /// that runs without a person to ask: it ends the run at a call that needs a yes.
    fn supports_mcp(&self) -> bool {
        false
    }

    /// Whether this CLI's turns can read and edit [`TurnRequest::extra_dirs`]. A session
    /// with other repositories routes only to providers that say yes. An ACP agent says yes
    /// and fails the turn if its `initialize` answer turns out not to take extra folders.
    fn reaches_extra_dirs(&self) -> bool {
        false
    }

    /// Add `mcp` to this backend's commands. Only called when [`Backend::supports_mcp`].
    fn attach_mcp(&mut self, _mcp: &McpAttachment) {}

    /// Go on in a copy of the conversation the next turn names ([`TurnRequest::session_id`]), which
    /// the CLI makes itself and which leaves that one as it is. `started_in` is the folder the CLI
    /// knows it by, where that is not simply the turn's. [`Event::Copied`] has the id of the copy as
    /// soon as there is one. `false`: this CLI can't, and must then not be given a conversation
    /// that is to stay unchanged.
    fn copy_session(&mut self, _started_in: Option<&std::path::Path>) -> bool {
        false
    }

    /// Set the reasoning effort of this backend's turns. A CLI with no such control
    /// ignores it (Gemini CLI; Antigravity when its session offers no effort option).
    fn set_effort(&mut self, _effort: Effort) {}

    /// Turn the CLI's persistent mode on or off for this backend's turns (see
    /// [`crate::domain::persistent`]). A CLI with no such mode ignores it.
    fn set_persistent(&mut self, _on: bool) {}

    /// Whether this backend's turns run in persistent mode, so the runner lets them stay
    /// quiet for up to [`crate::PERSISTENT_TURN_BUDGET`] instead of the idle timeout.
    fn persistent(&self) -> bool {
        false
    }

    /// Whether the person reads the model's reasoning (`/thinking`): a CLI that leaves it out
    /// unless asked is asked for it, or no longer asked. Not called before the person chose, nor for
    /// a worker or an editor's turn: those keep what the CLI does by itself.
    fn set_show_thinking(&mut self, _on: bool) {}

    /// Ask this CLI for partial assistant text, when it can give it. A backend with no
    /// partial stream ignores it; the answer still arrives whole.
    fn set_streaming(&mut self, _on: bool) {}

    /// Classify an error message from the CLI (a `Failed` text or a stderr tail).
    /// Implementations call [`classify_common`] first and may add their own rules.
    fn classify_error(&self, message: &str) -> ErrorKind;

    /// Why the turn that [`Backend::command`] was just asked for must not start, if anything.
    fn refusal(&self) -> Option<TurnError> {
        None
    }

    /// A last look at a failed turn, once its CLI has stopped: a service that says nothing in the
    /// error of when a limit ends can be asked here. It must answer within a few seconds, and
    /// gives `error` back when it learns nothing.
    fn settle_error<'a>(&'a self, error: TurnError) -> Pin<Box<dyn Future<Output = TurnError> + Send + 'a>> {
        Box::pin(std::future::ready(error))
    }

    /// What there is to tell the person of the turn once its CLI has stopped.
    fn afterwards(&self) -> Option<String> {
        None
    }

    /// Called by [`run_turn`] once the turn is over, whatever its result: remove
    /// anything [`Backend::command`] left on disk (see [`PromptFiles`]).
    fn cleanup(&self) {}
}

pub type BackendFactory = Box<dyn Fn(ProviderId) -> Box<dyn Backend> + Send + Sync>;

/// Messages the person types while a turn runs, and how one is made fit to send.
pub struct Steering<'a> {
    pub rx: mpsc::UnboundedReceiver<String>,
    /// The text as it may be sent (secrets blanked), or `None` to keep it out of this turn.
    pub prepare: &'a (dyn Fn(&str) -> Option<String> + Send + Sync),
}
