//! The catch-all route: forwards every request to Anthropic, swapping in the routed model
//! for `kael` (or `jev-code`) and streaming the response back unchanged while the usage tap reads it.

use std::sync::Arc;
use std::time::Instant;

use anyhow::{Context, Result};
use axum::body::{to_bytes, Body, Bytes};
use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderName, Method, Response, StatusCode};
use futures_util::StreamExt as _;
use serde_json::{json, Value};

use kael_catalog::domain::model_table::MODEL_CHEAP;
use crate::application::app_state::App;
use crate::application::turns::Turns;
use crate::application::usage_tap::UsageTap;
use crate::domain::request_signals::project_of;
use crate::domain::model_reroute::reroute_to;
use crate::infrastructure::anthropic_wire::{set_model, set_model_in_json};
use crate::infrastructure::auxiliary_cooldown::retry_after;
use crate::infrastructure::haiku_adaptation::haiku_body;
use crate::infrastructure::prefix_fingerprint::observe_request;
use crate::infrastructure::prompt_text::{last_user_prompt, recent_context};
use crate::infrastructure::request_signals::{find_cwd, request_params};
use kael_shared::infrastructure::jsonl_log as log;

use super::choose_model::{choose_model, Meta};
use super::kept_here;
use super::upstream::{error_chain, send_upstream, SKIP_HEADERS};

pub(super) const MAX_BODY: usize = 64 * 1024 * 1024;

pub(super) async fn proxy(State(app): State<Arc<App>>, req: Request) -> Response<Body> {
    match forward(&app, req).await {
        Ok(r) => r,
        Err(e) => {
            let body = json!({"type": "error", "error": {"type": "api_error", "message": format!("kael-gateway: {e:#}")}});
            Response::builder()
                .status(StatusCode::BAD_GATEWAY)
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap()
        }
    }
}

