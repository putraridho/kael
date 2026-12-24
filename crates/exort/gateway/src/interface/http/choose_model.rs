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
use kael_shared::domain::redact::redact;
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
        st.sticky.set_tier(tier);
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
            st.sticky.set_tier(3);
        } else if find(ProviderId::Claude, planner).is_some_and(|m| m.tier == Tier::Top) {
            st.sticky.set_tier(2);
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
    drop(sessions);

    let want = app.router.code_want(&words, &context, 1).await;
    let mut sessions = app.sessions.lock().await;
    let st = sessions.entry(&session_id, &app.turns_path);
    let (tier, reason, rule) = st.sticky.decide_with_rule(&want, app.downgrade_after);
    let allowed = allowed_tier(&asked, tier);
    let route = route_of(st, rule.as_str(), if allowed != tier { &[ASKED_RULE] } else { &[] });
    let reason = match asked_words.filter(|_| allowed != tier) {
        Some(asked) => format!("{reason}; {asked}"),
        None => reason,
    };
    if allowed != tier {
        st.sticky.set_tier(allowed);
    } else {
        st.sticky.tier = Some(tier);
    }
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
    let redacted = redact(prompt);
    log::append(
        path,
        &json!({
            "ts": log::now_ms() / 1000, "session": session, "prompt_id": prompt_id, "model": model,
            "reason": decision["reason"], "signals": decision["signals"], "route": decision["route"],
            "prompt": redacted.chars().take(200).collect::<String>(),
        }),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use tokio::sync::Mutex;
    use kael_catalog::domain::model_table::MODEL_STRONG;
    use kael_judgment::application::judge::Router;
    use kael_judgment::domain::thresholds::{CODE_STRONG_THRESHOLD, TOP_THRESHOLD};
    use kael_judgment::infrastructure::typesafe_http::TypeSafe;
    use crate::application::app_state::Orch;
    use crate::application::session_state::Sessions;

    fn offline_app(dir: &std::path::Path) -> App {
        let log_path = Some(dir.join("gateway.jsonl").to_string_lossy().into_owned());
        let turns_path = Some(dir.join("turns.jsonl").to_string_lossy().into_owned());
        App {
            kept_here: Box::new(|_| None),
            router: Router::new(TypeSafe::unconfigured(), 1.0)
                .with_strong_threshold(CODE_STRONG_THRESHOLD)
                .with_top_threshold(Some(TOP_THRESHOLD)),
            http: reqwest::Client::new(),
            upstream: "http://127.0.0.1:1".into(),
            downgrade_after: 2,
            sessions: Mutex::new(Sessions::new(Arc::new(kael_shared::infrastructure::system_host::SystemHost))),
            auxiliary_cooldown: Mutex::default(),
            log_path,
            usage_path: None,
            turns_path,
            orch: Orch { cutoff: 0.5, planner: MODEL_STRONG, planner_pinned: false, require_opus: true, log_path: None },
        }
    }

    fn turn_req(prompt: &str) -> Value {
        json!({ "model": "kael", "messages": [{ "role": "user", "content": prompt }] })
    }

    fn meta(session: &str, pid: &str) -> Meta {
        Meta { class: "main".into(), session: session.into(), prompt_id: Some(pid.into()) }
    }

    #[tokio::test]
    async fn offline_session_downgrades_from_opus_after_security_turn() {
        let dir = std::env::temp_dir().join(format!("kael-choose-offline-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let app = offline_app(&dir);

        let p1 = choose_model(&app, &meta("s1", "p1"), &turn_req("rotate the JWT signing key and hash passwords with argon2")).await.unwrap();
        assert_eq!(p1.model, MODEL_STRONG);

        let p2 = choose_model(&app, &meta("s1", "p2"), &turn_req("make the button blue")).await.unwrap();
        assert_eq!(p2.model, MODEL_STRONG);

        let p3 = choose_model(&app, &meta("s1", "p3"), &turn_req("add a loading state to the checkout button component")).await.unwrap();
        assert_eq!(p3.model, MODEL_MID, "downgrades back to Sonnet after downgrade_after offline everyday turns");

        let p4 = choose_model(&app, &meta("s2", "p1"), &turn_req("hash passwords with bcrypt")).await.unwrap();
        assert_eq!(p4.model, MODEL_STRONG);
        for i in 2..=5 {
            let p = choose_model(&app, &meta("s2", &format!("p{i}")), &turn_req("the numbers on the quarterly dashboard look off compared with last month somehow")).await.unwrap();
            if i == 5 {
                assert_eq!(p.model, MODEL_MID, "unclear turns also step down after MAX_HOLD when offline");
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn inline_model_ask_updates_sticky_tier() {
        let dir = std::env::temp_dir().join(format!("kael-choose-asked-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let app = offline_app(&dir);

        let p1 = choose_model(&app, &meta("s", "p1"), &turn_req("use opus to inspect this")).await.unwrap();
        assert_eq!(p1.model, MODEL_STRONG);
        assert_eq!(app.sessions.lock().await.get("s").unwrap().sticky.tier, Some(2));

        let p2 = choose_model(&app, &meta("s", "p2"), &turn_req("use sonnet for this")).await.unwrap();
        assert_eq!(p2.model, MODEL_MID);
        assert_eq!(app.sessions.lock().await.get("s").unwrap().sticky.tier, Some(1));

        let p3 = choose_model(&app, &meta("s", "p3"), &turn_req("now make the button blue")).await.unwrap();
        assert_eq!(p3.model, MODEL_MID);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn gateway_log_redacts_secrets_before_truncation() {
        let dir = std::env::temp_dir().join(format!("kael-choose-redact-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let app = offline_app(&dir);

        let prefix = "x".repeat(190);
        let secret = "sk-ant-api03-abcdefghijklmnopqrstuvwxyz0123456789";
        let prompt = format!("{prefix} {secret}");
        let _ = choose_model(&app, &meta("s-sec", "p1"), &turn_req(&prompt)).await.unwrap();

        let logged = std::fs::read_to_string(dir.join("gateway.jsonl")).unwrap();
        assert!(!logged.contains("sk-ant-api03"), "{logged}");
        assert!(logged.contains("[REDACTED]") || logged.contains("[REDACT"), "{logged}");
        let row: Value = serde_json::from_str(logged.trim()).unwrap();
        assert!(row["prompt"].as_str().unwrap().chars().count() <= 200);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
