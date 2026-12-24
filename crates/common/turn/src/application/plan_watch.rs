//! The plan beside the chat during one attempt: what the agent does to it, whichever way its
//! CLI lets it, and what the front end is shown of it.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use kael_backend::{Event, McpAttachment, Todo, TodoState};
use kael_session::application::ports::PlanStore;
use kael_session::domain::plan_text::{steps_in, take_block, BlockFilter};
use kael_session::domain::work_plan::{PlanRow, Shown, StepState, WorkPlan};

use crate::application::ports::PlanNews;
use super::approve_tool::{lock_ui, SharedUi};

/// Where the plans of conversations are, and how an agent reaches one.
#[derive(Clone)]
pub struct PlanTool {
    pub store: Arc<dyn PlanStore>,
    /// The server of the agent's tool for the plan of a conversation.
    pub server: Arc<dyn Fn(&str) -> McpAttachment + Send + Sync>,
}

/// What Claude is told when it hands its plan over and asks to begin.
const HANDED_OVER: &str = "The user has your plan now and starts the build themselves, maybe after changing it. Don't begin, and don't hand it over again: end your turn with a sentence or two on what they should decide or know, without the steps.";

/// One attempt's view of the plan of its conversation.
pub(super) struct PlanWatch {
    store: Arc<dyn PlanStore>,
    conversation: String,
    /// The server whose tool changes the plan, and that tool as the model calls it; none for an
    /// agent that writes the plan in its answer.
    tool: Option<(String, String)>,
    /// The agent was told how the plan stands and what the person changed.
    told: bool,
    inner: Mutex<Inner>,
}

#[derive(Default)]
struct Inner {
    /// What the agent knows of the plan: how it was when the attempt began, and what it wrote.
    shown: Shown,
    /// The agent changed the plan with Kael's tool or block.
    touched: bool,
    /// The list of the CLI's own to-do tool makes the plan: there was none when it came first.
    own_list: Option<bool>,
    /// The block the agent wrote last. The whole answer has it again.
    block: Vec<PlanRow>,
    /// That to-do tool's list is in the plan.
    listed: bool,
    /// Takes the plan out of the answer of an agent that writes it there.
    filter: Option<BlockFilter>,
    /// What a plan handed over as a document says beside its steps, not shown yet.
    document: Option<String>,
}

impl PlanWatch {
    /// `tool` is the server Kael mounted. Without one, the plan is looked for in the answer when
    /// `told`: the agent knows how to write it there.
    pub(super) fn new(store: Arc<dyn PlanStore>, conversation: String, tool: Option<&McpAttachment>, told: bool) -> Self {
        let filter = (tool.is_none() && told).then(BlockFilter::default);
        let tool = tool.and_then(|t| Some((t.name.clone(), t.quiet_tool()?)));
        let shown = Shown::of(&store.load(&conversation).ok().flatten().unwrap_or_default());
        Self { store, conversation, tool, told, inner: Mutex::new(Inner { shown, filter, ..Inner::default() }) }
    }

    /// Whether `tool` is the agent's tool for the plan, as approvals name it.
    pub(super) fn owns(&self, tool: &str) -> bool {
        self.tool.as_ref().is_some_and(|(_, own)| own == tool)
    }

