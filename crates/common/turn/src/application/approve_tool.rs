//! Answering a running turn's tool approvals through the [`Ui`].

use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::path::{Component, Path};
use std::sync::{Arc, Mutex, PoisonError};

use kael_backend::{self as backend, Approver, Decision, Event, PermissionRequest, Questioner};
use kael_approval::domain::question::{self, Answer, QuestionRequest};
use kael_approval::application::extension_hooks as hooks;
use kael_approval::application::extension_hooks::Hooks;
use kael_approval::domain::mode::{Mode, SharedMode};
use kael_approval::domain::always_plan;
use kael_approval::domain::auto_guard;
use kael_approval::domain::auto_skip::{skipped_line, Refusal, Skipped, Why, SANDBOX_STOPPED};
use kael_approval::domain::permission_request;
use kael_approval::domain::read_command::{reads_with_facts, Reads};
use kael_approval::domain::plan_mode::{self, InPlan};
use kael_approval::domain::project_rename;
use kael_approval::domain::permission_rule;
use kael_approval::domain::grantable::{normalize_path, touches_protected_path, Places};
use crate::application::cancel::Cancel;
use crate::application::kept_folder::KeptFolder;
use crate::application::plan_watch::PlanWatch;
use crate::application::ports::{settle, settled_decision, Ui};
use crate::application::skips::Skips;

