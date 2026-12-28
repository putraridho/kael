use super::*;

impl Ui for Console {
    fn route(&mut self, line: &str) {
        let mut g = self.lock();
        let text = format!("  {}", g.cfg.err_style.dim(line));
        g.emit_err(&text);
    }

    fn route_facts(&mut self, facts: &RouteFacts) {
        let mut g = self.lock();
        if let Some(dir) = &g.steps_dir {
            kael_turn::infrastructure::inflight::routed(dir, &facts.provider);
        }
        g.route(facts);
    }

    fn event(&mut self, e: &Event) {
        let mut g = self.lock();
        if let (Event::Tool(summary), Some(dir)) = (e, &g.steps_dir) {
            let step = uifmt::relativize_paths(&uifmt::strip_ansi(summary), &g.cfg.project);
            kael_turn::infrastructure::inflight::doing(dir, &step);
        }
        if g.front.is_some() {
            g.front_event(e);
            return;
        }
        match e {
            Event::Tool(summary) => {
                let (style, width) = (g.cfg.err_style, g.width());
                let line = uifmt::tool_row(summary, &g.cfg.project, style, width);
                let activity = uifmt::relativize_paths(&uifmt::strip_ansi(summary), &g.cfg.project);
                g.set_activity(&activity);
                g.emit_err(&line);
            }
            Event::Hint(t) => {
                let (style, width) = (g.cfg.err_style, g.width());
                let text = hint_line(t, style, width);
                g.emit_err(&text);
            }
            Event::Thinking(t) if g.show_thinking => {
                let (style, width) = (g.cfg.err_style, g.width());
                let block = g.step(uifmt::thinking_block(t, style, width));
                g.fresh_turn = false;
                g.emit_err(&block);
            }
            Event::Text(t) if g.cfg.stream_answers => {
                let text = uifmt::answer_text(t, g.cfg.out_style, g.width());
                g.emit_out(&format!("{text}\n"));
            }
            Event::Steered(text) => {
                if let Some(at) = g.queued.iter().position(|q| q == text) {
                    g.queued.remove(at);
                }
                if let Some(at) = g.offered.iter().position(|o| o.trim() == text.trim()) {
                    g.offered.remove(at);
                }
                let line = steered_line(text, g.cfg.err_style);
                g.emit_err(&line);
            }
            Event::SubAgent(step) => {
                let (style, width) = (g.cfg.err_style, g.width());
                let line = uifmt::sub_agent_row(step, style, width);
                g.emit_err(&line);
            }
            _ => {}
        }
    }

    fn steering(&mut self) -> Option<tokio::sync::mpsc::UnboundedReceiver<String>> {
        let mut g = self.lock();
        if !(self.type_ahead || g.front.is_some()) {
            return None;
        }
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        g.steer = Some(tx);
        g.withdrawn.clear();
        g.offered.clear();
        Some(rx)
    }

    fn steer_wanted(&mut self) -> Option<SteerFilter> {
        let console = self.clone();
        Some(Box::new(move |text| {
            let mut g = console.lock();
            match g.withdrawn.iter().position(|w| w == text) {
                Some(at) => {
                    g.withdrawn.remove(at);
                    false
                }
                None => {
                    g.offered.push(text.to_string());
                    true
                }
            }
        }))
    }

    fn note(&mut self, line: &str) {
        let mut g = self.lock();
        let style = g.cfg.err_style;
        for l in line.lines().filter(|l| !l.trim().is_empty()) {
            let text = note_line(l, style);
            g.emit_err(&text);
        }
    }

    fn switch_cost(&mut self, line: &str) {
        let mut g = self.lock();
        let style = g.cfg.err_style;
        let clean = kael_shared::domain::text::one_line(line);
        if !clean.trim().is_empty() {
            let text = format!("  {}", style.dim(&format!("\u{b7} {clean}")));
            g.emit_err(&text);
        }
    }

    fn failover(&mut self, f: &Failover) {
        let mut g = self.lock();
        g.pending_text = None;
        g.discard_preview();
        g.flush_run();
        g.tools_waiting.clear();
        g.next_call = None;
        if f.will_retry {
            g.pending = Some(Pending {
                provider: f.provider.to_string(),
                model: f.model.to_string(),
                kind: f.kind.clone(),
                discarded: f.discarded,
            });
            return;
        }
        let style = g.cfg.err_style;
        let detail = format!("{} · {}: {}", f.provider, f.model, f.message.trim());
        let block = uifmt::error_block(f.kind, &detail, &uifmt::next_steps_for(f.kind, f.provider.as_str()), style);
        g.emit_err(&indented(&block));
    }

    fn moved(&mut self, text: &str) {
        let mut g = self.lock();
        g.keep_written();
        g.tools_waiting.clear();
        g.next_call = None;
        let line = format!("  {}", g.cfg.err_style.dim(&format!("→ {text}")));
        g.emit_err(&line);
    }

