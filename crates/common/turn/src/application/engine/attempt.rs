//! The model chosen for one attempt, and one started attempt with what came of it.

use kael_backend::{BlockedBy, ErrorKind, McpAttachment, ModelSwap, TurnError, TurnOutcome};
use kael_catalog::domain::model_table::ModelSpec;
use kael_routing::domain::decide::RoutingState;
use crate::domain::effort::EffortFacts;
use crate::domain::route_facts::RouteFacts;
use kael_session::domain::tool_trail::files_touched;

use crate::domain::team_choice::{self, GrillPick, Made};
use crate::domain::turn_check::ToolStep;

/// The model chosen for one attempt.
#[derive(Clone)]
pub(super) struct Chosen {
    pub(super) spec: &'static ModelSpec,
    pub(super) reason: String,
    /// The same decision with its parts, for [`Ui::route_facts`].
    pub(super) facts: RouteFacts,
    /// The routing state after the decision; kept only if the attempt succeeds.
    pub(super) state: RoutingState,
    /// Legacy mode only: the tier index, to feed back into [`Sticky`].
    pub(super) legacy_tier: Option<usize>,
    /// Orchestration: the delegate tool to attach, when this model is the planner.
    pub(super) mcp: Option<McpAttachment>,
    /// What the planner is told about its workers, in front of the prompt.
    pub(super) planner_note: Option<String>,
    /// Whether its workers' work is grilled, for what is said when it handed nothing out.
    pub(super) grill: GrillPick,
    /// What the person should be told before it starts: the model they asked for cannot
    /// take the turn.
    pub(super) notice: Option<String>,
    /// What `/effort auto` reads to pick the turn's reasoning effort.
    pub(super) effort: EffortFacts,
    /// Why this model, and the quota it was chosen against, for the turn's record.
    pub(super) route: kael_shared::domain::route_note::RouteNote,
}

/// The prompt with what the person added while the turn ran, as the turn (and a retry of it)
/// has it.
pub(super) fn with_steered(prompt: &str, steered: &[String]) -> String {
    steered.iter().fold(prompt.to_string(), |all, text| format!("{all}\n\n(added while it ran) {text}"))
}

/// One started attempt and what came of it.
pub(super) struct Attempt {
    pub(super) chosen: Chosen,
    pub(super) tools: Vec<String>,
    /// What it showed besides its answer (thinking, what each tool call returned, the edits),
    /// to show again when the session is reopened.
    pub(super) seen: kael_session::domain::turn_record::TurnShown,
    /// The tool calls and their results in the order they came, to tell whether the turn
    /// already ran the check.
    pub(super) steps: Vec<ToolStep>,
    /// How many of those tool calls failed.
    pub(super) tool_errors: u32,
    /// Messages the person typed during the attempt that the model took into the turn.
    pub(super) steered: Vec<String>,
    /// It was to go on in a copy of the chat this one was opened from, and the CLI made none.
    pub(super) failed_to_copy: bool,
    pub(super) wall_ms: u64,
    pub(super) result: Result<TurnOutcome, TurnError>,
    /// The attempt failed after it had produced text, which was therefore never shown.
    pub(super) discarded: bool,
    /// The user cancelled it; `result` then holds a placeholder error that is never acted on.
    pub(super) cancelled: bool,
    /// The person set something this attempt could not follow, so another one goes on from
    /// here. `result` holds a placeholder error then, too.
    pub(super) moved: bool,
    /// Interrupted after repeated failed edits/checks, for one quality retry.
    pub(super) thrashing: bool,
    /// A person denied a tool; automatic quality retries must respect that decision.
    pub(super) tool_denied: bool,
    /// Tool outputs that said they left processes running.
    pub(super) background_results: usize,
    /// The backend already said that work was left running.
    pub(super) background_noticed: bool,
    /// An "always" answer saved a permission rule during the attempt.
    pub(super) saved_rule: bool,
    /// The backend served a different model than requested (the AI Controller's swap notice).
    pub(super) swap: Option<ModelSwap>,
    /// The attempt answered, but the answer says its environment stopped it (see
    /// [`kael_backend::domain::blocked_answer`]); another provider may do the work.
    pub(super) blocked: Option<BlockedBy>,
    /// A blocked answer's events, not shown yet: shown if the answer is kept after all.
    pub(super) unshown: Vec<kael_backend::Event>,
    /// Text of this attempt already reached the screen as it streamed.
    pub(super) shown_live: bool,
    /// The blocked answer, kept after the turn moved on, in case nothing else can do it.
    pub(super) kept_answer: Option<TurnOutcome>,
    /// The answer's last piece, when the model wrote it in pieces with tool calls between
    /// (see [`crate::domain::answer_segments::last_piece`]).
    pub(super) last_piece: Option<String>,
}

impl Attempt {
    /// Why it could not go on in the provider's own conversation, when another one can take its
    /// place: nothing was done or said yet.
    pub(super) fn lost_thread(&self) -> Option<String> {
        let err = self.result.as_ref().err().filter(|_| !self.cancelled && !self.moved)?;
        let known = [kael_backend::KEEPS_OLD_FOLDERS, kael_backend::LOST_THREAD, kael_backend::CANT_COPY].into_iter().find(|why| err.message == *why);
        let would_refuse_anything = matches!(err.kind, ErrorKind::Quota { .. } | ErrorKind::ModelQuota { .. } | ErrorKind::NotEntitled | ErrorKind::Auth | ErrorKind::OutOfCredit | ErrorKind::PlanExcluded | ErrorKind::Unsupported | ErrorKind::Network | ErrorKind::FolderGone);
        let refused = self.failed_to_copy && !would_refuse_anything && self.tools.is_empty() && !self.shown_live && !self.discarded;
        known.map(String::from).or_else(|| refused.then(|| format!("it could not copy its own ({})", err.message.lines().next().unwrap_or_default())))
    }

    /// How it failed, for the route line of the next attempt: `codex failed (network)`.
    /// `None` when it did not fail.
    pub(super) fn failure(&self) -> Option<String> {
        let err = self.result.as_ref().err()?;
        Some(crate::domain::failover::failed_words(self.chosen.spec.provider, &err.kind))
    }

    /// What the person is told when this attempt did itself what was to be grilled. `changed`:
    /// files are different after the turn; `collects`: it merges what workers made.
    pub(super) fn ungrilled(&self, changed: bool, collects: bool) -> Option<&'static str> {
        let delegated = self.tools.iter().any(|row| team_choice::hands_out(row));
        let edited = (0..self.tools.len()).any(|at| {
            let step = self.seen.steps.get(at);
            step.is_none_or(|step| step.ok != Some(false)) && (step.is_some_and(|step| step.edit.is_some()) || !files_touched(&self.tools[at..=at]).is_empty())
        });
        team_choice::ungrilled(self.chosen.grill, Made { with_workers: delegated || collects, edited, changed })
    }

    /// A blocked answer becomes the failure it is, and is kept in case nothing else can do the
    /// work. Text already streamed to the screen counts as discarded.
    pub(super) fn set_aside(&mut self, by: BlockedBy) {
        if let Ok(out) = &self.result {
            let err = TurnError::new(kael_backend::ErrorKind::Blocked(by), out.text.clone()).with_usage(out.usage);
            self.kept_answer = std::mem::replace(&mut self.result, Err(err)).ok();
            self.discarded = self.shown_live;
        }
    }
}
