//! What a turn talks to: the [`Ui`] it shows progress on and asks questions through.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;

use kael_backend::{self as backend, BackendFactory, Decision, Event, McpAttachment, PermissionRequest, ProviderId, TurnError, TurnOutcome};
use kael_session::application::ports::SessionStore;
use kael_session::domain::work_plan::WorkPlan;
use kael_shared::application::host::Host;
use kael_approval::domain::always_plan::{Offer, Settled};
use kael_approval::domain::question::{Answer as QuestionAnswer, QuestionRequest};
use crate::domain::failover::{Failover, NoRouteInfo};
use crate::domain::route_facts::RouteFacts;

/// Whether a steered message should still be sent when the turn comes to take it.
pub type SteerFilter = Box<dyn Fn(&str) -> bool + Send + Sync>;

/// The plan of the conversation as it is now; one without steps is no plan.
#[derive(Debug, Clone, Copy)]
pub enum PlanNews<'a> {
    /// A message of the person's starts a turn with this plan: what changes from here is new.
    Begins(&'a WorkPlan),
    Is(&'a WorkPlan),
}

/// Where a turn shows its progress. The binary prints; tests record.
/// `Send` because the runner calls back from inside its own future.
pub trait Ui: Send {
    /// The routing decision, one line, before the turn runs.
    fn route(&mut self, line: &str);
    /// Streamed progress: tool calls, assistant text, permission hints.
    fn event(&mut self, e: &Event);
    /// Anything else the user should know: failover, errors, "nothing is usable".
    fn note(&mut self, line: &str);


    /// The routing decision with its parts. Called instead of [`Ui::route`] by the engine.
    fn route_facts(&mut self, facts: &RouteFacts) {
        self.route(&facts.reason);
    }

    /// What switching to another provider costs in prompt cache, before the attempt starts.
    fn switch_cost(&mut self, line: &str) {
        self.note(line);
    }

    /// An attempt failed: either the turn moves on to the next model
    /// ([`Failover::will_retry`]) or this is the final error.
    fn failover(&mut self, f: &Failover) {
        self.note(f.text);
    }

    /// The person changed a setting while the turn runs, and its answer goes on in another
    /// attempt: `text` says where. What the attempt before had begun to write is dropped.
    fn moved(&mut self, text: &str) {
        self.note(text);
    }

    /// No model can take the turn; nothing was started. `text` is the plain-words message.
    fn no_route(&mut self, _info: &NoRouteInfo, text: &str) {
        self.note(text);
    }

    /// The plan beside the chat, whenever it may have changed.
    fn plan(&mut self, _news: PlanNews<'_>) {}

    /// The user stopped the turn.
    fn cancelled(&mut self, text: &str) {
        self.note(text);
    }

    /// Messages the person types while the next attempt runs, for a backend that can add them
    /// to the turn ([`backend::Backend::steerable`]). The sender lives as long as the UI wants
    /// them taken; dropping the receiver (the attempt is over) tells it to stop. `None`: this
    /// UI has no input during a turn, or does not forward it.
    fn steering(&mut self) -> Option<tokio::sync::mpsc::UnboundedReceiver<String>> {
        None
    }

    /// Whether a message offered through [`Ui::steering`] should still be sent when the turn
    /// comes to take it: `false` once the person withdrew it (took it back out of the queue to
    /// edit it). `None`: nothing is ever withdrawn.
    fn steer_wanted(&mut self) -> Option<SteerFilter> {
        None
    }

    /// A tool call waits for the person's answer. `offer` is what [`Decision::AllowAlways`]
    /// would save, or why "always" is not offered: the engine decided it, the UI only shows it
    /// (and offers the choice only when it is `Ok`). The question is put on screen by this call; the returned [`Answer`] resolves with what the person said
    /// (`None` means they interrupted with Ctrl-C, which stops the turn). Dropping the
    /// answer before it resolves abandons the question (the CLI withdrew it): the UI stops
    /// listening for a key at once, and [`Ui::permission_withdrawn`] follows. A UI that
    /// cannot ask keeps this default, so a run with no terminal denies at once and never
    /// waits for an answer nobody gives. In auto mode nothing is asked: the engine allows a call or
    /// skips it.
    fn ask_permission(&mut self, _req: &PermissionRequest, _offer: &Offer) -> Answer {
        Box::pin(std::future::ready(Some(Decision::Deny { reason: backend::NO_ONE_TO_ASK.to_string() })))
    }

    /// How the question for `req` ended, once the engine has saved what "always" saves (or
    /// failed to): the answer line. Called once per answered question, after the save, so
    /// the screen only ever says what is true. A UI without an answer line still hears about
    /// a save that failed.
    fn permission_settled(&mut self, _req: &PermissionRequest, settled: &Settled) {
        if let Settled::NotSaved(e) = settled {
            self.note(&format!("[permissions] {e}; allowed this once, nothing was saved"));
        }
    }

    /// The question asked for `req` was dropped unanswered: take it off the screen. Called
    /// once per such question, never for one that was answered.
    fn permission_withdrawn(&mut self, _req: &PermissionRequest) {}

    /// The person picked auto mode while the question was open, which settles it: take it off the
    /// screen. A hint follows that says whether the call was allowed or skipped.
    fn permission_settled_by_mode(&mut self, _req: &PermissionRequest) {}

    /// A server asks for information. Rules for tools never answer it. In auto mode nobody is
    /// there to: the engine declines without calling this, and takes back an open one with
    /// [`Ui::elicitation_withdrawn`] when the person picks auto mode.
    fn elicit(&mut self, _req: &backend::ElicitationRequest) -> ElicitationReply {
        Box::pin(std::future::ready(backend::ElicitationAnswer::Cancel))
    }

    fn elicitation_withdrawn(&mut self, _req: &backend::ElicitationRequest) {}

    /// The model asks the person questions (Claude's `AskUserQuestion`), one answer per
    /// question in order. Rules for tools never answer them. In auto mode the engine has the model
    /// choose for itself instead of calling this, and takes open ones back with
    /// [`Ui::questions_withdrawn`] when the person picks it. Like
    /// [`Ui::ask_permission`] it may be dropped (the CLI withdrew it), and
    /// [`Ui::questions_withdrawn`] follows. A UI that cannot ask keeps this default: the
    /// questions are refused at once, saying nobody is there to answer.
    fn ask_questions(&mut self, _req: &QuestionRequest) -> QuestionReply {
        Box::pin(std::future::ready(vec![QuestionAnswer::NobodyThere]))
    }

    /// The questions asked for `req` were dropped unanswered: take them off the screen.
    fn questions_withdrawn(&mut self, _req: &QuestionRequest) {}

    /// The question for `req` was answered in another app (Flashboard's Agents monitor) before
    /// anyone answered here: take it off the screen without calling it withdrawn. The answer
    /// line follows through [`Ui::permission_settled`], which should then say where the answer
    /// came from.
    fn permission_answered_elsewhere(&mut self, _req: &PermissionRequest) {}

    /// The questions in `req` were answered in another app before anyone answered here: take
    /// them off the screen and say what was answered.
    fn questions_answered_elsewhere(&mut self, _req: &QuestionRequest, _answers: &[QuestionAnswer]) {}
}

/// Where a turn posts the questions it waits on, so another app can answer them, and where it
/// looks for that app's answer. Every call is quick (a file or two) and never blocks on a
/// person. A board that cannot be written posts nothing, and the terminal still asks.
pub trait AskBoard: Send + Sync {
    /// Posts `ask`. `false`: it could not be posted, so no answer will come for it.
    fn post(&self, ask: &crate::domain::open_ask::OpenAsk) -> bool;
    /// The other app's answer to `id`, once it has given one.
    fn answer(&self, id: &crate::domain::open_ask::AskId) -> Option<crate::domain::open_ask::RemoteAnswer>;
    /// The question was settled by `by`: take it down and leave a note of who answered for the
    /// other app to show.
    fn settle(&self, id: &crate::domain::open_ask::AskId, by: crate::domain::open_ask::AnsweredBy);
    /// The question was dropped unanswered (the CLI withdrew it, the turn stopped): take it down.
    fn withdraw(&self, id: &crate::domain::open_ask::AskId);
}

/// The person's answers to the model's questions, not yet given.
pub type QuestionReply = std::pin::Pin<Box<dyn std::future::Future<Output = Vec<QuestionAnswer>> + Send>>;

/// The person's answer to a question, not yet given. It owns what it needs, so the UI is
/// free to print while the person thinks.
pub type ElicitationReply = std::pin::Pin<Box<dyn std::future::Future<Output = backend::ElicitationAnswer> + Send>>;

pub type Answer = std::pin::Pin<Box<dyn std::future::Future<Output = Option<Decision>> + Send>>;

/// Settle a question's answer: the one place "always" is saved. The offer is what was shown;
/// "always" saves exactly that (rule and folder in one write) or, when the file cannot be
/// written, allows once and says so. An "always" with nothing on offer is a plain yes.
pub fn settle(rules: &dyn kael_approval::application::ports::RememberedRules, answer: Option<Decision>, offer: &Offer, project: &Path) -> Settled {
    match answer {
        None => Settled::Stopped,
        Some(Decision::Allow) => Settled::Allowed,
        Some(Decision::AllowAlways) => match offer {
            Ok(always) => match rules.save_always(project, always) {
                Ok(_) => Settled::Remembered(always.clone()),
                Err(e) => Settled::NotSaved(e),
            },
            Err(_) => Settled::Allowed,
        },
        Some(Decision::Deny { reason }) => Settled::Denied(reason),
    }
}

/// What the CLI is told for a settled question; `None` when the person stopped the turn.
pub fn settled_decision(settled: &Settled) -> Option<Decision> {
    match settled {
        Settled::Allowed | Settled::NotSaved(_) => Some(Decision::Allow),
        Settled::Remembered(_) => Some(Decision::AllowAlways),
        Settled::Denied(reason) => Some(Decision::Deny { reason: reason.clone() }),
        Settled::Stopped => None,
    }
}

/// What one attempt adds to the turn log, besides what the outcome already carries.
pub struct AttemptRow<'a> {
    pub provider: ProviderId,
    pub model: &'a str,
    pub session: Option<&'a str>,
    /// The same for every turn of one conversation, whichever provider answered.
    pub conversation: Option<u64>,
    pub reason: &'a str,
    /// Jev's numbers for the turn.
    pub jev: &'a Value,
    pub result: &'a Result<TurnOutcome, TurnError>,
    pub wall_ms: u64,
    pub attempt: u32,
    pub orchestrated: bool,
    pub cancelled: bool,
    pub notes: &'a [String],
    /// The front end that ran the turn.
    pub surface: kael_shared::domain::audit::Surface,
    /// The trial's facts as the turn started (its side, who judged it, whether the route was overridden).
    pub trial: kael_shared::domain::trial::TrialFacts,
}

/// Where a turn's attempts are logged. Real: `turn_log::FileTurnLog`.
pub trait TurnLog: Send + Sync {
    /// Append the row of one attempt to the log at `path`.
    fn append(&self, path: &str, row: &AttemptRow<'_>);
}

/// `git status --short` of a folder.
pub type GitStatus = Box<dyn Fn(&Path) -> String + Send + Sync>;

/// Writes the MCP config file a planner CLI reads.
pub type McpWriter = Box<dyn Fn(&McpAttachment) -> std::io::Result<()> + Send + Sync>;

/// Where the privacy audit log is kept: one record per prompt sent or kept back, never the
/// prompt itself. Real: `turn::infrastructure::privacy_audit::FilePrivacyAudit`.
pub trait PrivacyAudit: std::fmt::Debug + Send + Sync {
    /// Append `record` to the log at `path`; never fails the turn.
    fn record(&self, path: &Path, record: &crate::domain::privacy::audit::AuditRecord);
    /// The last `count` records of the log at `path`, oldest first; unreadable lines are skipped.
    fn tail(&self, path: &Path, count: usize) -> Vec<crate::domain::privacy::audit::AuditRecord>;
}

/// The configured MCP servers of a folder and the providers whose config lists each. Those of plugins
/// are among them where the prompt names one.
pub type McpDiscovery = Box<dyn Fn(&Path, &str) -> Vec<crate::domain::mcp_access::McpAccess> + Send + Sync>;

/// The outer adapters passed by the composition root to the turn engine.
pub struct Adapters {
    /// Which providers have each MCP server: a turn that names one prefers them.
    pub mcp_discovery: McpDiscovery,
    pub backend_factory: BackendFactory,
    pub git_status: GitStatus,
    pub turn_log: Arc<dyn TurnLog>,
    pub idle_timeout: Duration,
    pub write_mcp: McpWriter,
    /// Settings, the clock, the state directory and private file writes.
    pub host: Arc<dyn Host>,
    /// Where saved sessions are kept.
    pub sessions: Arc<dyn SessionStore>,
    /// What grant checks ask about the disk.
    pub path_facts: Arc<dyn kael_approval::domain::grantable::PathFacts>,
    /// The rules a person already saved, and where an "always" answer is saved.
    pub remembered_rules: Arc<dyn kael_approval::application::ports::RememberedRules>,
    /// Where the privacy audit log is written.
    pub privacy_audit: Arc<dyn PrivacyAudit>,
}
