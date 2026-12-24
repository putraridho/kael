//! Answering a running turn's tool approvals through the [`Ui`].

use std::path::{Component, Path};
use std::sync::{Arc, Mutex, PoisonError};

use kael_backend::{self as backend, Approver, Decision, Event, PermissionRequest, Questioner};
use kael_approval::domain::question::{Answer, QuestionRequest};
use kael_approval::application::extension_hooks as hooks;
use kael_approval::application::extension_hooks::Hooks;
use kael_approval::domain::mode::{Mode, SharedMode};
use kael_approval::domain::always_plan;
use kael_approval::domain::permission_request;
use kael_approval::domain::read_command::{reads_with_facts, Reads};
use kael_approval::domain::plan_mode::{self, InPlan};
use kael_approval::domain::project_rename;
use kael_approval::domain::permission_rule;
use kael_approval::domain::grantable::{normalize_path, touches_protected_path, Places};
use crate::application::cancel::Cancel;
use crate::application::plan_watch::PlanWatch;
use crate::application::ports::{settle, settled_decision, Ui};

/// The UI as the event callback and the approver share it; they never run at once.
pub(super) type SharedUi<'a> = Mutex<&'a mut (dyn Ui + 'a)>;

pub(super) fn lock_ui<'g, 'a>(ui: &'g SharedUi<'a>) -> std::sync::MutexGuard<'g, &'a mut (dyn Ui + 'a)> {
    ui.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Answers a running turn's tool approvals through the [`Ui`]: decides what "always" would
/// save, asks, saves it when the person says "always", tells the UI how it ended, and stops
/// the turn when they interrupt the question.
pub(super) struct EngineApprover<'a> {
    pub(super) ui: &'a SharedUi<'a>,
    pub(super) cancel: &'a Cancel,
    /// The project folder, where "always" saves its rule.
    pub(super) dir: &'a Path,
    /// The turn's mode, which the person may change while it runs: [`Mode::Auto`] allows tool
    /// requests without asking.
    pub(super) mode: &'a SharedMode,
    /// `pre_tool` hooks may refuse a call before anyone is asked.
    pub(super) hooks: &'a Arc<Hooks>,
    /// `CODE_ALLOWED_TOOLS`: calls these rules allow are not asked about.
    pub(super) allowed_tools: &'a [String],
    /// The rules the person already saved, and where an "always" answer is saved.
    pub(super) rules: &'a dyn kael_approval::application::ports::RememberedRules,
    /// The project, home and temp folders and the disk they are on, for judging grants.
    pub(super) places: Places,
    /// Where Claude Code writes a plan before it shows it: the one thing Plan mode lets it write.
    pub(super) plans: Option<std::path::PathBuf>,
    /// Whether no worker's changes merge without a yes, so that collecting their results is only
    /// reading them.
    pub(super) workers_wait: &'a (dyn Fn() -> bool + Sync),
    /// Whether the CLI asks before a command that only reads as well (Codex in ask mode), which
    /// needs no card. Where it does not, a question about one is there because its own settings
    /// ask for it.
    pub(super) asks_about_reads: bool,
    /// The plan beside the chat: its own tool is never asked about, and a plan Claude hands over
    /// goes there instead of on a question.
    pub(super) plan: Option<&'a PlanWatch>,
    /// Set once an "always" answer saved its rule: the settings file is then Kael's own
    /// write, not the turn's change.
    pub(super) saved_rule: std::sync::atomic::AtomicBool,
    /// Set once the person or a hook refused a tool call: what the model then says it could not
    /// do is what they asked for, and another model would be refused the same.
    pub(super) said_no: std::sync::atomic::AtomicBool,
}

/// Kael's own tool that puts a worker's changes in the person's files.
pub const MERGES_WORK: &str = "mcp__kael__merge";

/// Kael's own tools for a planner that change nothing while [`EngineApprover::workers_wait`].
const LOOKS_AT_WORKERS: [&str; 3] = ["mcp__kael__list_models", "mcp__kael__wait", "mcp__kael__show_diff"];

/// How often an open question looks whether the person picked auto meanwhile.
const MODE_LOOK: std::time::Duration = std::time::Duration::from_millis(100);

impl EngineApprover<'_> {
    /// Resolves once the mode is auto, which answers the question that is open too.
    async fn until_auto(&self) {
        while self.mode.get() != Mode::Auto {
            tokio::time::sleep(MODE_LOOK).await;
        }
    }

    /// The answer to a call that only has to do with the plan beside the chat.
    fn about_the_plan(&self, req: &PermissionRequest) -> Option<Decision> {
        let plan = self.plan?;
        if plan.owns(&req.tool) {
            return Some(Decision::Allow);
        }
        let hands_over = req.tool == plan_mode::SHOWS_THE_PLAN && self.mode.get() == Mode::Plan;
        hands_over.then(|| Decision::Deny { reason: plan.handed_over(req.input.str_field("plan"), self.ui) })
    }

    async fn answer(&self, req: &PermissionRequest) -> Decision {
        if let Some(settled) = self.about_the_plan(req) {
            return settled;
        }
        if let Some(outcome) = hooks::runner::refusal_for(self.hooks, &req.tool, &req.summary).await {
            for warning in &outcome.warnings {
                lock_ui(self.ui).event(&Event::Hint(warning.clone()));
            }
            if let Some(reason) = outcome.refused {
                self.said_no.store(true, std::sync::atomic::Ordering::SeqCst);
                lock_ui(self.ui).event(&Event::Hint(format!("a hook refused {}: {reason}", req.tool)));
                return Decision::Deny { reason };
            }
        }
        let places = &self.places;
        let protected = touches_protected_path(&req.tool, &req.input, req.blocked_path.as_deref(), places);
        if self.mode.get() == Mode::Plan {
            let field = |name| req.input.str_field(name);
            match plan_mode::in_plan_with_facts(&req.tool, field("command"), field("file_path"), &places.project, self.plans.as_deref(), places.disk.0.as_ref()) {
                InPlan::Allow
                    if !protected
                        && (req.blocked_path.as_deref().is_none_or(|p| Path::new(p) == places.project || project_edit_target(p, places))
                            || req.tool != "Bash") =>
                {
                    return Decision::Allow;
                }
                InPlan::Allow | InPlan::Ask => {}
                InPlan::Refuse => {
                    self.said_no.store(true, std::sync::atomic::Ordering::SeqCst);
                    lock_ui(self.ui).event(&Event::Hint(plan_mode::REFUSED_NOTE.to_string()));
                    return Decision::Deny { reason: plan_mode::REFUSED.to_string() };
                }
            }
        }
        let command = req.input.str_field("command").filter(|_| req.tool == "Bash" && req.blocked_path.is_none());
        if self.asks_about_reads && !protected && command.is_some_and(|c| reads_with_facts(c, &places.project, places.disk.0.as_ref()) == Reads::Here) {
            return Decision::Allow;
        }
        if self.mode.get() == Mode::Ask && LOOKS_AT_WORKERS.contains(&req.tool.as_str()) && (self.workers_wait)() {
            return Decision::Allow;
        }
        if !protected && self.rules.remembered(&req.tool, &req.input, req.blocked_path.as_deref(), places).is_some() {
            lock_ui(self.ui).event(&Event::Hint(permission_request::remembered_allowed(&req.summary)));
            return Decision::Allow;
        }
        if !protected && self.mode.get() != Mode::Plan && permission_rule::allowed_by(self.allowed_tools, &req.tool, req.input.str_field("command")) {
            lock_ui(self.ui).event(&Event::Hint(permission_request::allowed_by_setting(&req.summary)));
            return Decision::Allow;
        }
        if self.mode.get() == Mode::Edit
            && !protected
            && req.blocked_path.is_none()
            && req.tool == "Edit"
            && req.input.str_field("file_path").is_some_and(|file| project_edit_target(file, places))
        {
            lock_ui(self.ui).event(&Event::Hint(permission_request::auto_allowed(&req.summary)));
            return Decision::Allow;
        }
        if self.mode.get() == Mode::Edit && !protected && req.tool == "Bash" && req.input.str_field("command").is_some_and(|c| project_rename::is_project_rename(c, places)) {
            lock_ui(self.ui).event(&Event::Hint(permission_request::rename_allowed(&req.summary)));
            return Decision::Allow;
        }
        if self.mode.get() == Mode::Auto && !protected {
            lock_ui(self.ui).event(&Event::Hint(permission_request::auto_allowed(&req.summary)));
            return Decision::Allow;
        }
        let offer = always_plan::always_plan(&req.tool, &req.input, req.blocked_path.as_deref(), places);
        let question = lock_ui(self.ui).ask_permission(req, &offer);
        let asked = if protected {
            question.await
        } else {
            tokio::select! {
                asked = question => asked,
                () = self.until_auto() => {
                    let mut ui = lock_ui(self.ui);
                    ui.permission_allowed_by_mode(req);
                    ui.event(&Event::Hint(permission_request::auto_allowed(&req.summary)));
                    return Decision::Allow;
                }
            }
        };
        if let Some(Decision::Deny { reason }) = &asked {
            if reason == backend::NO_ONE_TO_ASK {
                let hint = if self.mode.get() == Mode::Plan { plan_mode::DENIED_UNASKED.to_string() } else { permission_request::denied_without_asking(&req.tool) };
                lock_ui(self.ui).event(&Event::Hint(hint));
                return Decision::Deny { reason: reason.clone() };
            }
        }
        let settled = settle(self.rules, asked, &offer, self.dir);
        if matches!(settled, kael_approval::domain::always_plan::Settled::Remembered(_)) {
            self.saved_rule.store(true, std::sync::atomic::Ordering::SeqCst);
        }
        lock_ui(self.ui).permission_settled(req, &settled);
        let decision = settled_decision(&settled);
        if matches!(decision, Some(Decision::Deny { .. })) {
            self.said_no.store(true, std::sync::atomic::Ordering::SeqCst);
        }
        decision.unwrap_or_else(|| {
            self.cancel.cancel();
            Decision::Deny { reason: "the user interrupted the turn".into() }
        })
    }
}

