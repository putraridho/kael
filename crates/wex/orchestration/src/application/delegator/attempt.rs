//! One worker attempt: pick and claim a model, make the worktree, run the CLI, read what it
//! changed and have its tests run.

use std::collections::{HashSet, VecDeque};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use tokio::sync::mpsc;

use serde_json::Value;

use kael_backend::{self as backend, Approver, Effort, Event, ProviderId, Steering, TurnError, TurnOutcome};
use kael_catalog::domain::model_table::ModelSpec;
use kael_checks::domain::diff_slop::DiffScope;
use kael_judgment::domain::security::kept_from_worker;
use crate::domain::brief_signals::{worker_task, BriefSignals};
use crate::domain::delegation::{DelegateRequest, DelegateResult, Landing, ReviewReason};
use crate::domain::grilling::GrillMode;
use crate::domain::file_patch::{split_patch, truncate_report, FileDiff, FileStat, MAX_SUMMARY_CHARS};
use crate::domain::leave::Leave;
use crate::domain::worker_prompt::{in_auto_mode, plan_mode_enforced, worker_prompt_with};
use crate::domain::worker_part::Part;
use crate::domain::worker_pilot::{continue_prompt, into_auto_prompt, restart_prompt, tool_denied_recovery_prompt, PilotMessage};
use crate::domain::worker_step::WorkerStep;

use crate::application::ports::{AttemptLog, CheckRun, LeaveNow, StepEnd};
use super::outcome::{AttemptFailure, AttemptOutcome, Finished, Pending, Verdict};
use super::grill::{Built, Grilled};
use super::mailbox::MailApprover;
use super::piloted::{Answers, PilotedApprover, LOOK_EVERY};
use super::reservation::{create_unless_cancelled, CreateSlot, Reservation};
use super::skips::Skips;
use super::{lock, Delegator};

/// What stands for the report of a worker that ended without one ([`ReviewReason::NoReport`]).
const NO_REPORT: &str = "(none: it ended without an answer after something auto mode left out)";

/// How one worker's run ended.
pub(super) enum Ran {
    /// Its turn ended on its own: an answer or an error.
    Turn(Box<Result<TurnOutcome, TurnError>>),
    /// The person stopped it from Kael.
    Stopped,
}

/// One run of a worker's CLI ([`Delegator::run_worker`]).
pub(super) struct Run<'a> {
    pub(super) id: &'a str,
    pub(super) spec: &'static ModelSpec,
    pub(super) dir: &'a Path,
    /// The prompt as it may leave ([`crate::application::ports::WorkerPolicy::outgoing`]).
    pub(super) prompt: String,
    pub(super) read_only: bool,
    pub(super) effort: Option<Effort>,
    pub(super) messaging: bool,
    /// How many tools the worker called in its runs before this one.
    pub(super) tools_before: usize,
    /// The part it carries and where what auto mode skips of it is kept. `None` for a reviewer:
    /// what it tries is thrown away, so nothing it was refused is missing from the work.
    pub(super) part: Option<(&'a str, &'a Skips)>,
}

/// Which attempt at a delegation this is, for which part, and what auto mode skipped so far.
#[derive(Clone, Copy)]
pub(super) struct Try<'a> {
    pub(super) attempt: u32,
    pub(super) part: &'a Part,
    pub(super) skips: &'a Skips,
}

/// What a run came to: how it ended, the tools it called and its last steps.
pub(super) struct RunEnd {
    pub(super) ran: Ran,
    pub(super) tools: Vec<String>,
    pub(super) steps: Vec<WorkerStep>,
}

/// How one leg of a worker's run (one CLI turn) ended.
pub(super) enum Leg {
    Ended(Result<TurnOutcome, TurnError>),
    Stop,
    /// Run it again from its brief, with this message when there is one.
    Restart(Option<String>),
    /// It finished, but the person's message came too late for it to read: run it again
    /// to carry on with the message.
    Continue(String),
    /// Auto mode was turned on: run it again as auto mode starts a CLI, so that it asks Kael about
    /// each command.
    IntoAuto,
}

