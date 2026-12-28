//! Running one turn for the REPL: sending a message, keeping it in the session's log, and
//! what follows it (the summary, the bell, the changed files).

use crate::render::Notice;
use kael_approval::domain::auto_skip::Skipped;
use kael_orchestration::application::ports::GrillDesk;
use kael_orchestration::domain::grilling::GrillMode;
use kael_orchestration::domain::open_tasks::{Collects, OpenTasks, OpenWork, COLLECT_PROMPT, CUT_OFF};
use kael_turn::application::engine::OpenWorkReader;
use kael_orchestration::domain::worker_part::WorkerState;
use kael_orchestration::infrastructure::grill_desk_file::DeskFiles;
use kael_orchestration::infrastructure::worker_tasks_file;
use kael_session::domain::turn_record::CALL_BACK_LABEL;
use crate::repl::session_cmds::COMPACT_NOTE;
use std::time::{Duration, Instant};

use crate::render as uifmt;
use crate::repl::session::turn_race::{run_turn, Interrupt, TurnEnd};
use crate::repl::session::{Flow, Io, Repl};
use crate::views::status_facts as views;
use kael_turn::application::turn_report::TurnReport;
use kael_session::domain::turn_status::TurnStatus;

impl Repl {
    /// A message from the person: sent with the notes waiting for it, attachments said.
    pub async fn prompt(&mut self, text: &str, io: &mut Io<'_>) -> Flow {
        if self.hands_over(text) || !self.catch_up(io).await {
            return Flow::Continue;
        }
        if let Some(flow) = self.auto_compact_first(io).await {
            return flow;
        }
        let typed = self.take_attachments(text);
        self.read_asks(&typed);
        self.engine.name_from_first_message(&typed);
        let sent = self.with_carry(&typed);
        let before = self.engine.pin().clone();
        let routed = self.apply_team_route(&typed);
        let flow = self.run_recorded(&sent, text, io).await;
        if routed {
            self.engine.set_pin(before);
        }
        match self.console.front() {
            Some(_) => self.naming_due = self.engine.wants_session_name(),
            None => self.name_session().await,
        }
        flow
    }

    /// Name the session with a model once it has an answer (see
    /// [`kael_turn::application::engine::Engine::name_session`]). In the terminal a copy does it, so
    /// the session is free at once.
    /// A failure is in the turn log and is tried again after the next turn.
    pub async fn name_session(&mut self) {
        if !self.engine.wants_session_name() {
            return;
        }
        self.engine.name_session().await;
    }

    /// Whether the session should be named now ([`Repl::name_session`] on a copy); asked once a turn.
    pub fn take_naming_due(&mut self) -> bool {
        std::mem::take(&mut self.naming_due)
    }

    /// Whether the person asked for a new name since this was last asked.
    pub fn take_rename_asked(&mut self) -> bool {
        std::mem::take(&mut self.rename_asked)
    }