    fn no_route(&mut self, info: &NoRouteInfo, _text: &str) {
        let mut g = self.lock();
        match info {
            NoRouteInfo::Nothing { task, tried, why } => g.no_route_task = Some(((*task).to_string(), tried.iter().map(ToString::to_string).collect(), (*why).to_string())),
            NoRouteInfo::Refused { why } => {
                let steps = ["See your rules and the audit trail: `/privacy`".to_string(), "See when a failover may use a paid model: `/failover`".to_string()];
                let block = uifmt::problem_block("Your own rules left no model for this turn", &[one_sentence(why)], &steps, g.cfg.err_style);
                g.emit_err(&block);
            }
            NoRouteInfo::Pin { what } => {
                let steps = ["Let the router choose again: `/model auto`".to_string(), "See what can run now: `/providers`".to_string()];
                let block = uifmt::problem_block("Your /model pin can't run right now", &[one_sentence(what)], &steps, g.cfg.err_style);
                g.emit_err(&block);
            }
            NoRouteInfo::Asked { why } => {
                let steps = ["Say `back to auto`, or drop this session's asks: `/model asks clear`".to_string(), "See what can run now: `/providers`".to_string()];
                let block = uifmt::problem_block("What you ruled out leaves no model for this turn", &[one_sentence(why)], &steps, g.cfg.err_style);
                g.emit_err(&block);
            }
        }
    }

    /// With a front its panel shows the plan; without one the plan is printed once, when the
    /// turn is over.
    fn plan(&mut self, news: PlanNews<'_>) {
        let mut g = self.lock();
        let msg = match news {
            PlanNews::Begins(plan) => FrontMsg::PlanBegins(Box::new(plan.clone())),
            PlanNews::Is(plan) => {
                g.plan_to_print = Some(plan.clone()).filter(|p| !p.is_empty());
                FrontMsg::Plan(Box::new(plan.clone()))
            }
        };
        if let Some(front) = &g.front {
            front.send(msg);
            g.plan_to_print = None;
        }
    }

    /// What was written stays on the screen; the `■ stopped` summary says the rest.
    fn cancelled(&mut self, _text: &str) {
        self.lock().keep_written();
    }

    fn elicit(&mut self, req: &backend::ElicitationRequest) -> kael_turn::application::ports::ElicitationReply {
        self.ask_elicitation(req)
    }

    fn elicitation_withdrawn(&mut self, _req: &backend::ElicitationRequest) {
        self.lock().asking = None;
        if let Some(front) = self.front() { front.send(FrontMsg::ElicitationGone); }
    }

    fn ask_questions(&mut self, req: &kael_approval::domain::question::QuestionRequest) -> kael_turn::application::ports::QuestionReply {
        self.put_questions(req)
    }

    fn questions_withdrawn(&mut self, _req: &kael_approval::domain::question::QuestionRequest) {
        self.lock().asking = None;
        if let Some(front) = self.front() { front.send(FrontMsg::QuestionsGone); }
    }

    /// Stops the status line, prints the question and returns the wait for one key.
    fn ask_permission(&mut self, req: &PermissionRequest, offer: &Offer) -> Answer {
        self.ask_with_pager(req, offer, Arc::new(page_on_terminal))
    }

    /// The answer line, printed only now that the engine has saved (or failed to save) what
    /// "always" saves, so it says what is true. An answer from Flashboard says so.
    fn permission_settled(&mut self, _req: &PermissionRequest, settled: &Settled) {
        let mut g = self.lock();
        let mut line = uifmt::permission_answered(settled, g.cfg.err_style);
        if std::mem::take(&mut g.answered_elsewhere) {
            line = uifmt::answered_elsewhere(&line, g.cfg.err_style);
        }
        let text = indented(&line);
        g.emit_err(&text);
    }

    /// Takes the question off the screen like a withdrawal, without the withdrawn line: the
    /// answer line that follows says it was answered in Flashboard.
    fn permission_answered_elsewhere(&mut self, _req: &PermissionRequest) {
        let mut g = self.lock();
        g.close_question();
        g.answered_elsewhere = true;
    }

    /// Takes the questions off the screen and says what Flashboard answered.
    fn questions_answered_elsewhere(&mut self, _req: &kael_approval::domain::question::QuestionRequest, answers: &[kael_approval::domain::question::Answer]) {
        self.lock().asking = None;
        if let Some(front) = self.front() { front.send(FrontMsg::QuestionsGone); }
        let mut g = self.lock();
        let text = indented(&uifmt::questions_answered_elsewhere(answers, g.cfg.err_style));
        g.emit_err(&text);
    }

    fn permission_settled_by_mode(&mut self, _req: &PermissionRequest) {
        self.lock().close_question();
    }

    /// Erases the question's rows (when it is the last thing on a terminal that takes escape
    /// sequences), says in one dim line that the tool call was withdrawn, and lets the
    /// status line resume.
    fn permission_withdrawn(&mut self, _req: &PermissionRequest) {
        let mut g = self.lock();
        if !g.close_question() {
            return;
        }
        let line = format!("  {}", g.cfg.err_style.dim(WITHDRAWN));
        g.emit_err(&line);
    }

}