/// How long auto mode has to stay on before a worker that began in another mode is started again:
/// Shift-Tab passes it on the way to the next mode.
const AUTO_SETTLES: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 5 });

/// Resolves once auto mode stays on.
async fn stays_in_auto(leave: &LeaveNow) {
    let mut since: Option<Instant> = None;
    while since.is_none_or(|since| since.elapsed() < AUTO_SETTLES) {
        tokio::time::sleep(LOOK_EVERY).await;
        since = (leave() == Leave::All).then(|| since.unwrap_or_else(Instant::now));
    }
}

/// Resolves once the commands of the CLIs that were just stopped are gone.
pub(super) async fn commands_ended() {
    backend::stops_ended().await;
}

impl Delegator {
    /// Run the worker CLI in its worktree. Plan usage it reports feeds the spreading.
    ///
    /// With a [`crate::application::ports::Pilot`] the person can steer the run from
    /// Kael meanwhile: a message goes into the running turn where the CLI takes one, and
    /// elsewhere the turn is cut and run again from the brief with the message (the
    /// worktree keeps what it changed); a restart does the same without one, and a stop ends
    /// the run.
    ///
    /// A run that began in auto mode is judged by auto mode's rules to its end, also after the person
    /// left that mode: its CLI goes on asking about every command, and most of them have no rule
    /// elsewhere. One that began in another mode is started again when auto mode comes on.
    pub(super) async fn run_worker(&self, run: Run<'_>) -> RunEnd {
        let Run { id, spec, dir, prompt, read_only, effort, messaging, tools_before, part } = run;
        let mut backend = (self.backend_factory)(spec.provider);
        if let Some(level) = effort {
            backend.set_effort(level);
        }
        let mail = if messaging { self.attach_mail(&mut *backend, id).await } else { None };
        let mut tools: Vec<String> = Vec::new();
        let history: Mutex<Vec<WorkerStep>> = Mutex::new(Vec::new());
        let step = |s: WorkerStep| {
            let s = s.capped();
            if let Some(records) = &self.records {
                records.note_step(id, &s);
            }
            let mut kept = lock(&history);
            kept.push(s);
            if kept.len() > 64 {
                kept.drain(..32);
            }
        };
        let leave = self.leave_now();
        let refused = Skips::default();
        let in_auto = Arc::new(AtomicBool::new(false));
        let leave_of_the_run: LeaveNow = {
            let (leave, in_auto) = (leave.clone(), in_auto.clone());
            Arc::new(move || if in_auto.load(Ordering::SeqCst) { Leave::All } else { leave() })
        };
        let rules = self.policy.approver(dir, read_only, &self.worktrees.repo(), leave_of_the_run, self.on_skip(id, &refused, part));
        let rules: Arc<dyn Approver> = if mail.is_some() { Arc::new(MailApprover { rules }) } else { rules };
        let answers = Answers::default();
        let approver: Arc<dyn Approver> = match &self.pilot {
            Some(pilot) => Arc::new(PilotedApprover { rules, pilot: pilot.clone(), leave: leave.clone(), records: self.records.clone(), id: id.to_string(), answers: answers.clone(), asked: AtomicU64::new(0), grace: self.pilot_grace }),
            None => rules,
        };
        let steerable = backend.steerable();
        let repo = self.worktrees.repo();
        let prepare = |text: &str| Some(self.policy.outgoing(text, spec.provider, spec.id, (self.now)()));
        let brief_prompt = prompt.clone();
        let mut prompt = prompt;
        if let Some(pilot) = &self.pilot {
            pilot.open(id);
        }
        let unsteered: Mutex<VecDeque<String>> = Mutex::new(VecDeque::new());
        let mut recovered_denial = false;
        let ran = loop {
            let now = leave();
            in_auto.store(now == Leave::All && !read_only, Ordering::SeqCst);
            let into_auto = async {
                if read_only || now == Leave::All { std::future::pending().await } else { stays_in_auto(&leave).await }
            };
            tokio::pin!(into_auto);
            let told = if now == Leave::All { in_auto_mode(&prompt) } else { prompt.clone() };
            let req = self.policy.request(dir, spec.id, told, read_only, now);
            let (tx, rx) = mpsc::unbounded_channel();
            let steering = steerable.then_some(Steering { rx, prepare: &prepare });
            let mut on_event = |e: &Event| match e {
                Event::Tool(summary) => {
                    tools.push(summary.clone());
                    if let Some(records) = &self.records {
                        records.note_activity(id, tools_before + tools.len(), summary);
                    }
                    step(WorkerStep::Tool(summary.clone()));
                }
                Event::ToolResult { ok, text, .. } => step(WorkerStep::Result { ok: *ok, text: text.clone() }),
                Event::Text(text) if !text.trim().is_empty() => step(WorkerStep::Said(text.clone())),
                Event::Thinking(text) if !text.trim().is_empty() => step(WorkerStep::Thought(text.clone())),
                Event::Steered(text) => {
                    let mut waiting = lock(&unsteered);
                    if let Some(at) = waiting.iter().position(|t| t == text) {
                        waiting.remove(at);
                    }
                    drop(waiting);
                    step(WorkerStep::Note("it has your message".into()));
                }
                Event::Plan(plan) => lock(&self.runtime).note_plan(spec.provider, plan.clone()),
                _ => {}
            };
            let turn = backend::run_turn_steered(&*backend, &req, self.idle_timeout, &mut on_event, &*approver, steering);
            let leg = match &self.pilot {
                None => tokio::select! {
                    ended = turn => Leg::Ended(ended),
                    () = &mut into_auto => Leg::IntoAuto,
                },
                Some(pilot) => {
                    tokio::pin!(turn);
                    let mut held: Vec<String> = Vec::new();
                    let mut last_said = Instant::now();
                    let look = || {
                        let (inbox, worker) = (pilot.clone(), id.to_string());
                        async move { Self::off_thread(move || inbox.take(&worker)).await.unwrap_or_default() }
                    };
                    loop {
                        tokio::select! {
                            result = &mut turn => {
                                let asked = self.steer(look().await, &repo, spec, &answers, &step, &mut held);
                                let mut left: Vec<String> = lock(&unsteered).drain(..).collect();
                                left.append(&mut held);
                                break match asked {
                                    Some(Leg::Restart(_)) => Leg::Restart((!left.is_empty()).then(|| left.join("\n\n"))),
                                    Some(_) => Leg::Ended(result),
                                    None if left.is_empty() => Leg::Ended(result),
                                    None if result.is_ok() => Leg::Continue(left.join("\n\n")),
                                    None => {
                                        step(WorkerStep::Note("it ended before it could read your message".into()));
                                        Leg::Ended(result)
                                    }
                                };
                            }
                            () = &mut into_auto => {
                                let mut left: Vec<String> = lock(&unsteered).drain(..).collect();
                                left.append(&mut held);
                                break if left.is_empty() { Leg::IntoAuto } else { Leg::Restart(Some(left.join("\n\n"))) };
                            }
                            () = tokio::time::sleep(LOOK_EVERY) => {
                                let before = held.len();
                                let asked = self.steer(look().await, &repo, spec, &answers, &step, &mut held);
                                if held.len() > before {
                                    last_said = Instant::now();
                                }
                                match asked {
                                    Some(Leg::Stop) => break Leg::Stop,
                                    Some(_) => {
                                        let mut left: Vec<String> = lock(&unsteered).drain(..).collect();
                                        left.append(&mut held);
                                        break Leg::Restart((!left.is_empty()).then(|| left.join("\n\n")));
                                    }
                                    None if steerable => {
                                        for text in held.drain(..) {
                                            lock(&unsteered).push_back(text.clone());
                                            let _ = tx.send(text);
                                        }
                                    }
                                    None if !held.is_empty() && last_said.elapsed() >= self.pilot_quiet => break Leg::Restart(Some(held.join("\n\n"))),
                                    None => {}
                                }
                            }
                        }
                    }
                }
            };
            if matches!(leg, Leg::Stop | Leg::Restart(_) | Leg::IntoAuto) {
                commands_ended().await;
            }
            if let (Leg::Restart(_) | Leg::Continue(_) | Leg::IntoAuto, Some(pilot)) = (&leg, &self.pilot) {
                pilot.clear_question(id);
            }
            match leg {
                Leg::Ended(Err(err)) if err.kind == kael_backend::ErrorKind::ToolDenied && !recovered_denial => {
                    recovered_denial = true;
                    step(WorkerStep::Note("a tool call was denied and the CLI stopped without answering; asking it to finish without that call".into()));
                    let recap = tool_denied_recovery_prompt(&brief_prompt, &lock(&history), &refused.list());
                    prompt = self.policy.outgoing(&recap, spec.provider, spec.id, (self.now)());
                }
                Leg::Ended(result) => break Ran::Turn(Box::new(result)),
                Leg::Stop => {
                    step(WorkerStep::Note("you stopped it".into()));
                    break Ran::Stopped;
                }
                Leg::Restart(message) => {
                    step(WorkerStep::Note(if message.is_some() { "stopped to restart with your message".into() } else { "you restarted it".into() }));
                    let recap = restart_prompt(&brief_prompt, &lock(&history), message.as_deref());
                    prompt = self.policy.outgoing(&recap, spec.provider, spec.id, (self.now)());
                }
                Leg::IntoAuto => {
                    step(WorkerStep::Note("auto mode is on now: started again from the work so far".into()));
                    let recap = into_auto_prompt(&brief_prompt, &lock(&history));
                    prompt = self.policy.outgoing(&recap, spec.provider, spec.id, (self.now)());
                }
                Leg::Continue(message) => {
                    step(WorkerStep::Note("it had finished, so it goes on with your message".into()));
                    let recap = continue_prompt(&brief_prompt, &lock(&history), &message);
                    prompt = self.policy.outgoing(&recap, spec.provider, spec.id, (self.now)());
                }
            }
        };
        let steps = std::mem::take(&mut *lock(&history));
        RunEnd { ran, tools, steps }
    }