    /// Run `sent` as a turn and keep it in the session's log under `label`. The waiting
    /// notes are dropped once a model was started (they went with it).
    pub async fn run_recorded(&mut self, sent: &str, label: &str, io: &mut Io<'_>) -> Flow {
        if !self.catch_up(io).await {
            return Flow::Continue;
        }
        self.mark_turn_started(label);
        self.tell_open_work();
        self.tell_project_servers();
        self.plan_before = views::turns::plan_readings(&self.engine.runtime);
        let started = Instant::now();
        let end = run_turn(&mut self.engine, &self.console, sent, io.interrupt).await;
        self.engine.set_open_work(None);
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

    /// The turn that collects the results of workers whose planner ended its turn meanwhile: it
    /// goes back to the planner of the `open` pieces. The notes waiting for the person's next message
    /// (a `!command`'s output) wait on; a fresh session (`/compact`, a reopened one) also has them
    /// here, for its planner knows nothing else of the request. `cut_off` when an
    /// earlier turn that collected them was cut short.
    pub async fn collect_workers(&mut self, open: &OpenTasks, io: &mut Io<'_>) -> Flow {
        let fresh = self.is_fresh();
        let ask = format!("{COLLECT_PROMPT}{}", if open.cut_off { CUT_OFF } else { "" });
        let prompt = if fresh { self.with_carry(&ask) } else { ask };
        let waiting = std::mem::take(&mut self.carry);
        self.engine.call_planner_back(&open.planner, &open.asked, self.grill_answered(&open.grill));
        let flow = self.run_recorded(&prompt, CALL_BACK_LABEL, io).await;
        self.engine.planner_called();
        let told = fresh && !self.is_fresh();
        self.carry.splice(0..0, waiting.into_iter().filter(|note| !(told && note.starts_with(COMPACT_NOTE))));
        flow
    }

    /// Whether no turn of this session was answered yet, so a model knows nothing of what came
    /// before it.
    pub(in crate::repl) fn is_fresh(&self) -> bool {
        !self.log.turns().iter().any(|t| t.status == TurnStatus::Answered)
    }

    /// Have the next turn's model told of [`open_work`], as it is when that model starts: one
    /// that takes the turn over knows what the planner before it handed out.
    pub(in crate::repl) fn tell_open_work(&mut self) {
        let conversation = self.engine.conversation_key();
        let (dir, calls_back) = (self.engine.dir().to_path_buf(), self.engine.calls_back());
        self.engine.set_open_work(conversation.map(|c| -> OpenWorkReader { std::sync::Arc::new(move || open_work(&c, &dir, calls_back)) }));
    }

    /// Read what a message asks of routing, for this turn and for the work workers still have from
    /// earlier ones: "back to auto" takes their asks back too, and the message that has their work
    /// merged keeps to them.
    pub(in crate::repl) fn read_asks(&mut self, typed: &str) {
        if self.engine.read_prompt_route(typed) {
            self.engine.lift(&self.work_asks());
        }
        if self.asks_to_collect(typed) {
            let grill = self.open_tasks().map(|open| self.grill_answered(&open.grill)).unwrap_or_default();
            self.engine.go_on_with(&self.work_asks(), grill);
        } else {
            self.engine.meanwhile(&self.work_asks());
        }
    }

    /// Whether a message asks for the finished work to be merged, as Kael says to, and there is some.
    fn asks_to_collect(&self, typed: &str) -> bool {
        let typed = typed.to_lowercase().split_whitespace().collect::<Vec<_>>().join(" ");
        let asks = typed.contains("collect the finished work") && !typed.contains("n't collect the") && !typed.contains("not collect the");
        asks && (self.open_workers().iter().any(|w| w.state == WorkerState::Done) || self.open_tasks().is_some_and(|open| open.ended > 0))
    }

    /// Whether open work is grilled, with the person's answer when it hung on that.
    fn grill_answered(&self, grill: &GrillMode) -> GrillMode {
        let GrillMode::Ask(key) = grill else { return grill.clone() };
        let place = kael_shared::infrastructure::jsonl_log::state_dir().zip(self.engine.conversation_key());
        match place.and_then(|(state, conversation)| DeskFiles::new(&state).decision(&conversation, key)) {
            Some(true) => GrillMode::On,
            Some(false) => GrillMode::Off,
            None => grill.clone(),
        }
    }

    fn open_tasks(&self) -> Option<OpenTasks> {
        worker_tasks_file::open_tasks(&kael_shared::infrastructure::jsonl_log::state_dir()?, &self.engine.conversation_key()?)
    }

    /// What earlier messages asked not to use for the work that workers still have, or have done
    /// and nobody merged, and that was not taken back.
    pub(super) fn work_asks(&self) -> Vec<String> {
        let place = kael_shared::infrastructure::jsonl_log::state_dir().zip(self.engine.conversation_key());
        place.map_or_else(Vec::new, |(state, conversation)| self.engine.still_asked(&worker_tasks_file::asked(&state, &conversation)))
    }

    /// `/model asks clear`: take those back too. Work that waited for that is collected at once.
    /// `false` when there were none.
    pub(super) fn clear_work_asks(&mut self) -> bool {
        let asked = self.work_asks();
        self.engine.lift(&asked);
        if let Some((state, conversation)) = kael_shared::infrastructure::jsonl_log::state_dir().zip(self.engine.conversation_key()) {
            worker_tasks_file::allow_again(&state, &conversation);
        }
        !asked.is_empty()
    }

    /// Whether the session's last turn ended in an answer.
    pub fn last_turn_answered(&self) -> bool {
        self.log.turns().last().is_some_and(|t| t.status == TurnStatus::Answered)
    }

    /// Whether the person stopped the session's last turn.
    pub fn last_turn_stopped(&self) -> bool {
        self.log.turns().last().is_some_and(|t| t.status == TurnStatus::Cancelled)
    }

    /// Add a finished turn to the session's log, one that was stopped with the answer as far as it
    /// had come.
    fn record(&mut self, prompt: &str, report: &TurnReport, elapsed: Duration) {
        let mut record = report.log_record(prompt, elapsed.as_millis() as u64, self.now());
        if report.status == TurnStatus::Cancelled && report.provider.is_some() {
            let written = self.engine.sessions.log().last().and_then(|saved| saved.stopped());
            record.answer = written.unwrap_or_default().to_string();
        }
        self.audit_turn(&record, &report.quality, &report.message, self.engine.last_trial_facts(), report.route.clone());
        self.log.push(record);
    }

    /// `/new`, `/clear`, `/resume`: nothing of the old conversation stays in this session.
    pub fn fresh_session(&mut self) {
        self.engine.new_session();
        self.leave_chat_mode();
        self.forget_log();
    }

    /// `/compact`: a fresh session that carries on the same conversation, workers included.
    pub(in crate::repl) fn continued_session(&mut self) {
        self.engine.continue_session();
        self.forget_log();
    }

    fn forget_log(&mut self) {
        self.last_summary = None;
        self.log.clear();
        self.carry.clear();
    }

    /// What follows a turn: the full "nothing can run" message when that was the outcome,
    /// else the summary line, the changed files and how to review them.
    pub fn finish(&mut self, report: &TurnReport, elapsed: Duration) {
        let style = self.console.err_style();
        if let Some((task, tried, why)) = self.console.take_no_route() {
            let rows = views::providers::avail_rows(&self.engine.runtime, self.now());
            self.console.err(&format!("{}\n", uifmt::no_route_message_for(&task, &tried, &why, &rows, style, !self.one_shot)));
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
        kael_approval::application::extension_hooks::runner::fire(self.engine.hooks(), kael_approval::application::extension_hooks::Event::TurnEnd, None, Some(outcome));
        if bell_after(if self.engine.collects_work() { BELL_AFTER } else { elapsed }, kael_shared::infrastructure::env_file::lookup("JEV_BELL").as_deref()) {
            self.console.bell();
        }
        let warning = report.changes.as_ref().and_then(|c| c.outside.warning());
        if let Some(w) = warning {
            self.console.err(&crate::console::terminal_ui::lines::quiet_notice(&w, self.console.err_style(), self.console.width()));
        }
        self.tell_skipped(report);
        self.last_summary = Some(facts);
    }

    /// What a one-shot turn sends for `prompt`, with what the person's words ask read. For a
    /// plugin's skill or command that is its text; `None`, and said why, where that can't be run.
    pub(in crate::repl) fn begin_shot(&mut self, prompt: &str) -> Option<String> {
        self.one_shot = true;
        let (sent, typed) = match self.of_a_plugin(prompt) {
            Some(Ok((sent, typed))) => {
                let text = self.take_attachments(&typed);
                let name = prompt.split_whitespace().next().unwrap_or_default();
                let again = (text != typed).then(|| self.of_a_plugin(&format!("{name} {text}"))).flatten();
                again.and_then(Result::ok).unwrap_or((sent, typed))
            }
            Some(Err(why)) => {
                self.console.err(&format!("{} {why}", Notice::Failed.paint(self.console.err_style())));
                return None;
            }
            None => {
                let prompt = self.take_attachments(prompt);
                (prompt.clone(), prompt)
            }
        };
        self.read_asks(&typed);
        self.engine.name_from_first_message(if sent == typed { &sent } else { prompt.trim() });
        self.tell_open_work();
        Some(sent)
    }

    /// `-p`: one turn; the answer alone on stdout (laid out for the terminal when stdout is
    /// one), everything else on stderr. The answer is what the model wrote after its last
    /// tool call ([`TurnReport::deliverable`]): what it said before, such as "I'll check the
    /// news first", narrates work nobody watched. The process exit code.
    pub async fn one_shot(&mut self, prompt: &str, interrupt: &mut dyn Interrupt) -> i32 {
        let Some(prompt) = self.begin_shot(prompt) else { return 1 };
        match run_turn(&mut self.engine, &self.console, &prompt, interrupt).await {
            TurnEnd::Aborted => 130,
            TurnEnd::Done(report, elapsed) => {
                if report.status == TurnStatus::Answered {
                    let text = uifmt::answer_text(report.deliverable().trim_end(), self.out_style(), self.console.width());
                    self.console.out(&text);
                }
                self.say_grillings();
                self.finish(&report, elapsed);
                self.name_saved_session().await;
                views::turns::exit_code(report.status)
            }
        }
    }

    /// Say on stderr what each grilling of a one-shot turn came to. In the terminal the front end
    /// does, as each one ends.
    pub(in crate::repl) fn say_grillings(&mut self) {
        let skipped = self.hear_workers();
        self.add_skipped(skipped);
    }

    /// Say what became of the grillings, and return the workers' calls that auto mode skipped.
    pub(in crate::repl) fn hear_workers(&mut self) -> Vec<Skipped> {
        let place = kael_shared::infrastructure::jsonl_log::state_dir().zip(self.engine.conversation_key());
        let Some((state, conversation)) = place else { return Vec::new() };
        for news in DeskFiles::new(&state).take_news(&conversation) {
            self.console.err(&format!("  {}", self.console.err_style().dim(&crate::render::clean(&news))));
        }
        kael_orchestration::infrastructure::grill_desk_file::take_skipped(&state, &conversation)
    }

    /// After a one-shot turn: name the session only when it is kept (`-c`), so a plain `-p`
    /// sends nothing more than its one turn.
    pub async fn name_saved_session(&mut self) {
        if self.engine.state_dir().is_some() {
            self.name_session().await;
        }
    }
}

/// The pieces that workers of `conversation` still have, or have done and that are not collected
/// yet; `None` when there are none.
fn open_work(conversation: &str, dir: &std::path::Path, calls_back: bool) -> Option<OpenWork> {
    let state = kael_shared::infrastructure::jsonl_log::state_dir()?;
    worker_tasks_file::note_cut_off(&state, conversation);
    let tasks = worker_tasks_file::open_tasks(&state, conversation)?;
    let open = kael_orchestration::infrastructure::worker_file::open_workers(&state, dir, conversation);
    let parts: Vec<(String, bool)> = open
        .iter()
        .filter(|w| w.state.live() || (tasks.ended > 0 && w.state == WorkerState::Done))
        .map(|w| (if w.part.title.is_empty() { w.model.clone() } else { w.part.title.clone() }, w.state.live()))
        .collect();
    (!parts.is_empty()).then(|| {
        let collects = if worker_tasks_file::given_up(&state, conversation, &tasks) {
            Collects::Nobody
        } else if calls_back {
            Collects::Here
        } else {
            Collects::InTheTerminal
        };
        OpenWork { parts, collects }
    })
}

#[cfg(test)]
#[test]
fn the_collecting_prompt_is_known_as_kaels_own() {
    assert!(COLLECT_PROMPT.starts_with(kael_session::domain::turn_record::CALL_BACK_MARK));
}

/// A turn at least this long rings the bell when it ends, so the person can look away. One that
/// collected workers' results always does: the job took the workers' time too.
const BELL_AFTER: Duration = Duration::from_secs(15);

/// Whether a turn that took `elapsed` rings the bell: long enough, and `JEV_BELL` is not off.
pub(super) fn bell_after(elapsed: Duration, setting: Option<&str>) -> bool {
    elapsed >= BELL_AFTER && !crate::tty::title::bell_off(setting)
}
