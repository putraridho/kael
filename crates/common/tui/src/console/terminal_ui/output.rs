use super::*;

impl Inner {
    /// Columns right now: what the terminal reports, else the configured width.
    pub(super) fn width(&self) -> usize {
        let cols = self.screen.as_ref().and_then(|s| s.columns()).unwrap_or(self.cfg.width).max(1);
        terminal::width_cap().map_or(cols, |cap| cols.min(cap)).max(1)
    }

    /// Remove the live area (status line and field) from the screen; it is redrawn after the
    /// next print. The cursor ends on the first row of it, where the next line goes.
    pub(super) fn erase(&mut self) {
        if let Some(l) = self.live.as_mut().filter(|l| l.rows > 0) {
            let rows = std::mem::take(&mut l.rows);
            l.last_drawn = None;
            let mut frame = String::from(uifmt::clear_line());
            for _ in 1..rows {
                frame.push_str(uifmt::up_row());
                frame.push_str(uifmt::clear_line());
            }
            let _ = self.err.write_all(frame.as_bytes());
        }
    }

    pub(super) fn draw(&mut self, elapsed: Duration) {
        if self.asking.is_some() || self.held.is_some() {
            return;
        }
        let budget = self.width().saturating_sub(1);
        let style = self.cfg.err_style;
        let field = self.type_ahead.then(|| uifmt::input_row(&self.draft, self.queued.len(), budget, style));
        let Some(l) = self.live.as_mut() else { return };
        let line = uifmt::status_line(&l.label, elapsed, l.activity.as_deref(), budget, style);
        let rendered = match &field {
            Some(field) => format!("{line}\n{field}"),
            None => line.clone(),
        };
        if l.rows > 0 && l.last_drawn.as_deref() == Some(rendered.as_str()) {
            return;
        }
        let mut frame = String::new();
        if !self.cursor_hidden {
            self.cursor_hidden = true;
            terminal::note_cursor_hidden(true);
            frame.push_str(uifmt::hide_cursor());
        }
        if l.rows > 1 {
            frame.push_str(uifmt::up_row());
        }
        frame.push_str(uifmt::clear_line());
        frame.push_str(&line);
        l.rows = 1;
        if let Some(field) = field {
            frame.push_str("\r\n\x1b[2K");
            frame.push_str(&field);
            l.rows = 2;
        }
        l.last_drawn = Some(rendered);
        let _ = self.err.write_all(frame.as_bytes());
        let _ = self.err.flush();
    }

    pub(super) fn refresh(&mut self) {
        if let Some(elapsed) = self.live.as_ref().map(|l| l.started.elapsed()) {
            self.draw(elapsed);
        }
    }

    /// Something other than the question was printed: its rows are no longer the last on the
    /// screen, so they can no longer be erased by counting up.
    pub(super) fn disturb_question(&mut self) {
        if let Some(rows) = self.asking.as_mut() {
            *rows = 0;
        }
    }

    pub(super) fn emit_err(&mut self, text: &str) {
        if let Some(front) = &self.front {
            front.send(FrontMsg::Print(text.strip_suffix('\n').unwrap_or(text).to_string()));
            return;
        }
        if let Some(held) = self.held.as_mut() {
            held.push(HeldLine::Err(text.to_string()));
            return;
        }
        self.disturb_question();
        self.erase();
        let text = &*uifmt::printable(text);
        let _ = self.err.write_all(text.as_bytes());
        if !text.ends_with('\n') {
            let _ = self.err.write_all(b"\n");
        }
        let _ = self.err.flush();
        self.refresh();
    }

    pub(super) fn emit_out(&mut self, text: &str) {
        if let Some(front) = &self.front {
            front.send(FrontMsg::Print(text.strip_suffix('\n').unwrap_or(text).to_string()));
            return;
        }
        if let Some(held) = self.held.as_mut() {
            held.push(HeldLine::Out(text.to_string()));
            return;
        }
        self.disturb_question();
        self.erase();
        let _ = self.err.flush();
        let text = &*uifmt::printable(text);
        let _ = self.out.write_all(text.as_bytes());
        if !text.ends_with('\n') {
            let _ = self.out.write_all(b"\n");
        }
        let _ = self.out.flush();
        self.refresh();
    }