pub(super) async fn forward(app: &Arc<App>, req: Request) -> Result<Response<Body>> {
    let (parts, body) = req.into_parts();
    let path_q = parts.uri.path_and_query().map(|p| p.as_str().to_string()).unwrap_or_else(|| "/".into());
    let mut bytes = to_bytes(body, MAX_BODY).await.context("read request body")?;
    let started = Instant::now();
    let ts_ms = log::now_ms();
    let json: Option<Value> = serde_json::from_slice(&bytes).ok();
    if let Some(why) = kept_here::why(app, &parts.headers, header(&parts.headers, "x-claude-code-session-id"), json.as_ref()).await {
        return kept_here::refused(&why);
    }

    let mut tap = None;
    let mut for_haiku = false;
    let mut reroute_base: Option<(Bytes, &'static str, bool)> = None;
    let mut auxiliary_model = None;
    let mut auxiliary_cooldown = None;
    if should_route_messages(&parts.method, parts.uri.path(), &parts.headers) {
        let meta = Meta::from_headers(&parts.headers);
        let tracking = app.sessions.lock().await.entry(&meta.session, &app.turns_path).tracking.clone();
        let requested = json.as_ref().and_then(|j| j.get("model")).and_then(Value::as_str).unwrap_or("").to_string();
        if let Some(j) = &json {
            let prompt = last_user_prompt(j);
            let new_turn = tracking.turns.observe(&meta.session, meta.prompt_id.as_deref(), &meta.class, || find_cwd(j), &requested, prompt.as_deref(), ts_ms);
            if let (true, Some(prev), Some(pid), Some(prompt)) = (correction_check_enabled(), new_turn.and_then(|n| n.prev_prompt), &meta.prompt_id, prompt) {
                tracking.turns.begin_check(&meta.session, pid);
                spawn_outcome_check(app, tracking.turns.clone(), meta.session.clone(), pid.clone(), prompt, prev, recent_context(j));
            }
        }
        let mut picked = match &json {
            Some(j) => choose_model(app, &meta, j).await,
            None => None,
        };
        if let Some(picked) = picked.as_mut().filter(|picked| picked.auxiliary_one_shot) {
            let cooldown = app.auxiliary_cooldown.lock().await;
            picked.model = match cooldown.select(Instant::now()) {
                Ok(model) => model,
                Err(remaining) => {
                    return Ok(Response::builder()
                        .status(StatusCode::TOO_MANY_REQUESTS)
                        .header("content-type", "application/json")
                        .header("retry-after", remaining.as_secs_f64().ceil().max(1.0).to_string())
                        .body(Body::from(json!({ "type": "error", "error": { "type": "rate_limit_error", "message": "Auxiliary models are temporarily cooling down after HTTP 429 responses" } }).to_string()))?);
                }
            };
            auxiliary_model = Some(picked.model);
            auxiliary_cooldown = Some(cooldown);
        }
        if let (Some(p), Some(pid)) = (&picked, &meta.prompt_id) {
            if let (true, Some(d)) = (p.new_turn, &p.decision) {
                tracking.turns.set_decision(&meta.session, pid, d.clone());
            }
        }
        let model = picked.as_ref().map(|p| p.model.to_string()).unwrap_or_else(|| requested.clone());
        let orch_planner = app.sessions.lock().await.get(&meta.session).and_then(|s| s.orch_planner);
        if let Some(p) = &picked {
            reroute_base = Some((bytes.clone(), p.model, p.auxiliary_one_shot));
            for_haiku = p.model == MODEL_CHEAP && json.is_some();
            if !for_haiku {
                bytes = set_model_in_json(&bytes, p.model);
            }
        }
        tap = app.usage_path.clone().map(|path| {
            let j = json.as_ref();
            let cwd = tracking.turns.cwd(&meta.session).or_else(|| j.and_then(find_cwd));
            UsageTap::new(
                path,
                started,
                json!({
                    "ts_ms": ts_ms, "session": meta.session, "prompt_id": meta.prompt_id, "class": meta.class,
                    "cwd": cwd, "project": cwd.as_deref().map(project_of),
                    "requested_model": requested, "model": model, "routed": picked.is_some(), "orch_planner": orch_planner,
                    "new_turn": picked.as_ref().is_some_and(|p| p.new_turn), "adapted": for_haiku,
                    "decision": picked.as_ref().and_then(|p| p.decision.clone()),
                    "stream": j.and_then(|j| j.get("stream")).and_then(Value::as_bool).unwrap_or(false),
                    "params": j.map(request_params),
                    "beta": header(&parts.headers, "anthropic-beta"),
                    "client": header(&parts.headers, "user-agent"),
                    "messages": j.and_then(|j| j.get("messages")).and_then(Value::as_array).map(Vec::len),
                    "tools": j.and_then(|j| j.get("tools")).and_then(Value::as_array).map(Vec::len),
                    "prefix": j.map(|j| observe_request(&tracking.prefix, &meta.session, prefix_class(&meta.class), j)),
                }),
                tracking.turns.clone(),
                meta.session.clone(),
                meta.prompt_id.clone(),
                meta.class.clone(),
            )
        });
        if let (true, Some(j)) = (for_haiku, json) {
            bytes = haiku_body(j, MODEL_CHEAP, bytes.len()).map(Bytes::from).unwrap_or_else(|_| set_model(&bytes, MODEL_CHEAP));
        }
        if let Some(t) = &mut tap {
            t.set("req_bytes", json!(bytes.len()));
        }
    }

    let logged = tap.is_some();
    let (sent, retries) = send_upstream(app, &parts, &path_q, &bytes, for_haiku, logged).await;
    if let (Some(t), true) = (&mut tap, retries > 0) {
        t.set("retries", json!(retries));
    }
    let mut resp = match sent {
        Ok(r) => r,
        Err(e) => {
            let chain = error_chain(&e);
            eprintln!("[warn] upstream unreachable after {retries} retries: {chain}");
            if let Some(t) = &mut tap {
                t.error = Some(json!({ "type": "gateway_upstream", "message": chain }));
            }
            return Err(anyhow::Error::new(e).context("upstream request failed"));
        }
    };
    if resp.status() == StatusCode::TOO_MANY_REQUESTS {
        if let (Some(model), Some(cooldown)) = (auxiliary_model, &mut auxiliary_cooldown) {
            cooldown.reject_rate_limited(model, retry_after(resp.headers()), Instant::now());
        }
    }
    let status = resp.status().as_u16();
    let reroute = reroute_base
        .and_then(|(base, from, auxiliary)| reroute_to(from, status, auxiliary).map(|to| (base, from, to)))
        .filter(|(_, _, to)| auxiliary_cooldown.as_ref().is_none_or(|cooldown| cooldown.available(to, Instant::now())));
    if let Some((base, from, to)) = reroute {
        let retry = set_model_in_json(&base, to);
        let body = resp.bytes().await.unwrap_or_default();
        let msg = serde_json::from_slice::<Value>(&body).ok().and_then(|v| v["error"]["message"].as_str().map(str::to_string)).unwrap_or_default();
        eprintln!("[warn] rerouted from {from} to {to}: {from} could not serve the request ({status}: {msg})");
        if let Some(t) = &mut tap {
            t.set("fallback_from", json!({ "model": from, "status": status, "error": msg }));
            t.set("model", json!(to));
            t.set("adapted", json!(false));
        }
        resp = match send_upstream(app, &parts, &path_q, &retry, false, logged).await.0 {
            Ok(r) => r,
            Err(e) => {
                let chain = error_chain(&e);
                if let Some(t) = &mut tap {
                    t.error = Some(json!({ "type": "gateway_upstream", "message": chain }));
                }
                return Err(anyhow::Error::new(e).context("upstream request failed"));
            }
        };
        if resp.status() == StatusCode::TOO_MANY_REQUESTS {
            if let Some(cooldown) = &mut auxiliary_cooldown {
                cooldown.reject_rate_limited(to, retry_after(resp.headers()), Instant::now());
            }
        }
    }
    drop(auxiliary_cooldown);

    let mut out = Response::builder().status(resp.status().as_u16());
    for (k, v) in resp.headers().iter() {
        if !SKIP_HEADERS.contains(&k.as_str()) {
            out = out.header(HeaderName::from_bytes(k.as_str().as_bytes())?, v.as_bytes());
        }
    }
    if let Some(t) = &mut tap {
        t.start_response(resp.status().as_u16(), resp.headers());
    }
    let stream = resp.bytes_stream();
    let body = match tap {
        Some(mut t) => {
            Body::from_stream(stream.map(move |chunk| {
                match &chunk {
                    Ok(c) => t.feed(c),
                    Err(e) => t.error = Some(json!({ "type": "gateway_stream", "message": e.to_string() })),
                }
                chunk
            }))
        }
        None => Body::from_stream(stream),
    };
    Ok(out.body(body)?)
}

/// The class a request counts under for the cache-break diagnostics.
fn prefix_class(class: &str) -> &str {
    match class {
        "main" | "auxiliary" | "subagent" => class,
        _ => "other",
    }
}

/// The LLM-judged `correction_p` is opt-in (`JEV_CORRECTION_CHECK=1`): on 276 logged
/// turns it did not correlate with aborts, quick follow-ups or model switches, so it
/// is not worth a classifier call per turn until it is validated against real labels.
fn correction_check_enabled() -> bool {
    std::env::var("JEV_CORRECTION_CHECK").is_ok_and(|v| v == "1")
}

/// Background: ask Jev whether the user's new prompt reacts to the last answer as
/// wrong or incomplete. The result lands in the turn's `followup.correction_p`; the
/// turn row waits for it. Never delays or affects routing.
fn spawn_outcome_check(app: &Arc<App>, turns: Arc<Turns>, session: String, prompt_id: String, prompt: String, prev_prompt: String, prev_answer: String) {
    let app = app.clone();
    tokio::spawn(async move {
        let check = app.router.is_correction(&prompt, &prev_prompt, &prev_answer);
        let p = tokio::time::timeout(std::time::Duration::from_secs(20), check).await.ok().and_then(Result::ok);
        turns.finish_check(&session, &prompt_id, "correction_p", p.map(|p| json!(p)));
    });
}

fn has_credentials(headers: &HeaderMap) -> bool {
    headers.contains_key("x-api-key") || headers.contains_key("authorization")
}

fn should_route_messages(method: &Method, path: &str, headers: &HeaderMap) -> bool {
    *method == Method::POST && path == "/v1/messages" && has_credentials(headers)
}

pub(super) fn header<'a>(h: &'a HeaderMap, name: &str) -> Option<&'a str> {
    h.get(name).and_then(|v| v.to_str().ok())
}

