//! Ending a turn: record it, log it, build the report.

use std::collections::HashSet;

use serde_json::Value;

use kael_backend::{ProviderId, TurnError, TurnOutcome};
use kael_session::domain::turn_status::TurnStatus;
use kael_catalog::domain::model_table as catalog;
use kael_routing::domain::cache_facts::CacheKey;
use kael_routing::domain::warm_cache::WarmCache;
use kael_session::domain::turn_record::{ShownTokens, TurnRecord, TurnShown, MOVED_NOTE};
use kael_routing::domain::decide as routing;
use kael_routing::domain::decide::NoRoute;
use crate::application::ports::Ui;
use crate::application::turn_report::TurnReport;
use crate::domain::failover::{exhausted_message, Tried, PROVIDERS_HINT};
use kael_approval::domain::mode::Mode;
use super::attempt::{Attempt, Chosen};
use super::Engine;
use crate::application::ports::AttemptRow;

/// How to let routing use again what the person ruled out in a message.
const ASKED_HINT: &str = "say \"back to auto\" or /model asks clear to let routing use it again";

impl Engine {
    pub(super) fn finish(&mut self, prompt: &str, attempt: Attempt, out: TurnOutcome, attempts: u32) -> TurnReport {
        let Attempt { chosen, tools, seen, steps, tool_errors, swap, last_piece, .. } = attempt;
        self.quality.tool_errors = tool_errors;
        self.quality.steps = steps;
        let tool_calls = tools.len() as u32;
        let spec = chosen.spec;
        if let Some(id) = out.session_id.clone() {
            self.sessions.set_session_id(spec.provider, id);
        }
        let sent_chars = self.sessions.context_chars() + prompt.chars().count();
        let had_it_all = self.sessions.missed_turns(spec.provider) == 0;
        let shown = TurnShown { tokens: ShownTokens::reported(&out.usage), ..self.shown(&chosen.facts.reason, seen) };
        self.sessions.record(TurnRecord {
            prompt: prompt.to_string(),
            provider: spec.provider,
            model: spec.id.to_string(),
            reply: out.text.clone(),
            tools,
            ok: true,
            shown,
        });
        self.routing = chosen.state;
        routing::record_turn(&mut self.routing, spec);
        let swapped = swap.filter(|s| !s.serves(spec.id));
        if swapped.is_some() {
            self.routing.steered_off = Some(spec.provider);
        }
        self.learn_from(spec, sent_chars, had_it_all, &out.usage);
        if let Some(tier) = chosen.legacy_tier {
            self.sticky.tier = Some(tier);
        }
        let asked = if self.collects_work() { kael_session::domain::turn_record::CALL_BACK_LABEL } else { prompt };
        self.previous = Some((asked.to_string(), out.text.clone()));
        self.last_context_tokens = out.usage.context_tokens.unwrap_or(0);
        let (model, requested_model) = match swapped {
            Some(s) => (Some(s.served), Some(s.requested)),
            None => (Some(spec.id.to_string()), None),
        };
        TurnReport {
            last_piece,
            status: TurnStatus::Answered,
            text: out.text,
            message: String::new(),
            provider: Some(spec.provider),
            model,
            requested_model,
            usage: Some(out.usage),
            attempt_usage: Vec::new(),
            attempts,
            tool_calls,
            changes: None,
            verification: None,
            quality: Default::default(),
            route: None,
        }
    }

    /// What an answered turn shows about the model that ran it: its cache, its window and its
    /// tokens per character. Each is kept only when the turn reported what it is built from.
    fn learn_from(
        &mut self,
        spec: &catalog::ModelSpec,
        sent_chars: usize,
        had_it_all: bool,
        usage: &kael_backend::Usage
    ) {
        let now = (self.now)();
        let key = CacheKey::new(
            spec.provider,
            spec.id,
            &self.runtime.fundings.identity(spec.provider)
        );
        let gap = self.routing.warm
            .take()
            .filter(|w| w.key() == key && w.tokens > 0)
            .map(|w| self.attempt_started_ms.saturating_sub(w.seen_ms));
        if self.cache_book.observe(&key, usage, gap, now) {
            self.cache_book = crate::application::cache_store::save(
                &*self.host,
                &self.cache_book,
                self.settings.as_deref(),
                now
            );
        }
        self.routing.warm = Some(
            WarmCache::after_turn(&key, usage, now, self.cache_book.get(&key))
        );
        if let Some(tokens) = usage.window_tokens {
            self.runtime.observe_window(spec.provider, spec.id, u64::from(tokens));
        }
        if had_it_all {
            self.ratios.observe(spec.provider, sent_chars, usage);
        }
    }