    pub(super) fn begin(&mut self) {
        self.fresh_turn = true;
        self.discard_preview();
        self.next_call = None;
        self.tools_waiting.clear();
        self.run.clear();
        self.detail_run.clear();
        self.thoughts = 0;
        self.folded_tools = 0;
        self.turn_tool_log.clear();
        self.group = uifmt::ToolGroup::default();
        if let Some(front) = &self.front {
            front.send(FrontMsg::TurnStarted);
            return;
        }
        if !self.cfg.live {
            return;
        }
        self.live = Some(Live { label: "routing".into(), activity: None, started: Instant::now(), rows: 0, last_drawn: None });
        if let Some(screen) = &self.screen {
            self.echo_before = screen.echo();
            if self.echo_before == Some(true) {
                screen.set_echo(false);
            }
        }
        self.refresh();
    }

    pub(super) fn end(&mut self) {
        settle_key_readers_from_async();
        self.erase();
        self.live = None;
        self.asking = None;
        if self.cursor_hidden {
            self.cursor_hidden = false;
            terminal::note_cursor_hidden(false);
            let _ = self.err.write_all(uifmt::show_cursor().as_bytes());
        }
        if let (Some(was_on), Some(screen)) = (self.echo_before.take(), &self.screen) {
            if was_on {
                screen.set_echo(true);
            }
        }
        let _ = self.err.flush();
        if let Some(p) = self.pending.take() {
            let line = self.failover_line(&p, None);
            self.emit_err(&line);
        }
        if let Some(plan) = self.plan_to_print.take() {
            let text = crate::plan_command::text(&plan).lines().map(|l| format!("  {l}")).collect::<Vec<_>>().join("\n");
            self.emit_err(&text);
        }
        if self.front.is_some() {
            self.flush_run();
            self.flush_text(false);
            self.tools_waiting.clear();
        }
        self.next_call = None;
        if let Some(front) = &self.front {
            front.send(FrontMsg::TurnEnded);
        }
    }

    /// The run of tool calls is over: print it as one row that reads as a sentence
    /// (`→ read   9 files · searched 1 · ran 1 command   ✓ all exit 0`), then, in the order
    /// they ran, the rows of the calls that have their own: a shell command that changes or
    /// tests something, and a call that failed, in full, so what went wrong is never folded away.
    pub(super) fn flush_run(&mut self) {
        self.flush_minimal_run();
        self.flush_detail_run();
    }

    /// Flush only the folded minimal-mode run (`self.run` and `self.group`).
    pub(super) fn flush_minimal_run(&mut self) {
        let mut group = std::mem::take(&mut self.group);
        let run = std::mem::take(&mut self.run);
        if group.is_empty() && run.is_empty() {
            return;
        }
        let (style, width) = (self.cfg.err_style, self.width());
        for _ in run.iter().filter(|h| h.resolved && h.failed && h.folded.is_some()) {
            group.failed();
        }
        let mut rows = vec![uifmt::tool_group_row(&group, style, width)];
        let lk = uifmt::look::Look::new(style);
        for h in run {
            if !h.resolved {
                self.record_call_log(h.log_header, h.log_edit, h.log_result);
            }
            match uifmt::roles::shell::command_of(&h.summary) {
                Some(command) if h.folded.is_none() && !h.resolved => rows.push(uifmt::shell_row_unfinished(command, width, &lk)),
                _ => rows.extend(h.rows),
            }
        }
        rows.retain(|r| !r.is_empty());
        self.show_run();
        if !rows.is_empty() {
            self.emit_err(&rows.join("\n"));
        }
    }

    /// Flush any remaining un-folded detail calls (`self.detail_run`).
    pub(super) fn flush_detail_run(&mut self) {
        let calls = std::mem::take(&mut self.detail_run);
        if calls.is_empty() {
            return;
        }
        for call in calls {
            self.emit_detail_call(call);
        }
        self.show_run();
    }

