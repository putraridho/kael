//! The plan's usage page, asked at a provider check whether the key has the plan, after a limit for
//! the time that limit ends, and after a refused key whether the key is what OpenCode refused.

use std::future::Future;
use std::pin::Pin;

use kael_backend::TurnError;
use kael_catalog::domain::opencode_go::{key, ADDRESS};
use kael_shared::infrastructure::env_file as envfile;
use serde::Deserialize;

use crate::domain::opencode_go::{asks_usage, says_no_plan, settle as settled, without_key, as_the_plan_says, Meter, Usage};
use crate::infrastructure::clock_facts::parse_iso8601_with_offset;

#[derive(Deserialize)]
struct Page {
    usage: Windows,
}

#[derive(Deserialize)]
struct Windows {
    rolling: Option<Window>,
    weekly: Option<Window>,
    monthly: Option<Window>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Window {
    status: String,
    resets_at: Option<String>,
}

fn parse(body: &str) -> Usage {
    let Ok(Page { usage }) = serde_json::from_str::<Page>(body) else { return Usage::Unknown };
    let windows = [usage.rolling, usage.weekly, usage.monthly].into_iter().flatten();
    let meters: Vec<Meter> = windows
        .map(|w| Meter { used_up: w.status == "rate-limited", resets_at: w.resets_at.as_deref().and_then(parse_iso8601_with_offset) })
        .collect();
    if meters.is_empty() { Usage::Unknown } else { Usage::Meters(meters) }
}

/// What the plan at `address` says is used, with `key`.
pub async fn fetch_from(address: &str, key: &str) -> Usage {
    let Some(client) = super::client() else { return Usage::Unknown };
    let Ok(response) = client.get(format!("{address}/v1/usage")).bearer_auth(key).send().await else { return Usage::Unknown };
    let status = response.status().as_u16();
    let body = response.text().await.unwrap_or_default();
    match status {
        200 => parse(&body),
        401 => Usage::BadKey,
        403 if says_no_plan(&body) => Usage::NoPlan,
        _ => Usage::Unknown,
    }
}

/// The [`kael_backend::infrastructure::claude::claude_cli::Settle`] of Go turns.
pub fn settle(error: TurnError) -> Pin<Box<dyn Future<Output = TurnError> + Send>> {
    Box::pin(async move {
        let now_s = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        settle_at(ADDRESS, key(&envfile::lookup), error, now_s).await
    })
}

async fn settle_at(address: &str, key: Option<String>, error: TurnError, now_s: u64) -> TurnError {
    let Some(key) = key else { return as_the_plan_says(error) };
    let error = as_the_plan_says(without_key(error, &key));
    if !asks_usage(&error) {
        return error;
    }
    settled(error, &fetch_from(address, &key).await, now_s)
}

#[cfg(test)]
mod tests {
    use super::super::answering;
    use super::*;
    use kael_backend::ErrorKind;

    const PAGE: &str = r#"{"usage":{"rolling":{"status":"rate-limited","percent":100,"resetsAt":"2026-12-25T14:00:00.000Z"},"weekly":{"status":"ok","percent":61,"resetsAt":"2026-12-28T00:00:00.000Z"},"monthly":{"status":"ok","percent":30,"resetsAt":null}}}"#;
    const NO_PLAN: &str = r#"{"type":"error","error":{"type":"EntitlementError","message":"OpenCode Go subscription required."}}"#;

    #[tokio::test]
    async fn the_page_is_asked_with_the_key_and_its_meters_are_read() {
        let (address, got) = answering(&[("/v1/usage", "200 OK", PAGE)]).await;
        let usage = fetch_from(&address, "oc_sk_test").await;
        let meter = |used_up, resets_at| Meter { used_up, resets_at };
        assert_eq!(usage, Usage::Meters(vec![meter(true, Some(1_798_207_200)), meter(false, Some(1_798_416_000)), meter(false, None)]));
        let request = got.lock().unwrap()[0].clone();
        assert!(request.contains("authorization: bearer oc_sk_test"), "{request}");
        assert!(request.contains("user-agent: kael/"), "{request}");
    }

    #[tokio::test]
    async fn no_plan_a_bad_key_and_no_answer_are_told_apart() {
        for (status, body, want) in [
            ("403 Forbidden", NO_PLAN, Usage::NoPlan),
            ("403 Forbidden", "{}", Usage::Unknown),
            ("403 Forbidden", "<html><title>Attention Required! | Cloudflare</title></html>", Usage::Unknown),
            ("401 Unauthorized", "{}", Usage::BadKey),
            ("500 Oops", NO_PLAN, Usage::Unknown),
            ("200 OK", "<html>", Usage::Unknown),
            ("200 OK", r#"{"usage":{}}"#, Usage::Unknown),
        ] {
            let (address, _) = answering(&[("/v1/usage", status, body)]).await;
            assert_eq!(fetch_from(&address, "k").await, want, "{status} {body}");
        }
        assert_eq!(fetch_from("http://127.0.0.1:9", "k").await, Usage::Unknown);
    }

    #[tokio::test]
    async fn a_limit_ends_when_the_page_says_and_nothing_else_asks_it() {
        let (address, got) = answering(&[("/v1/usage", "200 OK", PAGE)]).await;
        let settle = |kind, message: &str| settle_at(&address, Some("oc_sk_test".into()), TurnError::new(kind, message), 1_798_200_000);
        let limit = settle(ErrorKind::Quota { resets_at: None }, "429 Go usage limit exceeded for oc_sk_test").await;
        assert_eq!(limit, TurnError::new(ErrorKind::Quota { resets_at: Some("in 2h".into()) }, "429 Go usage limit exceeded for [key]"));
        assert_eq!(got.lock().unwrap().len(), 1);

        let no_plan = settle(ErrorKind::Denied, "403 OpenCode Go subscription required.").await;
        assert_eq!(no_plan.kind, ErrorKind::PlanExcluded);
        let other = settle(ErrorKind::Other, "500 oops oc_sk_test").await;
        assert_eq!(other, TurnError::new(ErrorKind::Other, "500 oops [key]"));
        assert_eq!(got.lock().unwrap().len(), 1, "only a limit or a refused key asks the page");
    }
}