#[cfg(test)]
pub(super) mod tests {
    use kael_catalog::domain::model_table::MODEL_MID;
    use super::*;

    #[test]
    fn unauthenticated_messages_skip_routing_and_tracking() {
        let mut headers = HeaderMap::new();
        assert!(!should_route_messages(&Method::POST, "/v1/messages", &headers));
        headers.insert("x-api-key", "key".parse().unwrap());
        assert!(should_route_messages(&Method::POST, "/v1/messages", &headers));
        assert!(!should_route_messages(&Method::GET, "/v1/messages", &headers));
        assert!(!should_route_messages(&Method::POST, "/kael/worker", &headers));
        assert!(!should_route_messages(&Method::POST, "/jev/worker", &headers));
        headers.remove("x-api-key");
        headers.insert("authorization", "Bearer token".parse().unwrap());
        assert!(should_route_messages(&Method::POST, "/v1/messages", &headers));
    }

    /// A realistic ~2 MB Claude Code request: system prompt with the project directory,
    /// 40 tools with schemas, 300 messages of tool calls and results, a reminder-laden prompt.
    pub(in crate::interface::http) fn big_request() -> Vec<u8> {
        let filler = |n: usize, seed: usize| (0..n).map(|i| format!("line {seed}-{i}: fn main() {{ println!(\"héllo \\\"q\\\"\"); }}\n")).collect::<String>();
        let tools: Vec<Value> = (0..40).map(|i| json!({"name": format!("Tool{i}"), "description": filler(20, i), "input_schema": {"type": "object", "properties": {"a": {"type": "string", "description": filler(5, i)}}}})).collect();
        let mut messages = vec![json!({"role": "user", "content": [{"type": "text", "text": "<system-reminder>ctx</system-reminder>\nfix the upload route"}]})];
        for i in 0..150 {
            messages.push(json!({"role": "assistant", "content": [{"type": "text", "text": "Let me look."}, {"type": "tool_use", "id": format!("t{i}"), "name": "Read", "input": {"file_path": format!("/src/f{i}.rs")}}]}));
            messages.push(json!({"role": "user", "content": [{"type": "tool_result", "tool_use_id": format!("t{i}"), "content": filler(160, i)}]}));
        }
        messages.push(json!({"role": "system", "content": "mid-conversation note"}));
        messages.push(json!({"role": "user", "content": [{"type": "text", "text": "<system-reminder>todo list</system-reminder>"}, {"type": "text", "text": "now add a test for it"}]}));
        let req = json!({
            "model": "jev-code", "max_tokens": 32000, "stream": true, "temperature": 1,
            "thinking": {"type": "adaptive"}, "context_management": {"edits": [{"type": "clear_thinking_20251015", "keep": "all"}]},
            "output_config": {"effort": "high"}, "metadata": {"user_id": "u"},
            "system": [{"type": "text", "text": "You are Claude Code."}, {"type": "text", "text": format!("{}\n# Environment\n - Primary working directory: /home/u/app\n", filler(300, 0)), "cache_control": {"type": "ephemeral"}}],
            "tools": tools, "messages": messages,
        });
        let body = serde_json::to_string(&req).unwrap().replacen(",\"model\":\"jev-code\"", "", 1);
        format!("{{\"model\":\"jev-code\",{}", &body[1..]).into_bytes()
    }