    /// What the person sent the worker since the last look, acted on: answers handed to the
    /// question that waits, messages screened and added to `held` (the run loop passes them
    /// into a steerable run, or restarts with them), and a stop or a restart returned. A stop
    /// wins over a restart sent with it. A message that is held back is a note and not the
    /// person's word, which a worker that starts over is told again.
    pub(super) fn steer(
        &self,
        sent: Vec<PilotMessage>,
        repo: &Path,
        spec: &'static ModelSpec,
        answers: &Answers,
        step: &dyn Fn(WorkerStep),
        held: &mut Vec<String>,
    ) -> Option<Leg> {
        let mut end = None;
        for message in sent {
            match message {
                PilotMessage::Answer { question, allow } => {
                    answers.give(question, allow);
                }
                PilotMessage::Say(text) => {
                    let screen = self.policy.screen(repo, &text, &text);
                    let why = match kept_from_worker(spec.provider, &text) {
                        Some(why) => why,
                        None if screen.permitted.contains(&spec.provider) => {
                            step(WorkerStep::You(text.clone()));
                            held.push(text);
                            continue;
                        }
                        None if screen.refusal.is_empty() => format!("{} may not have it", spec.provider),
                        None => screen.refusal,
                    };
                    step(WorkerStep::Note(format!("not sent ({why}): {text}")));
                }
                PilotMessage::Stop => end = Some(Leg::Stop),
                PilotMessage::Restart => {
                    if end.is_none() {
                        end = Some(Leg::Restart(None));
                    }
                }
            }
        }
        end
    }