/// The UI as the event callback and the approver share it; they never run at once.
pub(super) type SharedUi<'a> = Mutex<&'a mut (dyn Ui + 'a)>;

pub(super) fn lock_ui<'g, 'a>(ui: &'g SharedUi<'a>) -> std::sync::MutexGuard<'g, &'a mut (dyn Ui + 'a)> {
    ui.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Answers a running turn's tool approvals through the [`Ui`]: decides what "always" would
/// save, asks, saves it when the person says "always", tells the UI how it ended, and stops
/// the turn when they interrupt the question. When the person's own mode is [`Mode::Auto`], nobody
/// is there to answer, so nothing is asked: a call runs, or is skipped with a reason the model
/// goes on with.
pub(super) struct EngineApprover<'a> {
    pub(super) ui: &'a SharedUi<'a>,
    pub(super) cancel: &'a Cancel,
    /// The project folder, where "always" saves its rule.
    pub(super) dir: &'a Path,
    /// The turn's mode, which the person may change while it runs.
    pub(super) mode: &'a SharedMode,
    /// The mode the person is in, which is another one while a command that runs in a mode of its
    /// own has the turn (`/review` and `/compact` only read): [`Mode::Auto`] means that nobody
    /// answers, whichever mode the turn is in.
    pub(super) persons_mode: &'a SharedMode,
    /// `pre_tool` hooks may refuse a call before anyone is asked.
    pub(super) hooks: &'a Arc<Hooks>,
    /// `CODE_ALLOWED_TOOLS`: calls these rules allow are not asked about.
    pub(super) allowed_tools: &'a [String],
    /// Whether [`auto_guard`] filters calls in `auto` mode (default off, toggled by `/guard on|off`).
    pub(super) auto_guard: bool,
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
    /// What auto mode skipped in this turn. No [`EngineApprover::said_no`]: nobody looked at it, so
    /// a check that failed may still be tried again on a stronger model.
    pub(super) skipped: Mutex<Vec<Skipped>>,
    /// How often it did, repeats included.
    pub(super) skips_made: std::sync::atomic::AtomicUsize,
    /// The conversation's list of those, with the one the person allowed since (`/skipped`).
    pub(super) skips: &'a Skips,
    /// The folder the CLI's shell is in, when it keeps it between commands and does not name it.
    pub(super) shell: Option<KeptFolder>,
    /// The calls that were refused with nobody there and those that ran.
    pub(super) repeats: Mutex<Repeats>,
    /// Told once a call was refused [`TRIES_OF_ONE_CALL`] times.
    pub(super) gets_nowhere: tokio::sync::Notify,
    /// The questions that are on the person's screen.
    pub(super) open: Mutex<Vec<Open>>,
}

/// A question that waits for the person.
pub(super) enum Open {
    Permission(PermissionRequest),
    Questions(QuestionRequest),
    Form(backend::ElicitationRequest),
}

impl Open {
    fn id(&self) -> &str {
        match self {
            Self::Permission(req) => &req.id,
            Self::Questions(req) => &req.id,
            Self::Form(req) => &req.id,
        }
    }
}

/// How often a model may try a call that auto mode refuses before its attempt ends, when nothing
/// new runs in between: one that gets no further would spend the night on it.
pub(super) const TRIES_OF_ONE_CALL: u32 = 20;

/// How often each call was refused since a call ran that had not run before.
#[derive(Default)]
pub(super) struct Repeats {
    refused: HashMap<(String, String), u32>,
    ran: HashSet<u64>,
}

impl Repeats {
    fn ran(&mut self, req: &PermissionRequest) {
        let mut call = std::hash::DefaultHasher::new();
        (&req.tool, format!("{:?}", req.input)).hash(&mut call);
        if self.ran.insert(call.finish()) {
            self.refused.clear();
        }
    }

    /// Whether `req` was now refused [`TRIES_OF_ONE_CALL`] times.
    fn refused(&mut self, req: &PermissionRequest) -> bool {
        let tries = self.refused.entry((req.tool.clone(), req.summary.clone())).or_default();
        *tries += 1;
        *tries >= TRIES_OF_ONE_CALL
    }

    fn too_often(&self) -> Option<String> {
        self.refused.iter().find(|(_, tries)| **tries >= TRIES_OF_ONE_CALL).map(|((_, summary), _)| summary.clone())
    }
}

/// Kael's own tool that puts a worker's changes in the person's files.
pub const MERGES_WORK: &str = "mcp__kael__merge";

/// Read-only `kael party` inspection tools that may run without prompting.
const PARTY_READ_TOOLS: &[&str] = &["mcp__kael__party_list", "mcp__kael__party_read", "mcp__kael__party_wait"];

/// Kael's own tools for a planner that change nothing while [`EngineApprover::workers_wait`].
const LOOKS_AT_WORKERS: [&str; 3] = ["mcp__kael__list_models", "mcp__kael__wait", "mcp__kael__show_diff"];

/// How often an open question looks whether the person picked auto mode meanwhile.
const MODE_LOOK: std::time::Duration = std::time::Duration::from_millis(100);

impl EngineApprover<'_> {
    /// Whether the person left the turn to itself.
    fn unattended(&self) -> bool {
        self.mode.get() == Mode::Auto || self.persons_mode.get() == Mode::Auto
    }

    /// Resolves once the person left the turn to itself, which settles the question that is open
    /// too.
    async fn until_unattended(&self) {
        while !self.unattended() {
            tokio::time::sleep(MODE_LOOK).await;
        }
    }

    /// Wait for the person's answer to `open`, or for them to leave the turn to itself: `None` then.
    /// While it waits [`EngineApprover::take_down`] can take it off the screen.
    async fn waits<T>(&self, open: Open, asking: impl std::future::Future<Output = T>) -> Option<T> {
        let id = open.id().to_string();
        let all = || self.open.lock().unwrap_or_else(PoisonError::into_inner);
        all().push(open);
        let answer = tokio::select! {
            answer = asking => Some(answer),
            () = self.until_unattended() => None,
        };
        if answer.is_some() {
            all().retain(|other| other.id() != id);
        } else {
            self.take_down();
        }
        answer
    }

    /// Take what is still open off the person's screen: nobody hears the answer any more.
    pub(super) fn take_down(&self) {
        let open = std::mem::take(&mut *self.open.lock().unwrap_or_else(PoisonError::into_inner));
        for one in &open {
            let mut ui = lock_ui(self.ui);
            match one {
                Open::Permission(req) => ui.permission_settled_by_mode(req),
                Open::Questions(req) => ui.questions_withdrawn(req),
                Open::Form(req) => ui.elicitation_withdrawn(req),
            }
        }
    }

    fn hint(&self, text: String) {
        lock_ui(self.ui).event(&Event::Hint(text));
    }

    /// Skip something, for the list the person sees when they are back.
    fn skip(&self, skipped: Skipped) {
        self.hint(skipped_line(&skipped));
        self.skips_made.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        self.skips.add(skipped.clone());
        let mut all = self.skipped.lock().unwrap_or_else(PoisonError::into_inner);
        if !all.contains(&skipped) {
            all.push(skipped);
        }
    }

    pub(super) fn skips_made(&self) -> usize {
        self.skips_made.load(std::sync::atomic::Ordering::SeqCst)
    }

    /// What auto mode skipped in this turn.
    pub(super) fn take_skipped(&self) -> Vec<Skipped> {
        std::mem::take(&mut *self.skipped.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// The person allowed this very call from `/skipped`: it runs, this once.
    fn allowed_since(&self, req: &PermissionRequest) -> Option<Decision> {
        self.skips.passes(req).then(|| {
            self.hint(permission_request::allowed_from_skipped(&req.summary));
            Decision::Allow
        })
    }

    /// The call that was refused too often in this attempt, if one was.
    pub(super) fn tried_too_often(&self) -> Option<String> {
        self.repeats.lock().unwrap_or_else(PoisonError::into_inner).too_often()
    }

    /// Count a refusal nobody was there for. A command that the sandbox stopped did run, so it is
    /// none.
    fn note_refusal(&self, req: &PermissionRequest) {
        if !req.is_sandbox_retry() && self.repeats.lock().unwrap_or_else(PoisonError::into_inner).refused(req) {
            self.gets_nowhere.notify_one();
        }
    }

    /// Settle a call with nobody to ask: it is allowed unless [`auto_guard`] refuses it (when
    /// enabled). `CODE_ALLOWED_TOOLS` and saved `/permissions` rules allow what cannot be undone,
    /// never showing a secret or changing what runs later. When `auto_guard` is off (the default,
    /// or `/guard off`), calls and sandbox retries are allowed directly.
    fn decide_alone(&self, req: &PermissionRequest) -> Decision {
        if self.mode.get() == Mode::Plan && req.tool == plan_mode::SHOWS_THE_PLAN {
            self.said_no.store(true, std::sync::atomic::Ordering::SeqCst);
            self.hint(plan_mode::REFUSED_NOTE.to_string());
            return Decision::Deny { reason: plan_mode::ANSWER_INSTEAD.to_string() };
        }
        if !self.auto_guard {
            if self.is_worth_a_line(req) {
                self.hint(permission_request::auto_allowed(&req.summary));
            }
            return Decision::Allow;
        }
        let (places, blocked, command) = (&self.places, req.blocked_path.as_deref(), req.input.str_field("command"));
        let Some(refusal) = auto_guard::refuses(&req.tool, &req.input, blocked, places) else {
            if req.is_sandbox_retry() {
                self.hint(permission_request::stays_in_the_sandbox(&req.summary));
                return Decision::Deny { reason: SANDBOX_STOPPED.to_string() };
            }
            if self.is_worth_a_line(req) {
                self.hint(permission_request::auto_allowed(&req.summary));
            }
            return Decision::Allow;
        };
        if refusal.why == Why::CannotUndo {
            if permission_rule::allowed_by(self.allowed_tools, &req.tool, command) {
                self.hint(permission_request::allowed_by_setting(&req.summary));
                return Decision::Allow;
            }
            if self.rules.allows_by_rule(&req.tool, command, places) {
                self.hint(permission_request::remembered_allowed(&req.summary));
                return Decision::Allow;
            }
        }
        let refusal = if self.skips.ran_already(req) {
            Refusal { what: format!("ran once already with the person's yes from /skipped: look first what it did. It {}", refusal.what), ..refusal }
        } else {
            refusal
        };
        self.skip(Skipped::of(req, &refusal));
        Decision::Deny { reason: refusal.told() }
    }

    /// A command that only reads the project, from a CLI that asks about those too: not worth a
    /// line on the screen, let alone a card.
    fn only_reads_here(&self, req: &PermissionRequest) -> bool {
        let command = req.input.str_field("command").filter(|_| req.tool == "Bash" && req.blocked_path.is_none());
        self.asks_about_reads && command.is_some_and(|c| reads_with_facts(c, &self.places.project, self.places.disk.0.as_ref()) == Reads::Here)
    }

    /// Whether the screen says that auto mode allowed `req`: for a command that does something. In
    /// auto every CLI asks about its reads and its edits too, and those have a row of their own.
    fn is_worth_a_line(&self, req: &PermissionRequest) -> bool {
        let reads = |command| reads_with_facts(command, &self.places.project, self.places.disk.0.as_ref()) != Reads::Not;
        match req.input.str_field("command") {
            Some(command) => !reads(command),
            None => req.tool != "Edit" && req.tool != "Write" && req.tool != "NotebookEdit" && plan_mode::in_plan(&req.tool, None, None, &self.places.project, None) != InPlan::Ask,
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
        let named = self.shell.as_ref().and_then(|shell| shell.named(req, &self.places));
        let here = named.as_ref().unwrap_or(req);
        let places = &self.places;
        let protected = touches_protected_path(&req.tool, &req.input, req.blocked_path.as_deref(), places);
        if self.mode.get() == Mode::Plan {
            let field = |name| req.input.str_field(name);
            match plan_mode::in_plan_with_facts(&req.tool, field("command"), field("file_path"), &places.project, self.plans.as_deref(), places.disk.0.as_ref()) {
                InPlan::Allow
                    if !protected
                        && (req.blocked_path.as_deref().is_none_or(|p| Path::new(p) == places.project || project_edit_target(p, places))
                            || req.tool != "Bash")
                        && !(self.unattended() && self.auto_guard && auto_guard::refuses(&here.tool, &here.input, here.blocked_path.as_deref(), places).is_some()) =>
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
        if self.mode.get() != Mode::Plan {
            if let Some(allowed) = self.allowed_since(here) {
                return allowed;
            }
        }
        if self.unattended() {
            return self.decide_alone(here);
        }
        if !protected && self.only_reads_here(req) {
            return Decision::Allow;
        }
        if !protected && PARTY_READ_TOOLS.contains(&req.tool.as_str()) {
            return Decision::Allow;
        }
        if self.mode.get() == Mode::Ask && LOOKS_AT_WORKERS.contains(&req.tool.as_str()) && (self.workers_wait)() {
            return Decision::Allow;
        }
        if !protected && self.rules.remembered(&req.tool, &req.input, req.blocked_path.as_deref(), places).is_some() {
            self.hint(permission_request::remembered_allowed(&req.summary));
            return Decision::Allow;
        }
        let runs_elsewhere = !self.asks_about_reads && req.blocked_path.is_some() && req.input.str_field("folder").is_some();
        if !protected && !runs_elsewhere && self.mode.get() != Mode::Plan && permission_rule::allowed_by(self.allowed_tools, &req.tool, req.input.str_field("command")) {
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
        if self.mode.get() == Mode::Edit && !protected && req.tool == "Bash" && (self.asks_about_reads || runs_in_the_project(req)) && req.input.str_field("command").is_some_and(|c| project_rename::is_project_rename(c, places)) {
            lock_ui(self.ui).event(&Event::Hint(permission_request::rename_allowed(&req.summary)));
            return Decision::Allow;
        }
        let offer = always_plan::always_plan(&req.tool, &req.input, req.blocked_path.as_deref(), places);
        let question = lock_ui(self.ui).ask_permission(req, &offer);
        let Some(asked) = self.waits(Open::Permission(req.clone()), question).await else {
            return self.decide_alone(here);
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
        Box::pin(async move {
            if !self.unattended() {
                let asking = lock_ui(self.ui).ask_questions(req);
                if let Some(answers) = self.waits(Open::Questions(req.clone()), asking).await {
                    return answers;
                }
            }
            self.hint(question::left_to_the_model(req));
            vec![Answer::PickYourself]
        })
    }

    fn withdrawn(&self, req: &QuestionRequest) {
        lock_ui(self.ui).questions_withdrawn(req);
    }
}

impl Approver for EngineApprover<'_> {
    fn unattended(&self) -> Option<bool> {
        Some(EngineApprover::unattended(self))
    }

    fn questioner(&self) -> &dyn Questioner {
        self
    }

    fn elicit<'a>(&'a self, req: &'a backend::ElicitationRequest) -> std::pin::Pin<Box<dyn std::future::Future<Output = backend::ElicitationAnswer> + Send + 'a>> {
        Box::pin(async move {
            if !self.unattended() {
                let asking = lock_ui(self.ui).elicit(req);
                if let Some(answer) = self.waits(Open::Form(req.clone()), asking).await {
                    return answer;
                }
            }
            self.skip(Skipped::request(&req.server, &req.message));
            backend::ElicitationAnswer::Decline
        })
    }

    fn elicitation_withdrawn(&self, req: &backend::ElicitationRequest) {
        lock_ui(self.ui).elicitation_withdrawn(req);
    }

    fn decide<'a>(&'a self, req: &'a PermissionRequest) -> std::pin::Pin<Box<dyn std::future::Future<Output = Decision> + Send + 'a>> {
        Box::pin(async move {
            let decision = self.answer(req).await;
            match &decision {
                Decision::Deny { .. } if self.unattended() => self.note_refusal(req),
                Decision::Deny { .. } => {}
                Decision::Allow | Decision::AllowAlways => {
                    self.repeats.lock().unwrap_or_else(PoisonError::into_inner).ran(req);
                    if let Some(shell) = &self.shell {
                        shell.runs(req);
                    }
                }
            }
            decision
        })
    }

    fn withdrawn(&self, req: &PermissionRequest) {
        lock_ui(self.ui).permission_withdrawn(req);
    }
}

/// A command that a CLI runs in another folder names it.
fn runs_in_the_project(req: &PermissionRequest) -> bool {
    req.blocked_path.is_none() && req.input.str_field("folder").is_none()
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
