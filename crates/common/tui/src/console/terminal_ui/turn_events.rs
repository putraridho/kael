use super::*;

impl Inner {
    /// An event of the turn, laid out for the interactive screen (see [`crate::render`]'s roles).
    /// A shell command that went well is counted in the run's row (`ran 3 commands ✓ all exit 0`)
    /// and not given a row each, so a long run of them does not bury the turn; one that failed
    /// keeps its row, in full.
    pub(super) fn front_event(&mut self, e: &Event) {
        let (style, width) = (self.cfg.err_style, self.width());
        if matches!(e, Event::Edit { .. }) {
            self.next_call = None;
        }
        match e {
            Event::Call(id) => self.next_call = Some(id.clone()),
            Event::Tool(summary) => {
                self.flush_text(true);
                let name = uifmt::roles::tool::canonical_tool_name(summary);
                let activity = uifmt::relativize_paths(&uifmt::strip_ansi(summary), &self.cfg.project);
                self.set_activity(&activity);
                let call_id = self.next_call.take();
                let row = uifmt::tool_row(summary, &self.cfg.project, style, width);
                self.record_tool_log(row.clone());
                self.fresh_turn = false;
                let held = !self.show_tools && !stands_alone(summary);
                self.tools_waiting.push_back((call_id.clone(), name.clone(), held));
                if !held {
                    self.flush_run();
                    self.emit_err(&row);
                } else {
                    self.folded_tools += 1;
                    let folded = uifmt::folded_kind(summary);
                    if let Some(kind) = folded {
                        self.group.count(kind);
                    }
                    self.run.push(HeldCall { call_id, tool: name, summary: summary.clone(), folded, started: Instant::now(), rows: Vec::new(), resolved: false, failed: false });
                    self.show_run();
                }
            }
            Event::Thinking(t) => {
                self.flush_text(true);
                if self.show_thinking {
                    self.set_activity("Thinking");
                    let block = self.step(uifmt::thinking_block(t, style, width));
                    self.fresh_turn = false;
                    if block.lines().count() > 3 {
                        if let Some(front) = &self.front {
                            front.send(FrontMsg::Collapsible { summary: "thinking".into(), body: block, collapsed: false });
                        } else {
                            self.emit_err(&block);
                        }
                    } else {
                        self.emit_err(&block);
                    }
                } else {
                    let latest = uifmt::strip_ansi(t).lines().rev().map(str::trim).find(|l| !l.is_empty()).unwrap_or_default().to_string();
                    self.set_activity(&if latest.is_empty() { "Thinking".to_string() } else { format!("Thinking · {latest}") });
                    self.thoughts += 1;
                }
            }
            Event::Edit { path, removed, added } => {
                self.discard_preview();
                let fold_edit = !self.show_tools || self.run.iter().any(|h| !h.resolved && h.folded == Some(uifmt::ToolKind::Edit));
                if fold_edit {
                    if !removed.is_empty() || !added.is_empty() {
                        let preview = uifmt::edit_preview_at(removed, added, None, style, width);
                        self.record_tool_log(preview);
                    }
                    self.group.edit(path, removed.len(), added.len());
                    self.show_run();
                } else {
                    self.flush_run();
                    let start = edit_start_line(&self.cfg.project, path, removed, added);
                    let preview = uifmt::edit_preview_at(removed, added, start, style, width);
                    self.record_tool_log(preview.clone());
                    if preview.lines().count() > 6 {
                        if let Some(front) = &self.front {
                            let rel = uifmt::relativize_paths(path, &self.cfg.project);
                            front.send(FrontMsg::Collapsible { summary: format!("edit {rel}"), body: preview, collapsed: false });
                        } else {
                            self.emit_err(&preview);
                        }
                    } else {
                        self.emit_err(&preview);
                    }
                }
            }
            Event::ToolResult { ok, text, exit } => {
                self.discard_preview();
                let call = self.next_call.take();
                let at = if call.is_some() {
                    self.tools_waiting.iter().position(|(id, _, _)| *id == call)
                } else {
                    self.tools_waiting.iter().position(|(id, _, _)| id.is_none()).or(Some(0))
                };
                let (_, tool, held) = at.and_then(|at| self.tools_waiting.remove(at)).unwrap_or_default();
                let said = text.contains(kael_approval::domain::plan_mode::REFUSED);
                let ok = *ok && exit.is_none_or(|c| c == 0);
                let rows: Vec<String> = [uifmt::tool_result_row(&tool, ok, text, style, width), uifmt::tool_output_fold(&tool, ok, text, style, width)].into_iter().flatten().filter(|_| !said).collect();
                for row in &rows {
                    self.record_tool_log(row.clone());
                }
                let project = self.cfg.project.clone();
                let idx = if !held {
                    None
                } else if let Some(id) = call.as_deref() {
                    self.run.iter().position(|h| !h.resolved && h.call_id.as_deref() == Some(id))
                } else {
                    self.run.iter().position(|h| !h.resolved && h.call_id.is_none() && h.tool == tool)
                };
                match idx.and_then(|i| self.run.get_mut(i)) {
                    Some(held) => {
                        held.resolved = true;
                        held.failed = uifmt::tool_failed(&tool, ok, text);
                        match (held.folded, uifmt::roles::shell::command_of(&held.summary)) {
                            (None, Some(_)) if ok => self.group.count(uifmt::ToolKind::Command),
                            (None, Some(command)) => held.rows = vec![uifmt::shell_row(command, ok, *exit, held.started.elapsed(), width, &uifmt::look::Look::new(style))],
                            (_, None) if held.failed => held.rows = uifmt::tool_failure_rows(&held.summary, ok, text, &project, style, width),
                            _ => {}
                        }
                        let own_row = !held.rows.is_empty() && held.folded.is_none();
                        if own_row && self.run.iter().all(|h| h.resolved) {
                            self.flush_run();
                        } else {
                            self.show_run();
                        }
                    }
                    None => {
                        for row in rows {
                            if row.lines().count() > 4 {
                                if let Some(front) = &self.front {
                                    let label = if tool.is_empty() { "tool output".to_string() } else { tool.clone() };
                                    front.send(FrontMsg::Collapsible { summary: label, body: row, collapsed: false });
                                    continue;
                                }
                            }
                            self.emit_err(&row);
                        }
                    }
                }
            }
            Event::Hint(t) if !is_allow_note(t) => {
                let text = hint_line(t, style, width);
                self.flush_run();
                self.emit_err(&text);
            }
            Event::Steered(text) => {
                if let Some(at) = self.offered.iter().position(|o| o.trim() == text.trim()) {
                    self.offered.remove(at);
                }
                self.flush_run();
                self.flush_text(true);
                if let Some(front) = &self.front {
                    front.send(FrontMsg::Steered(text.clone()));
                }
                self.fresh_turn = false;
                let line = steered_line(text, style);
                self.emit_err(&line);
            }
            Event::Text(t) if self.cfg.stream_answers => {
                self.flush_text(false);
                self.pending_text = Some(t.clone());
            }
            Event::TextDelta(t) if self.cfg.stream_answers => {
                self.live_answer.push_str(t);
                if let Some(front) = &self.front {
                    front.send(FrontMsg::AnswerDelta(t.clone()));
                }
            }
            Event::SubAgent(step) => {
                self.flush_text(true);
                self.flush_run();
                let who = step.nickname.as_deref().unwrap_or(&step.agent_id);
                self.set_activity(&format!("spawn_agent {who} {}", uifmt::roles::sub_agent::activity_word(&step.kind)));
                self.fresh_turn = false;
                let row = uifmt::sub_agent_row(step, style, width);
                self.emit_err(&row);
                if let Some(front) = &self.front {
                    front.send(FrontMsg::SubAgent(crate::app::screen_state::SubAgentChip::from_step(step)));
                }
            }
            Event::BackgroundGroup { pgid, command } => {
                if let Some(front) = &self.front {
                    front.send(FrontMsg::BackgroundGroup { pgid: *pgid, command: command.clone() });
                }
            }
            _ => {}
        }
    }