    /// `cargo test --release -p kael-gateway bench_forward_body -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn bench_forward_body() {
        let bytes = Bytes::from(big_request());
        let best = |name: &str, f: &mut dyn FnMut()| {
            let mut best = std::time::Duration::MAX;
            for _ in 0..20 {
                let t = Instant::now();
                f();
                best = best.min(t.elapsed());
            }
            eprintln!("{name:<28} {best:?}");
        };
        eprintln!("request bytes: {}", bytes.len());
        let json: Value = serde_json::from_slice(&bytes).unwrap();
        best("parse Value", &mut || drop(std::hint::black_box(serde_json::from_slice::<Value>(&bytes).unwrap())));
        best("last_user_prompt", &mut || drop(std::hint::black_box(last_user_prompt(&json))));
        best("recent_context", &mut || drop(std::hint::black_box(recent_context(&json))));
        best("find_cwd", &mut || drop(std::hint::black_box(find_cwd(&json))));
        best("request_params", &mut || drop(std::hint::black_box(request_params(&json))));
        best("set_model x2", &mut || {
            std::hint::black_box(set_model(&bytes, MODEL_MID));
            std::hint::black_box(set_model(&bytes, MODEL_CHEAP));
        });
        let old_set_model = |m: &str| {
            let needle = "\"model\":\"jev-code\"";
            let text = String::from_utf8_lossy(&bytes);
            let i = text.find(needle).unwrap();
            let mut out = String::with_capacity(text.len());
            out.push_str(&text[..i]);
            out.push_str(&format!("\"model\":\"{m}\""));
            out.push_str(&text[i + needle.len()..]);
            Bytes::from(out)
        };
        best("set_model_in_json x2", &mut || {
            std::hint::black_box(set_model_in_json(&bytes, MODEL_MID));
            std::hint::black_box(set_model_in_json(&bytes, MODEL_CHEAP));
        });
        best("OLD set_model x2", &mut || {
            std::hint::black_box(old_set_model(MODEL_MID));
            std::hint::black_box(old_set_model(MODEL_CHEAP));
        });
        best("plain copy", &mut || drop(std::hint::black_box(bytes.to_vec())));
        best("OLD haiku path total", &mut || {
            let routed = old_set_model(MODEL_CHEAP);
            let mut adapted = json.clone();
            adapted["model"] = Value::String(MODEL_CHEAP.into());
            crate::infrastructure::haiku_adaptation::adapt_for_haiku(&mut adapted);
            drop(std::hint::black_box(serde_json::to_vec(&adapted).map(Bytes::from).unwrap_or(routed)));
        });
        let mut best_body = std::time::Duration::MAX;
        for _ in 0..20 {
            let owned = json.clone();
            let t = Instant::now();
            drop(std::hint::black_box(haiku_body(owned, MODEL_CHEAP, bytes.len()).map(Bytes::from)));
            best_body = best_body.min(t.elapsed());
        }
        eprintln!("{:<28} {best_body:?}", "haiku path total");
    }
}