    fn inner(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Passes `e` on to `next`, but for what is about the plan: that changes the plan and is
    /// shown as such.
    pub(super) fn hear(&self, e: &Event, ui: &SharedUi<'_>, next: &mut dyn FnMut(&Event)) {
        if let Some(document) = self.inner().document.take() {
            next(&Event::Text(document));
        }
        match e {
            Event::Quiet { server } if self.tool.as_ref().is_some_and(|(own, _)| own == server) => {
                self.inner().touched = true;
                if let Ok(Some(plan)) = self.store.load(&self.conversation) {
                    lock_ui(ui).plan(PlanNews::Is(&plan));
                }
            }
            Event::Todos(list) if self.takes_own_list() => {
                self.rewrite(&rows_of(list), ui);
                self.inner().listed |= !list.is_empty();
            }
            Event::Todos(_) => {}
            Event::TextDelta(bit) => match self.shown(bit) {
                Some(shown) if shown.is_empty() => {}
                Some(shown) => next(&Event::TextDelta(shown)),
                None => next(e),
            },
            Event::Text(text) => match self.without_block(text, ui, next) {
                Some(rest) if rest.is_empty() => {}
                Some(rest) => next(&Event::Text(rest)),
                None => next(e),
            },
            _ => next(e),
        }
    }

    /// Whether the list of the CLI's own to-do tool is the plan: not while the agent uses Kael's
    /// tool, never in place of a plan that was there before, and not again once the person took
    /// it away.
    fn takes_own_list(&self) -> bool {
        let there = self.store.load(&self.conversation).is_ok_and(|plan| plan.is_some_and(|p| !p.is_empty()));
        let mut inner = self.inner();
        if inner.listed && !there {
            inner.own_list = Some(false);
        }
        !inner.touched && *inner.own_list.get_or_insert(!there)
    }

    /// The attempt's answer stands: the agent has heard what the person changed by hand.
    pub(super) fn heard(&self) {
        if self.told {
            let _ = self.store.change(&self.conversation, &mut WorkPlan::heard);
        }
    }

    /// The attempt is over: the answer without the plan, and what was still to show.
    pub(super) fn close(&self, answer: Option<&mut String>, ui: &SharedUi<'_>, next: &mut dyn FnMut(&Event)) {
        if let Some(document) = self.inner().document.take() {
            next(&Event::Text(document));
        }
        if let Some(answer) = answer {
            if let Some(rest) = self.without_block(answer, ui, next) {
                *answer = rest;
            }
        }
    }

    /// Claude hands its plan over (`ExitPlanMode`): its steps go to the list unless the agent put
    /// them there itself, and the rest is shown. Returns what Claude is told.
    pub(super) fn handed_over(&self, document: Option<&str>, ui: &SharedUi<'_>) -> String {
        let document = document.unwrap_or_default().trim();
        let (mut rest, rows) = steps_in(document);
        if !self.inner().touched && !rows.is_empty() {
            self.rewrite(&rows, ui);
            self.entitle(document, ui);
        }
        if !self.shows(&rows) {
            rest = document.to_string();
        }
        let says_more = rest.lines().any(|l| !l.trim().is_empty() && !l.starts_with('#'));
        self.inner().document = says_more.then_some(rest);
        HANDED_OVER.to_string()
    }

    /// Whether the plan says all that `rows` say, so nobody misses them in the document.
    fn shows(&self, rows: &[PlanRow]) -> bool {
        let plan = self.store.load(&self.conversation).ok().flatten().unwrap_or_default();
        rows.iter().all(|r| plan.says(&r.text))
    }

    /// A plan without a title takes the document's first heading.
    fn entitle(&self, document: &str, ui: &SharedUi<'_>) {
        let heading = document.lines().find_map(|l| l.strip_prefix("# ")).map(str::trim).unwrap_or_default();
        self.change(ui, &mut |plan| {
            if plan.title.is_empty() {
                plan.entitle(heading);
            }
        });
    }

    fn rewrite(&self, rows: &[PlanRow], ui: &SharedUi<'_>) {
        if !rows.is_empty() {
            let mut shown = self.inner().shown.clone();
            self.change(ui, &mut |plan| plan.rewrite_as_shown(rows, &mut shown));
            self.inner().shown = shown;
        }
    }

    fn change(&self, ui: &SharedUi<'_>, edit: &mut dyn FnMut(&mut WorkPlan)) {
        if let Ok(plan) = self.store.change(&self.conversation, edit) {
            lock_ui(ui).plan(PlanNews::Is(&plan));
        }
    }

    /// What of `bit` to show, when the plan is taken out of the answer.
    fn shown(&self, bit: &str) -> Option<String> {
        self.inner().filter.as_mut().map(|f| f.push(bit))
    }

    /// `text` without its plan block, which changes the plan; `None` when none is looked for.
    /// What the stream still held back is shown first.
    fn without_block(&self, text: &str, ui: &SharedUi<'_>, next: &mut dyn FnMut(&Event)) -> Option<String> {
        let held = self.inner().filter.as_mut().map(|f| std::mem::take(f).finish())?;
        if !held.is_empty() {
            next(&Event::TextDelta(held));
        }
        let (rest, rows) = take_block(text);
        if self.inner().block != rows {
            self.rewrite(&rows, ui);
            self.inner().block = rows;
        }
        Some(rest)
    }
}

fn rows_of(list: &[Todo]) -> Vec<PlanRow> {
    let state = |state| match state {
        TodoState::Open => StepState::Todo,
        TodoState::Doing => StepState::Doing,
        TodoState::Done => StepState::Done,
    };
    list.iter().map(|t| PlanRow { text: t.text.clone(), state: state(t.state), ..PlanRow::default() }).collect()
}