    /// Drop the answer as it was being written. Called before anything that turns the text
    /// into something else: a tool (it was narration), a failure, a cancel, or the commit.
    pub(super) fn discard_preview(&mut self) {
        if self.live_answer.is_empty() {
            return;
        }
        self.live_answer.clear();
        if let Some(front) = &self.front {
            front.send(FrontMsg::AnswerReset);
        }
    }

    pub(super) fn set_activity(&mut self, text: &str) {
        if let Some(front) = &self.front {
            front.send(FrontMsg::Activity(text.to_string()));
        }
        if let Some(l) = self.live.as_mut() {
            l.activity = Some(text.to_string());
        }
    }

    pub(super) fn failover_line(&self, p: &Pending, to: Option<(&str, &str)>) -> String {
        uifmt::failover_block(&p.provider, &p.model, &p.kind, to, p.discarded, self.cfg.err_style, self.width())
    }

    pub(super) fn route(&mut self, f: &RouteFacts) {
        let previous = self.last_route.replace(f.clone());
        if let Some(p) = self.pending.take() {
            let line = self.failover_line(&p, Some((&f.provider, &f.model)));
            self.emit_err(&line);
        }
        let label = if f.model.is_empty() { f.provider.clone() } else { format!("{} · {}", f.provider, f.model) };
        self.flush_run();
        if let Some(front) = self.front.clone() {
            front.send(FrontMsg::Label(label));
            if uifmt::worth_announcing(previous.as_ref(), f) {
                let row = uifmt::route_row(f, self.cfg.err_style, self.width());
                let row = if self.fresh_turn { row } else { format!("\n{row}") };
                self.fresh_turn = true;
                self.emit_err(&row);
            }
            if let Some(card) = crate::views::agent_orch::decision::team_route_card(f, self.cfg.err_style, self.width()) {
                self.emit_err(&card);
            }
            return;
        }
        if let Some(l) = self.live.as_mut() {
            l.label = label;
            l.activity = None;
        }
        let line = format!("  {}", uifmt::route_line(f, self.cfg.err_style));
        self.emit_err(&line);
    }
}