impl Questioner for EngineApprover<'_> {
    fn ask<'a>(&'a self, req: &'a QuestionRequest) -> std::pin::Pin<Box<dyn std::future::Future<Output = Vec<Answer>> + Send + 'a>> {
        lock_ui(self.ui).ask_questions(req)
    }

    fn withdrawn(&self, req: &QuestionRequest) {
        lock_ui(self.ui).questions_withdrawn(req);
    }
}

impl Approver for EngineApprover<'_> {
    fn questioner(&self) -> &dyn Questioner {
        self
    }

    fn elicit<'a>(&'a self, req: &'a backend::ElicitationRequest) -> std::pin::Pin<Box<dyn std::future::Future<Output = backend::ElicitationAnswer> + Send + 'a>> {
        lock_ui(self.ui).elicit(req)
    }

    fn elicitation_withdrawn(&self, req: &backend::ElicitationRequest) {
        lock_ui(self.ui).elicitation_withdrawn(req);
    }

    fn decide<'a>(&'a self, req: &'a PermissionRequest) -> std::pin::Pin<Box<dyn std::future::Future<Output = Decision> + Send + 'a>> {
        Box::pin(self.answer(req))
    }

    fn withdrawn(&self, req: &PermissionRequest) {
        lock_ui(self.ui).permission_withdrawn(req);
    }
}

/// Whether an `Edit` target stays inside `places.project` without `..` climbs or symlinks
/// leading outside.
fn project_edit_target(file: &str, places: &Places) -> bool {
    let given = Path::new(file);
    let full = if given.is_absolute() { given.to_path_buf() } else { places.project.join(given) };
    let Ok(rest) = full.strip_prefix(&places.project) else { return false };
    let mut parts = rest.components().filter(|c| !matches!(c, Component::CurDir)).peekable();
    if parts.peek().is_none() || !parts.all(|c| matches!(c, Component::Normal(_))) {
        return false;
    }
    let clean = normalize_path(&full);
    let disk = &places.disk.0;
    if disk.is_symlink(&clean) {
        return false;
    }
    let real_project = disk.real_path(&places.project).unwrap_or_else(|| places.project.clone());
    if disk.real_path(&clean).is_some_and(|real| !real.starts_with(&real_project)) {
        return false;
    }
    clean.ancestors().skip(1).take_while(|a| a.starts_with(&places.project) && *a != places.project).all(|ancestor| {
        !disk.is_symlink(ancestor) && disk.real_path(ancestor).is_none_or(|real| real.starts_with(&real_project))
    })
}
