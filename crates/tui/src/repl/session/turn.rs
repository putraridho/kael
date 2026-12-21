//! Running one turn for the REPL: sending a message, keeping it in the session's log, and
//! what follows it (the summary, the bell, the changed files).

use crate::render::Notice;
use std::time::{Duration, Instant};

use crate::render as uifmt;
use crate::repl::session::turn_race::{run_turn, Interrupt, TurnEnd};
use crate::repl::session::{Flow, Io, Repl};
use crate::views::status_facts as views;
use jev_turn::application::turn_report::TurnReport;
use jev_session::domain::turn_status::TurnStatus;

impl Repl {
    /// A message from the person: sent with the notes waiting for it, attachments said.
    pub async fn prompt(&mut self, text: &str, io: &mut Io<'_>) -> Flow {
        if let Some(flow) = self.auto_compact_first(io).await {
            return flow;
        }
        if !self.catch_up(io).await {
            return Flow::Continue;
        }
        let typed = self.take_attachments(text);
        self.engine.read_prompt_route(&typed);
        self.engine.name_from_first_message(&typed);
        let sent = self.with_carry(&typed);
        let before = self.engine.pin().clone();
        let routed = self.apply_team_route(&typed);
        let flow = self.run_recorded(&sent, text, io).await;
        if routed {
            self.engine.set_pin(before);
        }
        self.name_session().await;
        flow
    }

    /// Name the session with a model once it has an answer (see
    /// [`jev_turn::application::engine::Engine::name_session`]); the front is told the new name.
    /// A failure is in the turn log and is tried again after the next turn.
    pub async fn name_session(&mut self) {
        if !self.engine.wants_session_name() {
            return;
        }
        if let jev_turn::application::engine::Naming::Named(name) = self.engine.name_session().await {
            if let Some(front) = self.console.front() {
                front.send(crate::console::front::FrontMsg::SessionTitle(name));
            }
        }
    }

    /// Run `sent` as a turn and keep it in the session's log under `label`. The waiting
    /// notes are dropped once a model was started (they went with it).
    pub async fn run_recorded(&mut self, sent: &str, label: &str, io: &mut Io<'_>) -> Flow {
        self.mark_turn_started(label);
        self.plan_before = views::turns::plan_readings(&self.engine.runtime);
        let started = Instant::now();
        let end = run_turn(&mut self.engine, &self.console, sent, io.interrupt).await;
        self.mark_turn_ended();
        match end {
            TurnEnd::Aborted => {
                self.audit_aborted(label, started.elapsed());
                Flow::Aborted
            }
            TurnEnd::Done(report, elapsed) => {
                if report.status == TurnStatus::Answered {
                    self.carry.clear();
                }
                self.record(label, &report, elapsed);
                self.finish(&report, elapsed);
                Flow::Continue
            }
        }
    }

    /// Add a finished turn to the session's log.
    fn record(&mut self, prompt: &str, report: &TurnReport, elapsed: Duration) {
        let record = report.log_record(prompt, elapsed.as_millis() as u64, self.now());
        self.audit_turn(&record, &report.quality, &report.message);
        self.log.push(record);
    }

    /// `/new`, `/clear`, `/resume`: nothing of the old conversation stays in this session.
    pub fn fresh_session(&mut self) {
        self.engine.new_session();
        self.last_summary = None;
        self.log.clear();
        self.carry.clear();
    }

    /// What follows a turn: the full "nothing can run" message when that was the outcome,
    /// else the summary line, the changed files and how to review them.
    pub fn finish(&mut self, report: &TurnReport, elapsed: Duration) {
        let style = self.console.err_style();
        if let Some((task, tried)) = self.console.take_no_route() {
            let rows = views::providers::avail_rows(&self.engine.runtime, self.now());
            self.console.err(&format!("{}\n", uifmt::no_route_message(&task, &tried, &rows, style)));
        }
        if report.attempts == 0 && report.status != TurnStatus::Cancelled {
            self.console.err("");
            return;
        }
        let mut facts = views::turns::summary_facts(report, elapsed.as_millis() as u64, &self.engine.runtime);
        facts.plan_added = views::turns::plan_added(report, &self.engine.runtime, &std::mem::take(&mut self.plan_before));
        let files = report.changes.as_ref().map(views::turns::file_changes).unwrap_or_default();
        self.console.turn_end(&facts, &files);
        let outcome = if report.status == TurnStatus::Answered { "answered" } else { "failed" };
        jev_approval::application::extension_hooks::runner::fire(self.engine.hooks(), jev_approval::application::extension_hooks::Event::TurnEnd, None, Some(outcome));
        if bell_after(elapsed, jev_shared::infrastructure::env_file::lookup("JEV_BELL").as_deref()) {
            self.console.bell();
        }
        let warning = report.changes.as_ref().and_then(|c| c.outside.warning());
        if let Some(w) = warning {
            self.console.err(&format!("  {} {}\n", Notice::NeedsYou.paint(self.console.err_style()), w));
        }
        self.last_summary = Some(facts);
    }

    /// `-p`: one turn; the answer alone on stdout (laid out for the terminal when stdout is
    /// one), everything else on stderr. The process exit code.
    pub async fn one_shot(&mut self, prompt: &str, interrupt: &mut dyn Interrupt) -> i32 {
        let prompt = self.take_attachments(prompt);
        self.engine.read_prompt_route(&prompt);
        self.engine.name_from_first_message(&prompt);
        match run_turn(&mut self.engine, &self.console, &prompt, interrupt).await {
            TurnEnd::Aborted => 130,
            TurnEnd::Done(report, elapsed) => {
                if report.status == TurnStatus::Answered {
                    let text = uifmt::answer_text(report.text.trim_end(), self.out_style(), self.console.width());
                    self.console.out(&text);
                }
                self.finish(&report, elapsed);
                self.name_saved_session().await;
                views::turns::exit_code(report.status)
            }
        }
    }

    /// After a one-shot turn: name the session only when it is kept (`-c`), so a plain `-p`
    /// sends nothing more than its one turn.
    pub async fn name_saved_session(&mut self) {
        if self.engine.state_dir().is_some() {
            self.name_session().await;
        }
    }
}

/// A turn at least this long rings the bell when it ends, so the person can look away.
const BELL_AFTER: Duration = Duration::from_secs(15);

/// Whether a turn that took `elapsed` rings the bell: long enough, and `JEV_BELL` is not off.
pub(super) fn bell_after(elapsed: Duration, setting: Option<&str>) -> bool {
    let off = setting.is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "off" | "0" | "false" | "no"));
    elapsed >= BELL_AFTER && !off
}
