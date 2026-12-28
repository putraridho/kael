//! After a turn: check its changes when asked to, judge whether the work was accepted, and
//! keep the outcome where the next turn and the router can see it.

use std::sync::Arc;

use kael_approval::domain::mode::{Mode, SharedMode};
use kael_approval::domain::tool_input::{InputValue, ToolInput};
use kael_backend::{Approver, Decision, PermissionRequest};
use kael_orchestration::application::ports::{Checks, QuickChecks};
use kael_routing::domain::track_record::TrackRecords;
use kael_session::domain::turn_status::TurnStatus;
use kael_shared::domain::acceptance::{judge, rework_of, Evidence, Prior, Quality};
use kael_shared::application::deferred::Deferred;
use kael_shared::{ProviderId, Usage};
use crate::application::approve_tool::{EngineApprover, SharedUi};
use crate::application::cancel::Cancel;
use crate::application::ports::Ui;
use crate::application::turn_report::{AttemptUsage, TurnReport};
use crate::application::verify::verify;
use crate::domain::outcomes::{spent_tokens, Outcomes};
use crate::domain::turn_check::{ran_check, ToolStep};
use crate::domain::verification::{failure_context, Verification};
use crate::domain::verify_mode::VerifyMode;
use super::Engine;

/// What past turns came to, and the part of it the router reads.
#[derive(Default)]
pub(super) struct Learned {
    pub(super) outcomes: Outcomes,
    pub(super) records: TrackRecords,
}

impl From<Outcomes> for Learned {
    fn from(outcomes: Outcomes) -> Self {
        Self { records: outcomes.records(), outcomes }
    }
}

/// What the engine keeps to check, judge and learn from turns.
pub(super) struct QualityState {
    /// `/verify`: auto by default, so a turn that changed files is checked; `off` turns it off.
    pub(super) verify: VerifyMode,
    /// Runs the check; `None` verifies nothing.
    pub(super) checks: Option<Arc<dyn Checks>>,
    /// Finds the cheap check of the project for `auto`.
    pub(super) quick: Option<Arc<dyn QuickChecks>>,
    /// Let accepted outcomes reorder equal-tier models (`JEV_LEARNED_ROUTING`).
    pub(super) learn: bool,
    /// What the past turns, from the audit log and this session, came to. It may still be
    /// loading: only a turn that routes or records an outcome waits for it.
    pub(super) past: Deferred<Learned>,
    /// The failed check of the last turn, to tell the next one.
    pub(super) pending_failure: Option<String>,
    /// That failure while the turn it is told to runs: the model gets it ahead of the prompt,
    /// but the transcript keeps the person's own words.
    pub(super) told: Option<String>,
    /// What the last turn left behind, to spot rework.
    pub(super) prior: Option<Prior>,
    /// Of the turn in progress: tokens over all its attempts, the task type, and the failed
    /// tool calls of the attempt that ended it.
    pub(super) spent: u64,
    /// The same tokens attempt by attempt, with the model of each, for the turn's report.
    pub(super) attempt_usage: Vec<AttemptUsage>,
    pub(super) task: String,
    pub(super) tool_errors: u32,
    /// The tool calls and results of the attempt that answered.
    pub(super) steps: Vec<ToolStep>,
    /// A check the turn already ran and passed after its last change is not run again
    /// (`JEV_VERIFY_REUSE`, off by default).
    pub(super) reuse_turn_check: bool,
    /// A correction attributed to the preceding answered turn, persisted as rework.
    pub(super) corrected: bool,
    /// Minimum tier during a single bounded quality retry.
    pub(super) retry_floor: Option<kael_catalog::domain::model_table::Tier>,
    pub(super) verify_ms: u64,
    pub(super) rejected_attempts: Vec<kael_shared::domain::acceptance::RejectedAttempt>,
    /// The final answer already took its change snapshot and verification decision.
    pub(super) answer_checked: bool,
}

impl Default for QualityState {
    fn default() -> Self {
        Self {
            verify: VerifyMode::Auto,
            checks: None,
            quick: None,
            learn: true,
            past: Deferred::default(),
            pending_failure: None,
            told: None,
            prior: None,
            spent: 0,
            attempt_usage: Vec::new(),
            task: String::new(),
            tool_errors: 0,
            steps: Vec::new(),
            reuse_turn_check: false,
            corrected: false,
            retry_floor: None,
            verify_ms: 0,
            rejected_attempts: Vec::new(),
            answer_checked: false,
        }
    }
}

