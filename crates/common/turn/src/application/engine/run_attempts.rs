//! The failover loop: choose a model, run it, react to how it ended, try the next. Every
//! failure skips at least the failed model for the rest of the turn, so the loop ends when an
//! attempt answers, routing finds nothing usable left, the `/failover max-attempts` cap is
//! reached, the user cancels, or the failure is one no other model could get past.

use std::collections::HashSet;

use kael_approval::domain::mode::Mode;
use kael_backend::{BlockedBy, ErrorKind, Event, ProviderId};
use kael_shared::{Measurement, Usage};
use kael_routing::domain::prompt_route::runs;
use super::scout::Asked;
use kael_session::domain::turn_status::TurnStatus;
use kael_changes::domain::snapshot::Snapshot;
use kael_routing::domain::decide::NoRoute;
use crate::application::cancel::Cancel;
use crate::application::judged::Judged;
use crate::application::ports::Ui;
use crate::application::turn_report::TurnReport;
use crate::domain::failover::{asked_released_note, capped_tail, pin_released_note, Failover, NoRouteInfo, Tried};
use kael_routing::domain::prompt_route::named;
use super::attempt::{with_steered, Attempt};
use super::choose_model::ChooseInput;
use super::Engine;

impl Engine {
    pub(super) async fn run_attempts(
        &mut self,
        prompt: &str,
        judged: Judged,
        ui: &mut dyn Ui,
        cancel: &Cancel,
        before: &mut Option<Snapshot>,
    ) -> TurnReport {
        let signals = judged.signals(&self.judged_text(prompt));
        let jev = judged.log_signals();
        let base = self.routing.clone();
        let mut excluded: HashSet<(ProviderId, String)> = HashSet::new();
        let mut notes: Vec<String> = Vec::new();
        let mut last_failure: Option<Attempt> = None;
        let mut attempts = 0;
        let mut pin_released = false;
        let mut tried: Vec<Tried> = Vec::new();
        let mut tool_calls = 0u32;
        let mut steered: Vec<String> = Vec::new();
        let mut next: Option<super::attempt::Chosen> = None;
        let mut kept: Option<Attempt> = None;
        let mut left: Option<(super::attempt::Chosen, Mode)> = None;
        let mut moves = 0;
        loop {
            pin_released &= !self.take_news();
            if let Some((from, _)) = &left {
                let (pin, _) = self.effective_pin();
                if (pin_released || runs(&pin, from.spec.provider, from.spec.id)) && self.may_send_again(from.spec.provider, prompt).is_ok() {
                    next = Some(super::attempt::Chosen { mcp: from.mcp.clone().filter(|_| self.mode != Mode::Plan), ..from.clone() });
                }
            }
            self.held_by_plan = self.calling_back.is_some() && self.mode == Mode::Plan && !cancel.is_cancelled();
            if let (Some((from, _)), None, true) = (&left, &last_failure, cancel.is_cancelled()) {
                let shown = self.shown(&from.facts.reason, Default::default());
                self.sessions.record_interrupted(&with_steered(prompt, &steered), from.spec.provider, from.spec.id, "", Vec::new(), shown);
            }
            if cancel.is_cancelled() || self.held_by_plan {
                let report = self.cancelled_report(prompt, last_failure.as_ref(), attempts, ui);
                return TurnReport { tool_calls, ..report };
            }
            let now = (self.now)();
            let failed = last_failure.as_ref().and_then(Attempt::failure);
            let input = ChooseInput {
                judged: &judged,
                signals: signals.as_ref(),
                prompt,
                base: &base,
                excluded: &excluded,
                attempts: attempts - moves,
                pin_released,
                failed: failed.as_deref(),
                now,
            };
            let routed = match next.take() {
                Some(chosen) => Ok(chosen),
                None => self.choose(input).or_else(|e| self.below_the_band(input, e, tried.is_empty())),
            };
            let went_on = left.take();
            let chosen = match (routed, went_on) {
                (Ok(c), None) => c,
                (Ok(c), Some((from, ran_in))) => {
                    ui.moved(&self.moved_line(&from, ran_in, &c));
                    c
                }
                (Err(e), _) => {
                    if let Some(blocked) = kept.take().or_else(|| last_failure.take_if(|a| a.kept_answer.is_some())) {
                        return TurnReport { tool_calls, ..self.keep_blocked_answer(&with_steered(prompt, &steered), blocked, attempts, ui) };
                    }
                    let why = self.left_out(&judged, signals.as_ref(), &e, now);
                    let message = self.no_route_message(&e, now, &excluded, &tried, &why);
                    match &e {
                        NoRoute::PinUnusable { what } => ui.no_route(&NoRouteInfo::Pin { what }, &message),
                        NoRoute::NothingUsable { task } => {
                            let task = if matches!(judged, Judged::Legacy(_)) { String::new() } else { task.to_string() };
                            ui.no_route(&NoRouteInfo::Nothing { task: &task, tried: &tried, why: &why }, &message)
                        }
                        NoRoute::Refused { why } => ui.no_route(&NoRouteInfo::Refused { why }, &message),
                        NoRoute::Asked { why } => ui.no_route(&NoRouteInfo::Asked { why }, &message),
                    }
                    return TurnReport { tool_calls, ..TurnReport::ended(TurnStatus::NoRoute, message, attempts) };
                }
            };
            attempts += 1;
            let tries = attempts - moves;
            self.attempt_started_ms = (self.now)();
            self.conversation_ms.get_or_insert(self.attempt_started_ms);
            self.runtime.begin_attempt(chosen.spec.provider,self.attempt_started_ms);
            if attempts == 1 {
                *before = self.snapshot_tree(cancel, true).await;
                self.so_far.begin(before.clone(), self.turn_started_ms);
            }
            if let Some(notice) = &chosen.notice {
                ui.note(notice);
            }
            ui.route_facts(&chosen.facts);
            let provider = chosen.spec.provider;
            let (allowed, kept_out): (Vec<String>, Vec<String>) = steered.iter().cloned().partition(|t| self.guards.text_permitted(&self.dir, t, provider));
            for text in &kept_out {
                let shown = text.lines().next().unwrap_or_default();
                ui.note(&format!("not passed on to {provider} (your privacy rules), so this model does not have what you added during the turn: {shown}"));
            }
            if let Some(note) = self.go_hears_of_security_work(provider) {
                ui.note(&note);
            }
            let retry_floor = self.quality.retry_floor;
            let may_escalate = self.quality_retry(&chosen, &judged, signals.as_ref(), prompt, &excluded, tries).is_some();
            self.quality.retry_floor = retry_floor;
            self.quality.answer_checked = false;
            let asked = Asked { judged: &judged, signals: signals.as_ref(), prompt, base: &base, excluded: &excluded, attempts: tries - 1 };
            let mut attempt = self.run_attempt(chosen, &with_steered(prompt, &allowed), asked, ui, cancel, may_escalate).await;
            self.work.typed.extend(attempt.steered.iter().cloned());
            let has_thread = self.sessions.session_id(provider).is_some() || self.sessions.own_chat_of(provider).is_some();
            if let Some(why) = attempt.lost_thread().filter(|_| has_thread) {
                steered.extend(attempt.steered.iter().cloned());
                self.log_attempt(&attempt, &jev, attempts, &notes);
                if let Some(usage) = attempt.result.as_ref().err().and_then(|e| e.usage) {
                    self.guards.record_spend(provider, attempt.chosen.spec.id, &usage);
                    self.quality.add_spend(provider, attempt.chosen.spec.id, &usage);
                }
                self.sessions.start_anew(provider);
                let about = if why == kael_backend::KEEPS_OLD_FOLDERS { "folders" } else { "chat" };
                ui.note(&format!("[{about}] {provider} goes on in a new thread, with the chat so far as text: {why}"));
                moves += 1;
                next = self.may_have_the_chat(provider).then_some(attempt.chosen);
                continue;
            }
            if let (Some(by), false) = (attempt.blocked, attempt.cancelled) {
                let reroute = self.reroute_target(ChooseInput {
                    judged: &judged,
                    signals: signals.as_ref(),
                    prompt,
                    base: &base,
                    excluded: &excluded,
                    attempts: tries,
                    pin_released,
                    failed: None,
                    now: (self.now)(),
                }, provider, by);
                match reroute {
                    Some(chosen) => {
                        attempt.set_aside(by);
                        next = Some(chosen);
                    }
                    None => {
                        for e in std::mem::take(&mut attempt.unshown) {
                            ui.event(&e);
                        }
                    }
                }
            }
            steered.extend(attempt.steered.iter().cloned());
            tool_calls = tool_calls.saturating_add(attempt.tools.len() as u32);
            self.turn_activity.add_tools(&attempt.tools);
            self.claim_tools(&attempt.tools);
            if attempt.saved_rule {
                self.turn_activity.own.push(kael_approval::domain::settings_document::LOCAL_SETTINGS.to_string());
            }
            self.log_attempt(&attempt, &jev, attempts, &notes);
            let usage = match &attempt.result {
                Ok(out) => out.usage,
                Err(error) => error.usage.unwrap_or(Usage { measurement: Measurement::Unavailable, ..Usage::default() }),
            };
            self.guards.record_spend(attempt.chosen.spec.provider, attempt.chosen.spec.id, &usage);
            self.quality.add_spend(attempt.chosen.spec.provider, attempt.chosen.spec.id, &usage);
            self.quality.task = attempt.chosen.facts.task.clone();
            if !attempt.cancelled && !attempt.moved {
                match &attempt.result {
                    Ok(_) => {
                        self.guards.scoreboard.record_answer(attempt.chosen.spec.provider, attempt.wall_ms);
                        let now = (self.now)();
                        self.runtime.note_success(attempt.chosen.spec.provider, now);
                    }
                    Err(e) => self.guards.scoreboard.record_failure(attempt.chosen.spec.provider, &e.kind, attempt.wall_ms),
                }
            }
            if attempt.cancelled {
                let report = self.cancelled_report(&with_steered(prompt, &steered), Some(&attempt), attempts, ui);
                return TurnReport { tool_calls, ..report };
            }
            let ran_in = self.mode;
            pin_released &= !self.take_news();
            pin_released |= self.so_far.keeps_model();
            if attempt.moved {
                moves += 1;
                let (tools, partial) = self.so_far.attempt();
                self.record_moved(&with_steered(prompt, &steered), &attempt.chosen, &tools, attempt.seen, &partial);
                left = Some((attempt.chosen, ran_in));
                continue;
            }
            if attempt.thrashing {
                if let Some(chosen) = self.quality_retry(&attempt.chosen, &judged, signals.as_ref(), prompt, &excluded, tries) {
                    let error = attempt.result.as_ref().unwrap_err();
                    self.record_failed(prompt, &attempt, error);
                    self.quality.told = Some(format!("[quality retry] Continue the original request from the partial working tree. The preceding model repeatedly failed. Inspect the changes and avoid repeating its failed approach.\n{}", error.message));
                    ui.note(&format!("[route] repeated failed edits/checks; continuing once on {} {}", chosen.spec.provider, chosen.spec.id));
                    next = Some(chosen);
                    continue;
                }
            }
            let err = match attempt.result.clone() {
                Ok(out) => {
                    let checked = self.check_answer(&attempt, before, ui, cancel).await;
                    pin_released &= !self.take_news();
                    if matches!(checked.verification, Some(crate::domain::verification::Verification::Failed { .. })) && !cancel.is_cancelled() && !attempt.tool_denied {
                        if let Some(chosen) = self.quality_retry(&attempt.chosen, &judged, signals.as_ref(), prompt, &excluded, tries) {
                            let failure = self.quality.pending_failure.take().unwrap_or_default();
                            self.quality.told = Some(failure.clone());
                            ui.note(&format!("[verify] retrying once on {} {} after the failed check", chosen.spec.provider, chosen.spec.id));
                            if let Some(id) = out.session_id.clone() {
                                self.sessions.set_session_id(attempt.chosen.spec.provider, id);
                            }
                            self.record_failed(prompt, &attempt, &kael_backend::TurnError { usage: Some(out.usage), ..kael_backend::TurnError::new(ErrorKind::Other, &failure) });
                            self.quality.rejected_attempts.push(kael_shared::domain::acceptance::RejectedAttempt {
                                model: format!("{} · {}", attempt.chosen.spec.provider, attempt.chosen.spec.id),
                                task: self.quality.task.clone(),
                                spent_tokens: crate::domain::outcomes::spent_tokens(&out.usage),
                            });
                            next = Some(chosen);
                            continue;
                        }
                    }
                    if let Some(note) = attempt.ungrilled(checked.changes.as_ref().is_some_and(|c| !c.files.is_empty()), self.work_grill.is_some()) {
                        ui.note(&format!("[team] {note}"));
                    }
                    if !attempt.background_noticed {
                        let running = kael_shared::domain::background::spawned(&attempt.tools) + attempt.background_results;
                        if let Some(notice) = kael_shared::domain::background::notice(running, !attempt.chosen.mcp.as_ref().is_some_and(kael_orchestration::domain::orchestration_gate::calls_back) && kael_shared::domain::background::promises_update(&out.text)) {
                            ui.event(&Event::Hint(notice));
                        }
                    }
                    let report = self.finish(&with_steered(prompt, &steered), attempt, out, attempts);
                    return TurnReport { tool_calls, changes: checked.changes, verification: checked.verification, ..report };
                }
                Err(err) => err,
            };
            self.record_failed(&with_steered(prompt, &steered), &attempt, &err);
            let spec = attempt.chosen.spec;
            let failed_at = (self.now)();
            tried.push(Tried::new(spec.provider, spec.id, &err.kind, &err.message));
            let pinned = if pin_released { None } else { self.user_pin_on(spec.provider) };
            let retry_note = if kael_backend::is_unknown_model(&err.message) {
                self.runtime.refuse_model(spec.provider, spec.id, failed_at);
                excluded.insert((spec.provider, spec.id.to_string()));
                pin_released = true;
                Some(format!("{}:{} is unknown to the provider; trying another model", spec.provider, spec.id))
            } else if crate::domain::mcp_access::access_failure_for(&err.message, &self.named_mcp) {
                excluded.extend(kael_catalog::domain::model_table::every_model_of(spec.provider));
                Some(format!("{} cannot access the MCP server; trying another provider", spec.provider))
            } else {
                self.runtime.react(spec.provider, spec.id, &err, &mut excluded, failed_at)
            };
            match retry_note {
                Some(note) if self.guards.failover.allows_another(tries) => {
                    let note = if attempt.discarded {
                        format!("{note} (output of the failed attempt discarded)")
                    } else {
                        note
                    };
                    ui.failover(&Failover {
                        provider: spec.provider,
                        model: spec.id,
                        kind: &err.kind,
                        message: &err.message,
                        discarded: attempt.discarded,
                        will_retry: true,
                        text: &note,
                    });
                    notes.push(note);
                    if let Some(pin) = pinned {
                        pin_released = true;
                        let released = match self.asks_pin() {
                            Some(asked) => asked_released_note(&named(&asked), &err.kind),
                            None => pin_released_note(&pin.to_string(), &err.kind),
                        };
                        ui.note(&released);
                        notes.push(released);
                    }
                    if let Some(previous) = last_failure.replace(attempt).filter(|a| a.kept_answer.is_some()) {
                        kept.get_or_insert(previous);
                    }
                }
                retryable => {
                    if let Some(blocked) = kept.take().or_else(|| last_failure.take_if(|a| a.kept_answer.is_some())) {
                        return TurnReport { tool_calls, ..self.keep_blocked_answer(&with_steered(prompt, &steered), blocked, attempts, ui) };
                    }
                    let tail = if retryable.is_some() { capped_tail(attempts, &tried) } else { String::new() };
                    let message = format!("[error] {} {} failed: {}{tail}", spec.provider, spec.id, err.message);
                    ui.failover(&Failover {
                        provider: spec.provider,
                        model: spec.id,
                        kind: &err.kind,
                        message: &err.message,
                        discarded: attempt.discarded,
                        will_retry: false,
                        text: &message,
                    });
                    return TurnReport {
                        provider: Some(spec.provider),
                        model: Some(spec.id.to_string()),
                        usage: err.usage,
                        tool_calls,
                        ..TurnReport::ended(TurnStatus::Failed, message, attempts)
                    };
                }
            }
        }
    }

