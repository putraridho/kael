//! The plan beside the chat during one attempt: what the agent does to it, whichever way its
//! CLI lets it, and what the front end is shown of it.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use kael_backend::{Event, McpAttachment, Todo, TodoState};
use kael_session::application::ports::PlanStore;
use kael_session::domain::plan_text::{steps_in, take_block, BlockFilter};
use kael_session::domain::work_plan::{PlanRow, StepState, WorkPlan};

use crate::application::ports::PlanNews;
use crate::domain::plan_notes::Hand;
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
    /// The name of the server whose tool changes the plan.
    server: String,
    inner: Mutex<Inner>,
}

#[derive(Default)]
struct Inner {
    /// The agent changed the plan with Kael's tool or block, so its other lists don't count.
    touched: bool,
    /// Takes the plan out of the answer of an agent that writes it there.
    filter: Option<BlockFilter>,
    /// What a plan handed over as a document says beside its steps, not shown yet.
    document: Option<String>,
}

impl PlanWatch {
    pub(super) fn new(store: Arc<dyn PlanStore>, conversation: String, server: String, hand: Hand) -> Self {
        let filter = (hand == Hand::Block).then(BlockFilter::default);
        Self { store, conversation, server, inner: Mutex::new(Inner { filter, ..Inner::default() }) }
    }

    /// Whether `tool` is the agent's tool for the plan, as approvals name it.
    pub(super) fn owns(&self, tool: &str) -> bool {
        tool.strip_prefix("mcp__").and_then(|t| t.strip_prefix(self.server.as_str())).is_some_and(|t| t.starts_with("__"))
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
            Event::Quiet { server } if *server == self.server => {
                self.inner().touched = true;
                if let Ok(Some(plan)) = self.store.load(&self.conversation) {
                    lock_ui(ui).plan(PlanNews::Is(&plan));
                }
            }
            Event::Todos(list) if !self.inner().touched => self.rewrite(&rows_of(list), ui),
            Event::Todos(_) => {}
            Event::TextDelta(bit) => match self.shown(bit) {
                Some(shown) if shown.is_empty() => {}
                Some(shown) => next(&Event::TextDelta(shown)),
                None => next(e),
            },
            Event::Text(text) => match self.without_block(text, ui) {
                Some(rest) if rest.is_empty() => {}
                Some(rest) => next(&Event::Text(rest)),
                None => next(e),
            },
            _ => next(e),
        }
    }

    /// The attempt is over: the answer without the plan, and what was still to show.
    pub(super) fn close(&self, answer: Option<&mut String>, ui: &SharedUi<'_>, next: &mut dyn FnMut(&Event)) {
        if let Some(document) = self.inner().document.take() {
            next(&Event::Text(document));
        }
        if let Some(answer) = answer {
            if let Some(rest) = self.without_block(answer, ui) {
                *answer = rest;
            }
        }
    }

    /// Claude hands its plan over (`ExitPlanMode`): its steps go to the list unless the agent put
    /// them there itself, and the rest is shown. Returns what Claude is told.
    pub(super) fn handed_over(&self, document: Option<&str>, ui: &SharedUi<'_>) -> String {
        let document = document.unwrap_or_default().trim();
        let (rest, rows) = steps_in(document);
        if !rows.is_empty() && !self.inner().touched {
            self.rewrite(&rows, ui);
            self.entitle(document, ui);
        }
        let says_more = rest.lines().any(|l| !l.trim().is_empty() && !l.starts_with('#'));
        self.inner().document = says_more.then_some(rest);
        HANDED_OVER.to_string()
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
            self.change(ui, &mut |plan| plan.rewrite(rows));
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
    fn without_block(&self, text: &str, ui: &SharedUi<'_>) -> Option<String> {
        self.inner().filter.as_mut().map(|f| *f = BlockFilter::default())?;
        let (rest, rows) = take_block(text);
        self.rewrite(&rows, ui);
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