impl QualityState {
    /// The same for a copy of the engine that runs no turn: past outcomes stay with the
    /// original, which may still be reading them.
    pub(super) fn beside(&self) -> Self {
        Self {
            verify: self.verify.clone(),
            checks: self.checks.clone(),
            quick: self.quick.clone(),
            learn: self.learn,
            reuse_turn_check: self.reuse_turn_check,
            ..Self::default()
        }
    }

    pub(super) fn begin_turn(&mut self) {
        self.spent = 0;
        self.attempt_usage.clear();
        self.task.clear();
        self.tool_errors = 0;
        self.steps.clear();
        self.corrected = false;
        self.retry_floor = None;
        self.verify_ms = 0;
        self.rejected_attempts.clear();
        self.answer_checked = false;
    }

    pub(super) fn add_spend(&mut self, provider: ProviderId, model: &str, usage: &Usage) {
        self.spent = self.spent.saturating_add(spent_tokens(usage));
        self.attempt_usage.push(AttemptUsage { provider, model: model.to_string(), usage: *usage });
    }
}

impl Engine {
    /// Start telling this turn's model what the last check found.
    pub(super) fn tell_check_context(&mut self) {
        self.quality.told = self.quality.pending_failure.take();
    }

    /// The prompt as the model gets it: after a failed check, what failed comes first.
    pub(super) fn with_check_context(&self, prompt: &str) -> String {
        match &self.quality.told {
            Some(context) => format!("{context}\n\n{prompt}"),
            None => prompt.to_string(),
        }
    }

    /// Stop telling it. A turn that never started a model did not use it: keep it for the next.
    pub(super) fn end_check_context(&mut self, started: bool) {
        let told = self.quality.told.take();
        if !started && self.quality.pending_failure.is_none() {
            self.quality.pending_failure = told;
        }
    }

    /// The command that checks this turn, `None` when nothing is to run (and why, for the person).
    fn check_command(&self) -> Result<String, String> {
        if let Some(check) = self.trial_check() {
            return Ok(check.to_string());
        }
        match &self.quality.verify {
            VerifyMode::Off => Err(String::new()),
            VerifyMode::Command(c) => Ok(c.clone()),
            VerifyMode::Auto => self
                .quality
                .quick
                .as_ref()
                .and_then(|q| q.quick_command(&self.dir))
                .ok_or_else(|| "no cheap check found for this folder".to_string()),
        }
    }

    /// When verification is on and the turn answered and changed files (never in plan mode),
    /// run the check, tell the user, count the verdict against the provider that answered, and
    /// keep a failure to tell the next turn. Returns how long the check took.
    pub(super) async fn verify_report(&mut self, report: &mut TurnReport, ui: &mut dyn Ui, cancel: &Cancel) -> u64 {
        self.quality.pending_failure = None;
        if self.mode == Mode::Plan || report.status != TurnStatus::Answered || report.changes.is_none() || cancel.is_cancelled() {
            return 0;
        }
        let Some(checks) = self.quality.checks.clone() else { return 0 };
        let command = match self.check_command() {
            Ok(command) => command,
            Err(why) if why.is_empty() => return 0,
            Err(why) => {
                let v = Verification::Inconclusive { why };
                ui.note(&v.summary());
                report.verification = Some(v);
                return 0;
            }
        };
        if self.quality.reuse_turn_check {
            if let Some(ran) = ran_check(&self.quality.steps, &command, &self.dir) {
                ui.note(&format!("[verify] `{ran}` passed in the turn after its last change; not run again"));
                self.settle(report, &command, Verification::Passed);
                return 0;
            }
        }
        if !self.may_check(&command, ui, cancel).await {
            let v = Verification::Inconclusive { why: format!("you did not allow `{command}` in ask mode") };
            ui.note(&v.summary());
            report.verification = Some(v);
            return 0;
        }
        ui.note(&format!("[verify] running `{command}`"));
        let started = (self.now)();
        let verification = verify(checks, &self.dir, &command, cancel).await;
        let took = (self.now)().saturating_sub(started);
        ui.note(&verification.summary());
        self.settle(report, &command, verification);
        took
    }

