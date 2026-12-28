//! What a backend finds in one line of a CLI's output.

use super::plan_usage::PlanUsage;
use kael_approval::domain::permission_request::PermissionRequest;
use kael_shared::Usage;

/// The terminal success event of a CLI's stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finish {
    pub text: String,
    pub session_id: Option<String>,
    pub usage: Usage,
}

/// A provider served a different model than the one requested (the AI Controller's switch
/// notice). Carried as an event so the engine can show the real model and steer away.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelSwap {
    pub served: String,
    pub requested: String,
}

impl ModelSwap {
    /// Whether the model served is `asked` after all: the notice may spell it in another case
    /// or behind a vendor prefix (`openai/gpt-6.1-sol`), which is no swap.
    pub fn serves(&self, asked: &str) -> bool {
        let served = self.served.rsplit('/').next().unwrap_or_default();
        served.eq_ignore_ascii_case(asked)
    }
}

/// A step of a CLI's own native multi-agent feature (Codex's `spawn_agent`/`wait`/`close_agent`):
/// not jev's `delegate` tool, which jev's own orchestration starts, tracks, tests and auto-merges.
/// The CLI alone decides these agents' models, worktrees (if any) and cost; jev only shows what it
/// is told. Identity comes from `agent_id` (the CLI's own id for the spawned agent, stable across
/// its spawn/wait/close calls), never from one call's own id, which changes every call.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubAgentStep {
    /// The CLI's id for the spawned agent (a thread id for Codex), stable across its calls.
    pub agent_id: String,
    /// The agent's name, when the CLI assigns one and jev could resolve it; `None` until then.
    pub nickname: Option<String>,
    /// The model the CLI picked for the agent, when it says so before the agent finishes.
    pub model: Option<String>,
    /// The brief or task the parent agent gave it (spawn only; later calls carry none).
    pub prompt: Option<String>,
    pub kind: SubAgentKind,
}

/// What a native sub-agent step reports. These words are jev's own, not borrowed from
/// `kael_orchestration::domain::worker_part::WorkerState`: the two are unrelated systems that
/// only happen to describe similar ideas.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SubAgentKind {
    /// The agent was asked for; its model is not known yet.
    Spawned,
    /// Still working, or the parent is waiting on it; no outcome yet.
    Running,
    /// It answered; `message` is its own final reply, not a parent's or jev's summary.
    Done { message: String },
    /// It stopped before answering (interrupted, the server lost it, or it errored).
    Stopped { message: Option<String> },
}

/// Where one entry of a model's own to-do list stands.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum TodoState {
    #[default]
    Open,
    Doing,
    Done,
}

/// One entry of a model's own to-do list.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Todo {
    pub text: String,
    pub state: TodoState,
}

/// One thing a backend found in one stdout line.
#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    /// The provider's id of the call that the next [`Event::Tool`], [`Event::Edit`] or
    /// [`Event::ToolResult`] is of. Calls can run at once, and one that started later can be over
    /// first. Without it a result is of the oldest call still waiting for one. A sub-agent's
    /// calls come without it, for their results never come.
    Call(String),
    /// One-line summary of a tool call, like "Bash cargo test".
    Tool(String),
    /// The model's reasoning before it acts (extended thinking), never part of the answer.
    Thinking(String),
    /// What a tool call returned, as the CLI reported it (the text may be long; the screen
    /// shows a line of it). `ok` is false when the tool failed. `exit` is a command's exit
    /// code, when the CLI reports one.
    ToolResult { ok: bool, text: String, exit: Option<i32> },
    /// The change an edit tool is about to make: the file, the lines it takes out and the
    /// lines it puts in (a whole new file has nothing taken out).
    Edit { path: String, removed: Vec<String>, added: Vec<String> },
    /// Assistant text: part of the answer.
    Text(String),
    /// A piece of assistant text as it is written, in order. For the screen only: the whole
    /// text still arrives once as [`Event::Text`] (or in [`Finish::text`]).
    TextDelta(String),
    /// A diagnostic about the turn that is never part of the answer: a tool call that was
    /// denied or failed, with what to do about it. Shown on stderr as it happens.
    Hint(String),
    Finished(Finish),
    Failed { message: String },
    /// The CLI made the copy it was told to go on in (see [`crate::Backend::copy_session`]), and
    /// this is its id. What fails from here on is the turn and not the copy.
    Copied(String),
    /// The provider said it served a different model than requested; see [`ModelSwap`].
    ModelSwap(ModelSwap),
    /// A step of a CLI's own native multi-agent feature; see [`SubAgentStep`].
    SubAgent(SubAgentStep),
    Plan(PlanUsage),
    /// The tool of the quiet server `server` returned (see [`crate::McpAttachment::quiet`]).
    Quiet { server: String },
    /// The model's own to-do list, whole, each time it changes (Codex's `update_plan`, an ACP
    /// agent's plan, Claude Code's `TodoWrite`).
    Todos(Vec<Todo>),
    /// The CLI is waiting for the host to say whether it may run a tool. Only backends
    /// that are [`Backend::interactive`] produce it; [`run_turn_with`] answers it through
    /// the [`Approver`] and it never reaches `on_event`.
    PermissionRequest(PermissionRequest),
    /// A server asks the person for information, regardless of tool permission mode.
    ElicitationRequest(super::elicitation::ElicitationRequest),
    /// The model asks the person questions (Claude's `AskUserQuestion`). Answered through the
    /// [`Approver`]'s questioner like a permission request; it never reaches `on_event`.
    QuestionRequest(kael_approval::domain::question::QuestionRequest),
    /// The CLI no longer needs the answer to a permission or elicitation request `id` (the turn was interrupted, a
    /// hook settled it, it timed out). [`run_turn_with`] drops the pending question, tells the
    /// [`Approver`] through its corresponding withdrawal callback and writes no answer; it never reaches
    /// `on_event`. An id that is not waiting (answered already, or not a question) is ignored.
    PermissionWithdrawn { id: String },
    /// A turn's CLI exited and left process group `pgid` running, started by `command` (the
    /// command line of its oldest process). Raised once per group, after the turn's answer.
    BackgroundGroup { pgid: u32, command: String },
    /// A message the person typed while the turn ran (see [`Backend::steer_line`]) was picked
    /// up by the model: it is part of this turn now. The text is the message as sent.
    /// Backends report every user message they echo; [`run_turn_steered`] passes on only the
    /// ones it sent, and the person's own prompt is never one of them.
    Steered(String),
}

/// Why Kael kept a turn in, one [`Event::Hint`] for each line of `why`: the screen cuts a long one.
pub(crate) fn hints(why: &str) -> Vec<Event> {
    why.lines().enumerate().map(|(i, line)| Event::Hint(format!("{} {line}", if i == 0 { "\u{2717}" } else { " " }))).collect()
}

/// `events` as the screen shows them, for tests that are not about which call is which.
#[cfg(test)]
pub(crate) fn without_calls(events: Vec<Event>) -> Vec<Event> {
    events.into_iter().filter(|e| !matches!(e, Event::Call(_))).collect()
}

/// `events` of the provider's call `id`: each start, edit and result is led by [`Event::Call`].
pub(crate) fn of_call(id: Option<&str>, events: Vec<Event>) -> Vec<Event> {
    let Some(id) = id else { return events };
    let led = |e: Event| {
        let call = matches!(e, Event::Tool(_) | Event::Edit { .. } | Event::ToolResult { .. }).then(|| Event::Call(id.to_string()));
        call.into_iter().chain([e])
    };
    events.into_iter().flat_map(led).collect()
}
