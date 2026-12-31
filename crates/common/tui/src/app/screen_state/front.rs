//! What each message from the session and a paste does to the screen state.

use super::*;

impl App {
    /// A message from the session.
    pub fn on_front(&mut self, msg: FrontMsg) -> Vec<Action> {
        match msg {
            FrontMsg::Print(text) => return vec![Action::Print(text)],
            FrontMsg::Collapsible { summary, body, collapsed } => return vec![Action::PrintCollapsible { summary, body, collapsed }],
            FrontMsg::Sheet(text) => return self.open_sheet(text),
            FrontMsg::Pick { picker, text } => return self.open_picker(*picker, text),
            FrontMsg::TurnStarted => {
                self.live_answer = None;
                self.turn_started_ms = Some(kael_shared::infrastructure::jsonl_log::now_ms());
                self.run_rows.clear();
                self.sub_agents.clear();
                self.stop_menu = None;
                self.ending = false;
                self.stopping = false;
                self.working = Some(Working { label: "thinking".into(), activity: None, started: Instant::now() });
                return self.next_part_started();
            }
            FrontMsg::TurnEnded => {
                self.live_answer = None;
                self.run_rows.clear();
                self.sub_agents.clear();
                self.ending = self.working.take().is_some();
                self.stopping = false;
                self.stop_menu = None;
                self.approval = None;
                self.elicitation = None;
                self.asking = None;
            }
            FrontMsg::Label(label) => {
                if let Some(w) = self.working.as_mut() {
                    w.label = label;
                    w.activity = None;
                }
            }
            FrontMsg::Run(rows) => self.run_rows = rows,
            FrontMsg::SubAgent(chip) => {
                match self.sub_agents.iter_mut().find(|c| c.agent_id == chip.agent_id) {
                    Some(existing) => *existing = chip,
                    None => self.sub_agents.push(chip),
                }
            }
            FrontMsg::BackgroundGroup { pgid, command } => {
                if !self.background_pgids.iter().any(|b| b.pgid == pgid) {
                    self.background_pgids.push(BackgroundProc { pgid, command, since: Instant::now() });
                }
            }
            FrontMsg::SkippedCount(n) => self.skipped_count = n,
            FrontMsg::Activity(text) => {
                if let Some(w) = self.working.as_mut() {
                    w.activity = Some(text);
                }
            }
            FrontMsg::Approval(ask) => {
                self.question_came();
                self.approval = Some(Approval::new(*ask, Instant::now()));
            }
            FrontMsg::ApprovalGone => self.approval = None,
            FrontMsg::Elicitation { request, reply } => {
                self.question_came();
                self.elicitation = Some(Elicitation::new(request, reply, Instant::now()));
            }
            FrontMsg::ElicitationGone => self.elicitation = None,
            FrontMsg::Questions { request, reply } => {
                self.question_came();
                self.asking = Some(Asking::new(request, reply, Instant::now()));
            }
            FrontMsg::QuestionsGone => self.asking = None,
            FrontMsg::Confirm { question, reply } => {
                self.sheet = None;
                self.confirm = Some(Confirm { question, reply: Some(reply), selected: 1, shown_at: Instant::now() });
            }
            FrontMsg::Suspend { ack } => {
                self.suspended = true;
                return vec![Action::Suspend(ack)];
            }
            FrontMsg::Resume => {
                self.suspended = false;
                return vec![Action::Resume];
            }
            FrontMsg::ClearScreen => {
                self.live_answer = None;
                self.run_rows.clear();
                self.sheet = None;
                return vec![Action::ClearScreen];
            }
            FrontMsg::Bell => return vec![Action::Bell],
            FrontMsg::AnswerDelta(text) => match self.live_answer.as_mut() {
                Some(live) => live.push_str(&text),
                None => self.live_answer = Some(text),
            },
            FrontMsg::AnswerReset => {
                if self.live_answer.take().is_some_and(|t| !t.trim().is_empty()) {
                    self.preview_dropped = Some(Instant::now());
                }
            }
            FrontMsg::View(view) => self.open_view(view),
            FrontMsg::Steered(text) => {
                if let Some(at) = self.queue.iter().position(|q| *q == text) {
                    self.queue.remove(at);
                }
            }
            FrontMsg::Submit(line) if self.working.is_some() => return self.handed_over(line),
            FrontMsg::Submit(line) => return vec![Action::Submit(line)],
            FrontMsg::PlanBegins(plan) => self.plan_panel.begins(*plan),
            FrontMsg::Plan(plan) => {
                self.plan_panel.is_now(*plan);
                if self.plan_auto && self.working.is_none() && !self.plan_panel.has_unfinished() {
                    self.clear_plan_auto();
                }
            }
            FrontMsg::SessionTitle(title) => return vec![Action::SetTitle(title)],
        }
        Vec::new()
    }

    /// Pasted text goes into the box as one piece (line breaks kept).
    pub fn on_paste(&mut self, text: &str) {
        if let Some((view, _)) = self.view.as_mut() {
            view.0.paste(text);
        } else if let Some(list) = self.agent_view.as_mut().filter(|v| v.finding && self.worker_view.is_none() && self.editor.is_empty()) {
            list.find.push_str(&text.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase());
            let rows = list.listed(&self.workers);
            list.found(&rows);
        } else if self.command_over_card || (text.starts_with('/') && self.box_over_card()) {
            self.editor.insert_str(text);
            self.edited();
        } else if let Some(e) = self.elicitation.as_mut() {
            if e.editing() { e.editor.insert_str(text); }
        } else if let Some(a) = self.asking.as_mut() {
            if a.typing { a.editor.insert_str(text); }
        } else if let Some(typing) = self.plan_panel.typing_mut().filter(|_| self.approval.is_none() && self.confirm.is_none()) {
            typing.editor.insert_str(&text.split_whitespace().collect::<Vec<_>>().join(" "));
        } else if self.approval.is_none() && self.confirm.is_none() {
            self.number_into_box();
            self.editor.insert_str(text);
            self.edited();
        }
    }
}