    /// Emit one detail call's header, edit diff (if any), and result rows together.
    pub(super) fn emit_detail_call(&mut self, call: DetailCall) {
        self.record_tool_log(call.header.clone());
        self.emit_err(&call.header);
        if let Some((preview, collapsible)) = call.edit {
            self.record_tool_log(preview.clone());
            self.emit_detail_block(preview, collapsible);
        }
        for (row, collapsible) in call.result {
            self.record_tool_log(row.clone());
            self.emit_detail_block(row, collapsible);
        }
    }

    pub(super) fn emit_detail_block(&mut self, body: String, collapsible: Option<String>) {
        if let (Some(summary), Some(front)) = (collapsible, &self.front) {
            front.send(FrontMsg::Collapsible { summary, body, collapsed: false });
        } else {
            self.emit_err(&body);
        }
    }

    /// The run so far, for the live area while it goes on: its row with the calls not back yet
    /// flush right (`● reading 1`), and the rows of the calls that have their own and are done,
    /// followed by any un-folded detail calls still in flight.
    pub(super) fn show_run(&self) {
        let Some(front) = &self.front else { return };
        let (style, width) = (self.cfg.err_style, self.width());
        let mut rows = if self.group.is_empty() && self.run.is_empty() {
            Vec::new()
        } else {
            let mut group = self.group.clone();
            for _ in self.run.iter().filter(|h| h.resolved && h.failed && h.folded.is_some()) {
                group.failed();
            }
            let waiting: Vec<uifmt::ToolKind> = self.run.iter().filter(|h| !h.resolved).filter_map(|h| h.folded.or_else(|| uifmt::roles::shell::command_of(&h.summary).map(|_| uifmt::ToolKind::Command))).collect();
            let running = waiting.first().map(|k| (*k, waiting.len()));
            let mut rows = vec![uifmt::tool_group_live_row(&group, running, style, width)];
            rows.extend(self.run.iter().filter(|h| h.resolved).flat_map(|h| h.rows.iter().cloned()));
            rows
        };
        rows.extend(self.detail_run.iter().filter(|d| !d.resolved).map(|d| d.header.clone()));
        rows.retain(|r| !r.is_empty());
        front.send(FrontMsg::Run(rows));
    }

    /// Record a formatted tool-detail block for on-demand `/tools show` inspection.
    pub(super) fn record_tool_log(&mut self, block: String) {
        const MAX_LOG_BLOCKS: usize = 500;
        if !block.is_empty() && self.turn_tool_log.len() < MAX_LOG_BLOCKS {
            self.turn_tool_log.push(block);
        }
    }

    pub(super) fn record_call_log(&mut self, header: String, edit: Option<String>, result: Vec<String>) {
        self.record_tool_log(header);
        if let Some(edit) = edit {
            self.record_tool_log(edit);
        }
        for row in result {
            self.record_tool_log(row);
        }
    }

    /// Print the held assistant text: as narration (a tool call followed it) or as the answer.
    pub(super) fn flush_text(&mut self, narration: bool) {
        self.discard_preview();
        let Some(text) = self.pending_text.take() else { return };
        self.flush_run();
        let (style, width) = (self.cfg.out_style, self.width());
        let shown = if narration && !show_narration() {
            let latest = uifmt::strip_ansi(&text).lines().rev().map(str::trim).find(|l| !l.is_empty()).unwrap_or_default().to_string();
            if !latest.is_empty() {
                self.set_activity(&latest);
            }
            return;
        } else if narration {
            self.step(uifmt::narration(&text, style, width))
        } else {
            if self.front.is_some() || attribution_gutter_enabled() {
                let speaker = self.last_route.as_ref().map_or(String::new(), |r| uifmt::roles::prose::speaker_name(&r.provider, &r.model));
                uifmt::answer_panel(&uifmt::answer_text(&text, style, uifmt::look::prose_width(width).saturating_sub(uifmt::look::GUTTER)), &speaker, style, width)
            } else {
                uifmt::answer_block(&uifmt::answer_text(&text, style, width), 0)
            }
        };
        self.fresh_turn = false;
        self.emit_out(&shown);
    }

    /// A new step of the turn (the model thinking or saying what it does next) starts after a
    /// blank line, so a turn reads as steps; the first one follows the message directly.
    pub(super) fn step(&self, block: String) -> String {
        if self.fresh_turn {
            block
        } else {
            format!("\n{block}")
        }
    }
}
