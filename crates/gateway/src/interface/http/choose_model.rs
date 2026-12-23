//! Which real model a `jev-code` request runs on, decided once per user prompt.

use axum::http::HeaderMap;
use serde_json::{json, Value};

use kael_catalog::domain::model_table::{find, Tier, MODEL_CHEAP, MODEL_MID, MODEL_TOP};
use crate::application::app_state::App;
use crate::application::session_state::SessionState;
use crate::domain::model_choice::{allowed_tier, asked_tier, is_alias, TIERS};
use crate::domain::orchestration_brief::strip_orchestrate_block;
use crate::domain::prompt_text::{is_harness_message, user_words};
use crate::infrastructure::orchestration_brief::is_orchestrated;
use crate::infrastructure::prompt_text::{last_user_prompt, recent_context};
use kael_routing::domain::prompt_route::PromptRoute;
use kael_routing::domain::route_intent::RouteIntent;
use kael_shared::domain::route_note::RouteNote;
use kael_shared::infrastructure::audit_wire::route_json;
use kael_shared::infrastructure::env_file;
use kael_shared::infrastructure::jsonl_log as log;
use kael_shared::ProviderId;

use super::proxy_handler::header;

/// Claude Code's per-request hint headers.
pub(super) struct Meta {
    pub(super) class: String,
    pub(super) session: String,
    pub(super) prompt_id: Option<String>,
}

impl Meta {
    pub(super) fn from_headers(h: &HeaderMap) -> Self {
        Self {
            class: header(h, "x-claude-code-request-class").unwrap_or("main").to_string(),
            session: header(h, "x-claude-code-session-id").unwrap_or("default").to_string(),
            prompt_id: header(h, "x-claude-code-prompt-id").map(str::to_string),
        }
    }
}

/// A routed request: the real model, and the turn's decision for the usage log.
pub(super) struct Picked {
    pub(super) model: &'static str,
    pub(super) auxiliary_one_shot: bool,
    pub(super) new_turn: bool,
    pub(super) decision: Option<Value>,
}