    /// A turn that failed over and left nothing in its task's own tier: the models of another
    /// tier, a stronger one first, then a lighter one, with a note saying so. Security work
    /// stays in its tier, and a turn that has not failed yet is not widened.
    fn below_the_band(&mut self, input: ChooseInput<'_>, error: NoRoute, nothing_failed: bool) -> Result<super::attempt::Chosen, NoRoute> {
        let NoRoute::NothingUsable { task } = &error else { return Err(error) };
        if nothing_failed || *task == kael_catalog::domain::model_table::TaskType::Security || self.quality.retry_floor.is_some() {
            return Err(error);
        }
        use kael_catalog::domain::model_table::Tier;
        for floor in [Tier::Top, Tier::Light] {
            self.quality.retry_floor = Some(floor);
            let found = self.choose(input);
            self.quality.retry_floor = None;
            if let Ok(mut chosen) = found {
                let how = if chosen.spec.tier < Tier::Everyday { "lighter" } else { "a different tier" };
                chosen.notice = Some(format!("no model of this task's tier is left: continuing on {} {} ({how})", chosen.spec.provider, chosen.spec.id));
                return Ok(chosen);
            }
        }
        Err(error)
    }

    /// Where a turn whose answer was blocked goes next: another provider that routing would
    /// choose with every model of the blocked one set aside, when the `/failover` cap allows
    /// one more attempt. `None` keeps the answer, so the person never loses it to a reroute
    /// that cannot happen.
    fn reroute_target(&mut self, input: ChooseInput<'_>, provider: ProviderId, by: BlockedBy) -> Option<super::attempt::Chosen> {
        if !self.guards.failover.allows_another(input.attempts) {
            return None;
        }
        let mut excluded = input.excluded.clone();
        excluded.extend(kael_catalog::domain::model_table::every_model_of(provider));
        let failed = crate::domain::failover::failed_words(provider, &ErrorKind::Blocked(by));
        let pin_released = input.pin_released || self.user_pin_on(provider).is_some();
        self.choose(ChooseInput { excluded: &excluded, failed: Some(&failed), pin_released, ..input }).ok()
    }

    /// Nothing else could take a turn after its answer was blocked: the turn ends with that
    /// answer after all, shown now if it was held back, as if it had been kept at once.
    fn keep_blocked_answer(&mut self, prompt: &str, mut attempt: Attempt, attempts: u32, ui: &mut dyn Ui) -> TurnReport {
        let out = attempt.kept_answer.take().expect("only a kept answer is restored");
        ui.note(&format!("no other model could take this turn, so this is {}'s answer", attempt.chosen.spec.provider));
        for e in std::mem::take(&mut attempt.unshown) {
            ui.event(&e);
        }
        attempt.result = Ok(out.clone());
        self.finish(prompt, attempt, out, attempts)
    }
}
