//! The plan's usage page, asked after a limit for the time that limit ends.

use std::future::Future;
use std::pin::Pin;

use kael_backend::TurnError;
use kael_catalog::domain::opencode_go::{key, ADDRESS};
use kael_shared::infrastructure::env_file as envfile;
use serde::Deserialize;

use crate::domain::opencode_go::{asks_usage, settle as settled, without_key, without_plan, Meter, Usage};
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
    match response.status().as_u16() {
        200 => response.text().await.map_or(Usage::Unknown, |body| parse(&body)),
        403 => Usage::NoPlan,
        _ => Usage::Unknown,
    }
}

/// The [`kael_backend::infrastructure::claude::claude_cli::Settle`] of Go turns.
pub fn settle(error: TurnError) -> Pin<Box<dyn Future<Output = TurnError> + Send>> {
    Box::pin(async move {
        let Some(key) = key(&envfile::lookup) else { return without_plan(error) };
        let error = without_plan(without_key(error, &key));
        if !asks_usage(&error) {
            return error;
        }
        let usage = fetch_from(ADDRESS, &key).await;
        let now_s = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        settled(error, &usage, now_s)
    })
}

#[cfg(test)]
mod tests {
    use super::super::answering;
    use super::*;

    const PAGE: &str = r#"{"usage":{"rolling":{"status":"rate-limited","percent":100,"resetsAt":"2026-12-25T14:00:00.000Z"},"weekly":{"status":"ok","percent":61,"resetsAt":"2026-12-28T00:00:00.000Z"},"monthly":{"status":"ok","percent":30,"resetsAt":null}}}"#;

    #[tokio::test]
    async fn the_page_is_asked_with_the_key_and_its_meters_are_read() {
        let (address, got) = answering("200 OK", PAGE).await;
        let usage = fetch_from(&address, "oc_sk_test").await;
        let meter = |used_up, resets_at| Meter { used_up, resets_at };
        assert_eq!(usage, Usage::Meters(vec![meter(true, Some(1_798_207_200)), meter(false, Some(1_798_416_000)), meter(false, None)]));
        let request = got.await.unwrap();
        assert!(request.starts_with("get /v1/usage "), "{request}");
        assert!(request.contains("authorization: bearer oc_sk_test"), "{request}");
        assert!(request.contains("user-agent: kael/"), "{request}");
    }

    #[tokio::test]
    async fn no_plan_and_no_answer_are_told_apart() {
        for (status, body, want) in [
            ("403 Forbidden", "{}", Usage::NoPlan),
            ("401 Unauthorized", "{}", Usage::Unknown),
            ("200 OK", "<html>", Usage::Unknown),
            ("200 OK", r#"{"usage":{}}"#, Usage::Unknown),
            ("302 Found", "", Usage::Unknown),
        ] {
            let (address, _got) = answering(status, body).await;
            assert_eq!(fetch_from(&address, "k").await, want, "{status} {body}");
        }
        assert_eq!(fetch_from("http://127.0.0.1:9", "k").await, Usage::Unknown);
    }
}