    /// In ask mode the check that Kael picked is asked about like the model's commands; one the
    /// person named with `/verify` has their yes.
    async fn may_check(&self, command: &str, ui: &mut dyn Ui, cancel: &Cancel) -> bool {
        if self.mode != Mode::Ask || self.persons_mode() == Mode::Auto || self.quality.verify != VerifyMode::Auto || self.trial_check().is_some() {
            return true;
        }
        let shared_ui: SharedUi = std::sync::Mutex::new(&mut *ui);
        let (mode, persons_mode) = (SharedMode::new(self.mode), SharedMode::new(self.persons_mode()));
        let approver = EngineApprover {
            ui: &shared_ui,
            cancel,
            dir: &self.dir,
            mode: &mode,
            persons_mode: &persons_mode,
            hooks: &self.hooks,
            allowed_tools: &self.allowed_tools,
            auto_guard: self.auto_guard,
            rules: &*self.remembered_rules,
            places: self.places(),
            plans: None,
            plan: None,
            workers_wait: &|| false,
            asks_about_reads: false,
            saved_rule: Default::default(),
            said_no: Default::default(),
            skipped: Default::default(),
            skips_made: Default::default(),
            skips: &self.skips,
            shell: None,
            repeats: Default::default(),
            gets_nowhere: Default::default(),
            open: Default::default(),
        };
        let input = ToolInput::from_fields(vec![("command".into(), InputValue::Text(command.into())), ("asked by".into(), InputValue::Text("Kael, to check this change".into()))]);
        let req = PermissionRequest { id: "kael-check".into(), tool: "Bash".into(), summary: command.into(), input, blocked_path: None };
        tokio::select! {
            decision = approver.decide(&req) => !matches!(decision, Decision::Deny { .. }),
            () = self.follow_mode(&mode, &persons_mode) => false,
        }
    }

    /// Count the verdict against the provider that answered, keep a failure to tell the next
    /// turn, and put the verdict in the report.
    fn settle(&mut self, report: &mut TurnReport, command: &str, verification: Verification) {
        if let Some(provider) = report.provider {
            self.guards.scoreboard.record_verification(provider, &verification);
        }
        if let Verification::Failed { output } = &verification {
            self.quality.pending_failure = Some(failure_context(command, output));
        }
        report.verification = Some(verification);
    }

    /// Judge the finished turn from what was observed, and remember it: in the report (for the
    /// audit log), for spotting rework next turn, and in the outcomes the router reads.
    pub(super) fn grade(&mut self, report: &mut TurnReport, verify_ms: u64) {
        let files: Vec<String> = report.changes.as_ref().map(|c| c.files.iter().map(|f| f.path.clone()).collect()).unwrap_or_default();
        let check = report.verification.as_ref().and_then(Verification::verdict);
        let acceptance = judge(&Evidence { answered: report.status == TurnStatus::Answered, changed_files: !files.is_empty(), check, tool_errors: self.quality.tool_errors });
        let rework = if self.quality.corrected {
            kael_shared::domain::acceptance::Rework::AfterCorrection
        } else {
            rework_of(self.quality.prior.as_ref(), &files)
        };
        report.quality = Quality {
            task: self.quality.task.clone(),
            acceptance,
            verify_ms,
            retries: report.attempts.saturating_sub(1),
            rework,
            spent_tokens: self.quality.spent,
            rejected_attempts: std::mem::take(&mut self.quality.rejected_attempts),
        };
        self.quality.prior = Some(Prior { files, failed_check: matches!(check, Some(kael_shared::domain::audit::Verdict::Failed)), reverted: false });
        {
            let key = report.provider.zip(report.model.as_ref()).map(|(provider, model)| format!("{provider} · {model}")).unwrap_or_default();
            let dir = self.dir.display().to_string();
            let past = self.quality.past.get_mut();
            past.outcomes.add_turn(&dir, &key, report.status == TurnStatus::Answered, &report.quality);
            past.records = past.outcomes.records();
        }
    }
}