    /// End a turn the user stopped. If a model had been started, the turn is remembered
    /// as interrupted, with the answer as far as it had come, so a later catch-up (or the same
    /// model's next prompt) has it and knows files may be half changed. One that failed before
    /// the stop is in the session already, with what it wrote. Nothing else moves: no failover, no
    /// cooldown, no routing state.
    pub(super) fn cancelled_report(&mut self, prompt: &str, attempt: Option<&Attempt>, attempts: u32, ui: &mut dyn Ui) -> TurnReport {
        let message = "[cancelled] stopped by the user; the turn was not retried".to_string();
        ui.cancelled(&message);
        let Some(attempt) = attempt else { return TurnReport::ended(TurnStatus::Cancelled, message, attempts) };
        let spec = attempt.chosen.spec;
        let shown = self.shown(&attempt.chosen.facts.reason, attempt.seen.clone());
        let written = if attempt.cancelled { self.so_far.attempt().1 } else { String::new() };
        self.sessions.record_interrupted(prompt, spec.provider, spec.id, &written, attempt.tools.clone(), shown);
        TurnReport {
            last_piece: None,
            provider: Some(spec.provider),
            model: Some(spec.id.to_string()),
            tool_calls: attempt.tools.len() as u32,
            ..TurnReport::ended(TurnStatus::Cancelled, message, attempts)
        }
    }

    /// Remember what an attempt did before the turn went on in another one, and have that one told
    /// to go on from there. Nobody has lived through it: the CLI was stopped halfway.
    pub(super) fn record_moved(&mut self, prompt: &str, chosen: &Chosen, tools: &[String], seen: TurnShown, partial: &str) {
        let shown = self.shown(&chosen.facts.reason, seen);
        let (provider, model) = (chosen.spec.provider, chosen.spec.id);
        self.sessions.push_unseen(TurnRecord {
            prompt: prompt.to_string(),
            provider,
            model: model.to_string(),
            reply: format!("{partial}\n{MOVED_NOTE}").trim_start().to_string(),
            tools: tools.to_vec(),
            ok: false,
            shown,
        });
        let told = format!("[continue] {provider} {model} was working on the request below when the person changed a setting, and you go on from there. \
Its work so far is in the files: look at what changed before you change anything, keep what is right, and do only what is left.");
        self.quality.told = Some(match self.quality.told.take().filter(|t| !t.starts_with("[continue]")) {
            Some(before) => format!("{before}\n\n{told}"),
            None => told,
        });
    }

    /// Where a request goes on after [`Engine::record_moved`]: another model, or the same one
    /// (`from`, which ran in mode `ran_in`) with what changed.
    pub(super) fn moved_line(&self, from: &Chosen, ran_in: Mode, to: &Chosen) -> String {
        let model = format!("{} {}", to.spec.provider, to.spec.id);
        if (from.spec.provider, from.spec.id) != (to.spec.provider, to.spec.id) {
            return format!("moved to {model}, which goes on from the work so far");
        }
        let effort = self.effort.resolve(&to.effort);
        let effort = (effort != self.last_effort).then(|| format!("{} effort", effort.map_or("its own", |e| e.name())));
        let mode = (self.mode != ran_in).then(|| format!("{} mode", self.mode));
        let with: Vec<String> = effort.into_iter().chain(mode).collect();
        let now = if with.is_empty() { String::new() } else { format!(", now in {}", with.join(" and ")) };
        format!("{model} goes on from the work so far{now}")
    }