/// The real model for a `kael` (or `jev-code`) request, or None to forward it untouched.
pub(super) async fn choose_model(app: &App, meta: &Meta, req: &Value) -> Option<Picked> {
    if !is_alias(req.get("model")?.as_str()?) {
        return None;
    }
    let (class, session_id, prompt_id) = (meta.class.as_str(), meta.session.clone(), meta.prompt_id.clone());
    let mut sessions = app.sessions.lock().await;
    let st = sessions.entry(&session_id, &app.turns_path);
    let same_turn = |st: &SessionState| Picked {
        model: st.model.unwrap_or(MODEL_MID),
        auxiliary_one_shot: false,
        new_turn: false,
        decision: st.decision.clone(),
    };

    if class == "auxiliary" {
        let fork = req.get("tools").and_then(Value::as_array).is_some_and(|t| !t.is_empty());
        return Some(if fork { same_turn(st) } else { Picked { model: MODEL_CHEAP, auxiliary_one_shot: true, new_turn: false, decision: None } });
    }
    if class == "subagent" {
        return Some(Picked { model: MODEL_MID, auxiliary_one_shot: false, new_turn: false, decision: None });
    }
    if class != "main" {
        return Some(same_turn(st));
    }

    let prompt = last_user_prompt(req);
    let new_turn = match (&prompt_id, &st.prompt_id) {
        (Some(p), Some(prev)) => p != prev,
        (Some(_), None) => true,
        (None, _) => prompt.is_some(),
    };
    if !new_turn || prompt.is_none() {
        return Some(same_turn(st));
    }
    let prompt = prompt.unwrap();
    if is_harness_message(&prompt) {
        return Some(same_turn(st));
    }
    let Some(words) = user_words(&prompt) else {
        return Some(same_turn(st));
    };
    let orch_check = st.orch_check.take();
    let asked = if PromptRoute::enabled(env_file::lookup("JEV_PROMPT_ROUTE").as_deref()) {
        RouteIntent::of_message(PromptRoute::read(&strip_orchestrate_block(&words)))
    } else {
        RouteIntent::default()
    };
    let asked_words = (!asked.clauses().is_empty()).then(|| asked.clauses().join("; "));
    if let Some(tier) = asked_tier(&asked) {
        let model = TIERS[tier];
        st.prompt_id = prompt_id.clone();
        st.orch_planner = is_orchestrated(req).then_some(model);
        st.model = Some(model);
        let route = route_of(st, ASKED_RULE, &[]);
        let decision = json!({ "tier": tier, "reason": asked_words, "confident": true, "asked": true, "orchestrated": st.orch_planner.is_some(), "orchestrate": orch_check, "route": route });
        st.decision = Some(decision.clone());
        log_decision(app, &session_id, prompt_id.as_deref(), model, &decision, &strip_orchestrate_block(&prompt));
        return Some(Picked { model, auxiliary_one_shot: false, new_turn: true, decision: Some(decision) });
    }
    if is_orchestrated(req) {
        let planner = orch_check
            .as_ref()
            .and_then(|c| c["planner"].as_str())
            .map(|p| if p == MODEL_TOP { MODEL_TOP } else { app.orch.planner })
            .unwrap_or(app.orch.planner);
        if planner == MODEL_TOP {
            st.sticky.tier = Some(3);
        } else if find(ProviderId::Claude, planner).is_some_and(|m| m.tier == Tier::Top) {
            st.sticky.tier = Some(2); // any Opus: ORCH_PLANNER may still name an older one
        }
        st.prompt_id = prompt_id.clone();
        st.orch_planner = Some(planner);
        st.model = Some(planner);
        let route = route_of(st, ORCHESTRATED_RULE, &[]);
        let decision = json!({ "tier": null, "reason": "orchestrate", "orchestrated": true, "confident": true, "orchestrate": orch_check, "route": route });
        st.decision = Some(decision.clone());
        let prompt = strip_orchestrate_block(&prompt);
        log_decision(app, &session_id, prompt_id.as_deref(), planner, &decision, &prompt);
        return Some(Picked { model: planner, auxiliary_one_shot: false, new_turn: true, decision: Some(decision) });
    }
    let context = recent_context(req);
    let fallback = st.sticky.tier.unwrap_or(1);
    drop(sessions); // don't hold the lock across the Jev call

    let want = app.router.code_want(&words, &context, fallback).await;
    let mut sessions = app.sessions.lock().await;
    let st = sessions.entry(&session_id, &app.turns_path);
    let (tier, reason, rule) = st.sticky.decide_with_rule(&want, app.downgrade_after);
    st.sticky.tier = Some(tier);
    let allowed = allowed_tier(&asked, tier);
    let route = route_of(st, rule.as_str(), if allowed != tier { &[ASKED_RULE] } else { &[] });
    let reason = match asked_words.filter(|_| allowed != tier) {
        Some(asked) => format!("{reason}; {asked}"),
        None => reason,
    };
    let tier = allowed;
    st.prompt_id = prompt_id.clone();
    st.orch_planner = None;
    st.model = Some(TIERS[tier]);
    let decision = json!({ "tier": tier, "reason": reason, "confident": want.confident, "signals": want.signals.to_json(), "orchestrate": orch_check, "route": route });
    st.decision = Some(decision.clone());
    log_decision(app, &session_id, prompt_id.as_deref(), TIERS[tier], &decision, &words);
    Some(Picked { model: TIERS[tier], auxiliary_one_shot: false, new_turn: true, decision: Some(decision) })
}

/// The rule of a turn whose tier the message asked for ("use opus").
const ASKED_RULE: &str = "asked";

/// The rule of a turn the orchestrate mod planned: the planner model takes it.
const ORCHESTRATED_RULE: &str = "orchestrated";

/// The turn's route record: the rule that picked its tier, what else bent it, and the account's
/// quota as the last response reported it.
fn route_of(st: &SessionState, rule: &str, shaped_by: &[&str]) -> Value {
    route_json(&RouteNote {
        rule: rule.to_string(),
        shaped_by: shaped_by.iter().map(|s| (*s).to_string()).collect(),
        quota: st.tracking.turns.quota.seen(),
        ..RouteNote::default()
    })
}

fn log_decision(app: &App, session: &str, prompt_id: Option<&str>, model: &str, decision: &Value, prompt: &str) {
    eprintln!("[route] {model} — {}", decision["reason"].as_str().unwrap_or(""));
    let Some(path) = &app.log_path else { return };
    log::append(
        path,
        &json!({
            "ts": log::now_ms() / 1000, "session": session, "prompt_id": prompt_id, "model": model,
            "reason": decision["reason"], "signals": decision["signals"], "route": decision["route"],
            "prompt": prompt.chars().take(200).collect::<String>(),
        }),
    );
}