    pub(super) fn log_attempt(&self, a: &AttemptLog) {
        let Some(path) = &self.log_path else { return };
        let planner = lock(&self.planner).clone();
        self.log.append(path, &planner, &self.worktrees.repo(), a);
    }

    /// One attempt: pick and claim, create the worktree, run. `Err` is the failure to react
    /// to. If the future is dropped on the way (the planner cancelled the call) the
    /// [`Reservation`] removes the placeholder, its record and any worktree already made.
    pub(super) async fn attempt(
        &self,
        req: &DelegateRequest,
        signals: &BriefSignals,
        jev: &Value,
        excluded: &HashSet<(ProviderId, String)>,
        this: Try<'_>,
    ) -> Result<Finished, AttemptOutcome> {
        if !req.read_only && !req.messaging && !req.files.is_empty() {
            if let Some((other_id, file)) = self.overlapping_live_worker(&req.files) {
                return Err(AttemptOutcome::Stop(format!(
                    "worker {other_id} is already editing `{file}`; wait for it to finish or pass messaging: true so both can coordinate"
                )));
            }
        }
        let id = self.next_id();
        let spec = self
            .reserve(signals, excluded, req.brief.len(), &id, this.attempt - 1, this.part)
            .map_err(|e| AttemptOutcome::Stop(e.to_string()))?;
        self.update(&id, |w| (w.brief_words, w.hinted) = (req.brief.split_whitespace().count(), req.files.clone())).await;
        self.step_given(req.step.as_deref(), &id).await;
        let reservation = Reservation::new(self, &id);
        let out = self.run_attempt(req, signals, jev, excluded, spec, id, &reservation, this).await;
        reservation.disarm();
        out
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) async fn run_attempt(
        &self,
        req: &DelegateRequest,
        signals: &BriefSignals,
        jev: &Value,
        excluded: &HashSet<(ProviderId, String)>,
        spec: &'static ModelSpec,
        id: String,
        reservation: &Reservation<'_>,
        Try { attempt, part, skips }: Try<'_>,
    ) -> Result<Finished, AttemptOutcome> {
        let in_place = req.read_only && plan_mode_enforced(spec.provider);
        let (path, dependency_note) = if in_place {
            (self.worktrees.repo(), None)
        } else {
            let made = self.blocking({
                let (id, slot) = (id.clone(), reservation.slot());
                move |w| create_unless_cancelled(w, &slot, |w| w.create(&id))
            });
            match made.await {
                Ok(created) => (created.path, created.dependency_note),
                Err(e) => {
                    self.take(&id).await;
                    return Err(AttemptOutcome::Stop(format!("could not create a worktree: {e:#}")));
                }
            }
        };
        if !in_place {
            self.update(&id, |w| w.path = Some(path.clone())).await;
        }
        let _asked = self.ask_about(req, &id);
        let started = Instant::now();
        let started_ms = (self.now)();
        let messaging = req.messaging && self.can_message(spec.provider);
        let base = worker_prompt_with(&req.brief, &req.files, req.read_only, messaging);
        let base = dependency_note.map_or(base.clone(), |note| format!("{note}\n\n{base}"));
        let prompt = self.policy.outgoing(&base, spec.provider, spec.id, (self.now)());
        let RunEnd { ran, tools, steps } = self.run_worker(Run { id: &id, spec, dir: &path, prompt, read_only: req.read_only, effort: req.effort, messaging, tools_before: 0, part: Some((&part.title, skips)) }).await;
        let finish_pilot = || {
            if let Some(pilot) = &self.pilot {
                pilot.finish(&id);
            }
        };
        let stopped_error = || {
            format!(
                "the person stopped worker {id} ({} {}) from Kael; nothing of its work was kept. Ask them what they want before delegating this again.",
                spec.provider, spec.id
            )
        };
        let result = match ran {
            Ran::Turn(result) => *result,
            Ran::Stopped => {
                finish_pilot();
                if in_place {
                    self.take(&id).await;
                } else {
                    let _ = self.forget(&id).await;
                }
                return Err(AttemptOutcome::Stop(stopped_error()));
            }
        };
        let wall_ms = started.elapsed().as_millis() as u64;
        let task = worker_task(signals);
        let log = |result: &Result<TurnOutcome, TurnError>, files: &[String], landing: Option<&'static str>| {
            self.log_attempt(&AttemptLog { spec, id: &id, part: &part.title, task, attempt, read_only: req.read_only, jev, result, wall_ms, started_ms, files, tools: &tools, landing, in_place, conversation: self.conversation.as_deref() })
        };
        let cut_short = match &result {
            Err(err) if req.read_only || !matches!(err.kind, kael_backend::ErrorKind::ToolDenied | kael_backend::ErrorKind::Empty) => false,
            Err(err) => !skips.is_empty() || (err.kind == kael_backend::ErrorKind::ToolDenied && self.in_auto()),
            Ok(_) => false,
        };
        if cut_short {
            let read = self.blocking({
                let path = path.clone();
                move |w| w.diff(&path)
            });
            let patch = match read.await {
                Ok(patch) => patch,
                Err(e) => {
                    self.save_report(&id, NO_REPORT).await;
                    self.update(&id, |w| w.running = false).await;
                    finish_pilot();
                    log(&result, &[], None);
                    return Err(AttemptOutcome::Stop(format!(
                        "worker {id} ended without a report after something auto mode left out, and its changes could not be read: {e:#}. \
                         They are kept in {}: try show_diff {id} later, then merge or discard it.",
                        path.display()
                    )));
                }
            };
            let stats: Vec<FileStat> = split_patch(&patch).iter().map(FileDiff::stat).collect();
            if !stats.is_empty() {
                let files: Vec<String> = stats.iter().map(|s| s.path.clone()).collect();
                let verdict = Verdict::Review(ReviewReason::NoReport);
                self.save_report(&id, NO_REPORT).await;
                self.update(&id, |w| w.running = false).await;
                finish_pilot();
                log(&result, &files, Some(verdict.tag()));
                let grilled = self.not_grilled(req, &id, &part.title).await;
                let result = DelegateResult { worker_id: id, provider: Some(spec.provider), model: Some(spec.id.to_string()), summary: NO_REPORT.into(), stats, ok: true, error: None, grilled, ..DelegateResult::failed(String::new(), vec![]) };
                return Ok(Finished::Pending(Box::new(Pending { result, patch, verdict })));
            }
        }
        let out = match result {
            Err(err) => {
                finish_pilot();
                log(&Err(err.clone()), &[], None);
                if in_place {
                    self.take(&id).await;
                } else {
                    let _ = self.forget(&id).await;
                }
                return Err(AttemptOutcome::Failed(AttemptFailure { id, spec, err }));
            }
            Ok(out) => out,
        };
        let full_report = out.text.trim();
        self.save_report(&id, full_report).await;
        let summary = truncate_report(full_report, MAX_SUMMARY_CHARS, &id);
        let done = |landing: Landing, stats: Vec<FileStat>| DelegateResult {
            worker_id: id.clone(),
            provider: Some(spec.provider),
            model: Some(spec.id.to_string()),
            summary: summary.clone(),
            stats,
            diff: String::new(),
            shown: vec![],
            ok: true,
            error: None,
            retries: vec![],
            took_over: None,
            grilled: None,
            skipped: vec![],
            landing,
        };
        if in_place {
            finish_pilot();
            self.take(&id).await;
            let landing = Landing::Report { discarded: vec![] };
            log(&Ok(out), &[], Some(landing.tag()));
            return Ok(Finished::done(done(landing, vec![])));
        }
        let read = self.blocking({
            let path = path.clone();
            move |w| w.diff(&path)
        });
        let diff = match read.await {
            Ok(diff) => diff,
            Err(e) => {
                finish_pilot();
                log(&Ok(out), &[], None);
                let _ = self.forget(&id).await;
                return Err(AttemptOutcome::Stop(format!("worker {id} finished but its changes could not be read: {e:#}")));
            }
        };
        let parts = split_patch(&diff);
        let stats: Vec<FileStat> = parts.iter().map(FileDiff::stat).collect();
        let files: Vec<String> = stats.iter().map(|s| s.path.clone()).collect();
        if req.read_only || parts.is_empty() {
            finish_pilot();
            let _ = self.forget(&id).await;
            let landing = if req.read_only { Landing::Report { discarded: files.clone() } } else { Landing::NoChanges };
            log(&Ok(out), &files, Some(landing.tag()));
            return Ok(Finished::done(done(landing, vec![])));
        }
        let mut built = Built { id: id.clone(), spec, path: path.clone(), part: part.title.clone(), prompt: base, messaging, steps, tools: tools.clone(), summary: summary.clone(), patch: diff, skips: skips.clone() };
        let ended = match req.grill {
            GrillMode::Off => match self.verify(&id, &path, req.review, tools.len(), reservation.slot()).await {
                Verified::Verdict(Verdict::Passed { command }) => match self.slop_block(&self.worktrees.repo(), &built.patch, &slop_scope(req)) {
                    Some(reason) => Grilled::Verdict { verdict: Verdict::Review(reason), report: None },
                    None => Grilled::Verdict { verdict: Verdict::Passed { command }, report: None },
                },
                Verified::Verdict(verdict) => Grilled::Verdict { verdict, report: None },
                Verified::Stopped => Grilled::Stopped,
            },
            _ => {
                self.update(&id, |w| w.grilling = true).await;
                self.grill(req, signals, excluded, &mut built, reservation.slot()).await
            }
        };
        let Built { patch, summary, .. } = built;
        let stats: Vec<FileStat> = split_patch(&patch).iter().map(FileDiff::stat).collect();
        let files: Vec<String> = stats.iter().map(|s| s.path.clone()).collect();
        let (verdict, report) = match ended {
            Grilled::Verdict { verdict, report } => (verdict, report),
            Grilled::Stopped => {
                finish_pilot();
                let _ = self.forget(&id).await;
                return Err(AttemptOutcome::Stop(stopped_error()));
            }
            Grilled::Dropped(why) => {
                finish_pilot();
                let _ = self.forget(&id).await;
                log(&Ok(out), &files, Some("dropped"));
                self.step_ended(&id, StepEnd::Open).await;
                return Err(AttemptOutcome::Stop(why));
            }
            Grilled::NothingLeft(report) => {
                finish_pilot();
                let _ = self.forget(&id).await;
                log(&Ok(out), &[], Some(Landing::NoChanges.tag()));
                return Ok(Finished::done(DelegateResult { summary, grilled: report, ..done(Landing::NoChanges, vec![]) }));
            }
        };
        let slop_warned = matches!(verdict, Verdict::Review(ReviewReason::SlopCheck(_)));
        self.update(&id, |w| {
            (w.running, w.grilling, w.slop_warned) = (false, false, slop_warned);
            (w.brief_words, w.hinted) = (req.brief.split_whitespace().count(), req.files.clone());
        })
        .await;
        finish_pilot();
        log(&Ok(out), &files, Some(verdict.tag()));
        Ok(Finished::Pending(Box::new(Pending { result: DelegateResult { summary, grilled: report, ..done(Landing::NoChanges, stats) }, patch, verdict })))
    }

    /// Resolves when `hear`, given what the person sent worker `id`, says that they stopped it;
    /// never resolves when there is no pilot. What was sent is taken and heard in one go, since a
    /// look given up halfway would lose what it took.
    pub(super) async fn wait_for_pilot_stop(&self, id: &str, hear: Hear<'_>) {
        let Some(pilot) = self.pilot.clone() else {
            return std::future::pending().await;
        };
        loop {
            if hear(pilot.take(id)) {
                return;
            }
            tokio::time::sleep(LOOK_EVERY).await;
        }
    }

    /// Whether a finished editing worker's work may merge on its own: the project's tests,
    /// run in its worktree, must pass. Touches nothing outside the worktree. Serialized
    /// through [`Delegator::verify_gate`] so parallel workers do not overlap heavy test suites,
    /// and stoppable from Kael while waiting or running.
    pub(super) async fn verify(&self, id: &str, worktree: &Path, review: bool, tools: usize, slot: Arc<Mutex<CreateSlot>>) -> Verified {
        if review {
            return Verified::Verdict(Verdict::Review(ReviewReason::Asked));
        }
        if !self.auto_merge {
            return Verified::Verdict(Verdict::Review(ReviewReason::Off));
        }
        self.test(id, worktree, tools, slot, &|sent| sent.contains(&PilotMessage::Stop)).await
    }

    /// Run the project's tests in `worktree`, as [`Delegator::verify`] says; `hear` gets what
    /// the person sends the worker meanwhile and says whether they stopped it.
    pub(super) async fn test(&self, id: &str, worktree: &Path, tools: usize, slot: Arc<Mutex<CreateSlot>>, hear: Hear<'_>) -> Verified {
        let (checks, dir) = (self.checks.clone(), worktree.to_path_buf());
        let command = match Self::off_thread(move || checks.test_command(&dir)).await {
            Ok(Some(command)) => command,
            Ok(None) => return Verified::Verdict(Verdict::Review(ReviewReason::NoTestCommand)),
            Err(e) => return Verified::Verdict(Verdict::Review(ReviewReason::TestsNotRun { command: "the tests".into(), error: format!("{e:#}") })),
        };
        let note = |activity: &str, step: String| {
            if let Some(records) = &self.records {
                records.note_activity(id, tools, activity);
                records.note_step(id, &WorkerStep::Note(step).capped());
            }
        };
        let _permit = match self.verify_gate.try_acquire() {
            Ok(permit) => permit,
            Err(_) => {
                note(&format!("waiting to run {command}"), format!("waiting to run tests: {command}"));
                let acquired = self.verify_gate.acquire();
                tokio::select! {
                    permit = acquired => match permit {
                        Ok(permit) => permit,
                        Err(_) => return Verified::Verdict(Verdict::Review(ReviewReason::TestsNotRun { command, error: "verification gate closed".into() })),
                    },
                    () = self.wait_for_pilot_stop(id, hear) => {
                        if let Some(records) = &self.records {
                            records.note_step(id, &WorkerStep::Note("you stopped it".into()));
                        }
                        return Verified::Stopped;
                    }
                }
            }
        };
        note(&format!("running {command}"), format!("running tests: {command}"));
        let stopped = Arc::new(AtomicBool::new(false));
        let (checks, dir, cmd, stopped_flag) = (self.checks.clone(), worktree.to_path_buf(), command.clone(), stopped.clone());
        let ran = Self::off_thread(move || checks.run(&dir, &cmd, &|| lock(&slot).cancelled || stopped_flag.load(Ordering::SeqCst)));
        let result = if self.pilot.is_some() {
            tokio::pin!(ran);
            let stop = self.wait_for_pilot_stop(id, hear);
            tokio::pin!(stop);
            let mut stop_seen = false;
            loop {
                tokio::select! {
                    res = &mut ran => break res,
                    () = &mut stop, if !stop_seen => {
                        stop_seen = true;
                        stopped.store(true, Ordering::SeqCst);
                    }
                }
            }
        } else {
            ran.await
        };
        if stopped.load(Ordering::SeqCst) {
            if let Some(records) = &self.records {
                records.note_step(id, &WorkerStep::Note("you stopped it".into()));
            }
            return Verified::Stopped;
        }
        let run = match result {
            Ok(run) => run,
            Err(e) => return Verified::Verdict(Verdict::Review(ReviewReason::TestsNotRun { command, error: format!("{e:#}") })),
        };
        Verified::Verdict(Verdict::Review(match run {
            CheckRun::Passed => return Verified::Verdict(Verdict::Passed { command }),
            CheckRun::Failed { output } => ReviewReason::TestsFailed { command, output },
            CheckRun::TimedOut { after } => ReviewReason::TestsTimedOut { command, after },
            CheckRun::Stopped => ReviewReason::TestsNotRun { command, error: "the delegation was cancelled".into() },
            CheckRun::CouldNotStart { error } => ReviewReason::TestsNotRun { command, error },
        }))
    }
}

/// The brief's size and named files, which the slop scan holds the diff to.
pub(super) fn slop_scope(req: &DelegateRequest) -> DiffScope {
    DiffScope::new(&req.brief, &req.files)
}

/// Gets what the person sent a worker and says whether they stopped it.
pub(super) type Hear<'a> = &'a (dyn Fn(Vec<PilotMessage>) -> bool + Sync);

/// Outcome of running a finished editing worker's tests.
pub(super) enum Verified {
    Verdict(Verdict),
    /// The person stopped the worker from Kael while it was waiting for or running its tests.
    Stopped,
}