    /// Remember a turn that got no answer, so a later catch-up says it was asked and keeps any
    /// partial text the attempt had emitted.
    pub(super) fn record_failed(&mut self, prompt: &str, attempt: &Attempt, err: &TurnError) {
        let tokens = err.usage.as_ref().and_then(ShownTokens::reported);
        let shown = TurnShown { tokens, ..self.shown(&attempt.chosen.facts.reason, attempt.seen.clone()) };
        let (_, partial) = self.so_far.attempt();
        let partial = partial.trim();
        let reply = if partial.is_empty() {
            format!("(no answer: {})", err.message)
        } else {
            let excerpt = kael_session::domain::catch_up::truncate_chars(partial, 1500);
            format!("{excerpt}\n(no answer: {})", err.message)
        };
        self.sessions.record_failed(TurnRecord {
            prompt: prompt.to_string(),
            provider: attempt.chosen.spec.provider,
            model: attempt.chosen.spec.id.to_string(),
            reply,
            tools: attempt.tools.clone(),
            ok: false,
            shown,
        });
    }

    /// When the turn in progress was asked, how long it has run and the route it took, with
    /// what its attempt showed (`seen`).
    pub(super) fn shown(&self, route: &str, seen: TurnShown) -> TurnShown {
        let now = (self.now)();
        let asked_ms = self.turn_asked_ms.unwrap_or(now);
        TurnShown { asked_ms, took_ms: now.saturating_sub(asked_ms), route: route.to_string(), ..seen }
    }

    /// Append this attempt's row to the turn log, when there is one.
    pub(super) fn log_attempt(&self, a: &Attempt, jev: &Value, attempt: u32, notes: &[String]) {
        let Some(path) = &self.turn_log else { return };
        let spec = a.chosen.spec;
        let session = a
            .result
            .as_ref()
            .ok()
            .and_then(|o| o.session_id.as_deref())
            .or(self.sessions.session_id(spec.provider));
        let row = AttemptRow {
            provider: spec.provider,
            model: spec.id,
            session,
            conversation: self.conversation_ms,
            reason: &a.chosen.reason,
            jev,
            result: &a.result,
            wall_ms: a.wall_ms,
            attempt,
            orchestrated: a.chosen.mcp.is_some(),
            cancelled: a.cancelled || a.moved,
            notes,
            surface: self.surface,
            trial: self.turn_trial,
        };
        self.turn_log_writer.append(path, &row);
    }

    /// Plain words for "no model can take this turn", never a guess at one.
    /// Why nothing could be started. After failed attempts (`tried`), the message says which
    /// models were tried and why each failed.
    pub(super) fn no_route_message(&self, e: &NoRoute, now: u64, excluded: &HashSet<(ProviderId, String)>, tried: &[Tried]) -> String {
        if !tried.is_empty() {
            let reason = match e {
                NoRoute::Refused { why } => why.clone(),
                NoRoute::Asked { why } => format!("{why} ({ASKED_HINT})"),
                NoRoute::PinUnusable { what } => what.clone(),
                NoRoute::NothingUsable { task: catalog::TaskType::Security } => {
                    "every usable model failed or was skipped (security work never goes to deepseek or grok)".to_string()
                }
                NoRoute::NothingUsable { .. } => "every usable model failed or was skipped".to_string(),
            };
            return exhausted_message(&reason, tried);
        }
        match e {
            NoRoute::Refused { why } => format!("[error] Nothing was sent: {why}."),
            NoRoute::Asked { why } => format!("[error] Nothing was sent: {why} ({ASKED_HINT})."),
            NoRoute::PinUnusable { what } => format!(
                "[error] {what}. A /model pin is never swapped for another model: use /model auto, or /providers to see what is available."
            ),
            NoRoute::NothingUsable { task } => {
                let usable = self.runtime.usable(now).without(excluded);
                let mut ready: Vec<ProviderId> = Vec::new();
                for m in catalog::models().iter().filter(|m| usable.contains(m)) {
                    if !ready.contains(&m.provider) {
                        ready.push(m.provider);
                    }
                }
                let ready = if ready.is_empty() {
                    "none".to_string()
                } else {
                    ready.iter().map(|p| p.as_str()).collect::<Vec<_>>().join(", ")
                };
                let security = if *task == catalog::TaskType::Security {
                    " Security work never goes to deepseek or grok."
                } else {
                    ""
                };
                let failed = if excluded.is_empty() { "" } else { " Models that failed this turn are skipped for the rest of it." };
                format!("[error] Nothing can take this {task} turn.{security}{failed} Providers able to run now: {ready}. {PROVIDERS_HINT}")
            }
        }
    }
}
