//! Oathbreaker account balances (`GET https://oathbreaker.ai/v1/account/balance`), kept separate
//! from UI so callers can choose when to fetch them.

use std::time::Duration;

use serde::Deserialize;

use crate::domain::credit::Credit;

fn default_currency() -> String {
    "USD".to_string()
}

#[derive(Deserialize)]
struct BalanceResponse {
    #[serde(default = "default_currency")]
    currency: String,
    balance_usd: f64,
    #[serde(default)]
    held_usd: f64,
    available_usd: f64,
    #[serde(default)]
    status: String,
    #[serde(default)]
    credit_mode: Option<String>,
}

/// Oathbreaker's prepaid credit balance and whether the account can spend it.
#[derive(Debug, Clone, PartialEq)]
pub struct Balance {
    pub currency: String,
    pub total: f64,
    pub held: f64,
    pub available: f64,
    pub active: bool,
    pub test_mode: bool,
}

/// Parse Oathbreaker's `/v1/account/balance` JSON payload.
pub fn parse_balance(body: &str) -> Option<Balance> {
    let response: BalanceResponse = serde_json::from_str(body).ok()?;
    if !response.balance_usd.is_finite()
        || !response.held_usd.is_finite()
        || !response.available_usd.is_finite()
    {
        return None;
    }
    let currency = response.currency.trim();
    let currency = if currency.is_empty() {
        "USD".to_string()
    } else {
        currency.to_ascii_uppercase()
    };
    Some(Balance {
        currency,
        total: response.balance_usd,
        held: response.held_usd,
        available: response.available_usd,
        active: response.status.trim().eq_ignore_ascii_case("active"),
        test_mode: response
            .credit_mode
            .as_deref()
            .is_some_and(|m| m.trim().eq_ignore_ascii_case("test")),
    })
}

/// Format the available credit for a compact indicator.
pub fn format_balance(b: &Balance) -> String {
    let amount = match b.currency.as_str() {
        "USD" => format!("${:.2}", b.available),
        "CNY" => format!("¥{:.2}", b.available),
        currency => format!("{:.2} {currency}", b.available),
    };
    let note = match (b.active, b.test_mode) {
        (true, false) => "",
        (true, true) => " (test)",
        (false, false) => " (unavailable)",
        (false, true) => " (test, unavailable)",
    };
    format!("{amount} left{note}")
}

/// Routing requires an active account and a positive available balance.
/// Held, zero, or negative available credit never qualifies as spendable.
pub fn credit_of(b: &Balance) -> Credit {
    Credit {
        text: format_balance(b),
        spendable: b.active && b.available > 0.0,
    }
}

/// Fetch the account balance with a short timeout so a credit indicator cannot stall a turn.
/// An invalid or revoked key returns HTTP 401 and yields `None`.
pub async fn fetch_oathbreaker_balance(key: &str) -> Option<Balance> {
    fetch_balance_from("https://oathbreaker.ai", key).await
}

/// Accept a base URL so callers can exercise the request against a local server.
pub async fn fetch_balance_from(base_url: &str, key: &str) -> Option<Balance> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()
        .ok()?;
    let response = client
        .get(format!("{}/v1/account/balance", base_url.trim_end_matches('/')))
        .bearer_auth(key)
        .header(reqwest::header::ACCEPT, "application/json")
        .send()
        .await
        .ok()?
        .error_for_status()
        .ok()?;
    parse_balance(&response.text().await.ok()?)
}

#[cfg(test)]
mod tests {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use super::*;

    #[test]
    fn parses_live_active_balance() {
        let body = r#"{"object":"balance","currency":"usd","balance_usd":14.6571858,"held_usd":0,"available_usd":14.6571858,"chat_only_usd":0,"status":"active","credit_mode":"live","auto_topup":{"enabled":false,"threshold_usd":2,"amount_usd":20,"in_flight":false,"last_failure_reason":null}}"#;
        let b = parse_balance(body).expect("valid balance");
        assert_eq!(b.currency, "USD");
        assert!((b.total - 14.6571858).abs() < 1e-9);
        assert_eq!(b.held, 0.0);
        assert!((b.available - 14.6571858).abs() < 1e-9);
        assert!(b.active);
        assert!(!b.test_mode);
        assert_eq!(
            credit_of(&b),
            Credit { text: "$14.66 left".into(), spendable: true }
        );
    }

    #[test]
    fn uses_available_credit_when_some_is_held() {
        let body = r#"{"currency":"usd","balance_usd":10.0,"held_usd":0.25,"available_usd":9.75,"status":"active","credit_mode":"live"}"#;
        let b = parse_balance(body).expect("valid balance");
        assert_eq!(
            credit_of(&b),
            Credit { text: "$9.75 left".into(), spendable: true }
        );
        let all_held = r#"{"currency":"usd","balance_usd":0.25,"held_usd":0.25,"available_usd":0.0,"status":"active","credit_mode":"live"}"#;
        assert!(!credit_of(&parse_balance(all_held).unwrap()).spendable);
    }

    #[test]
    fn formats_test_and_inactive_accounts() {
        let test_active = parse_balance(r#"{"currency":"usd","balance_usd":5.0,"held_usd":0,"available_usd":5.0,"status":"active","credit_mode":"test"}"#).unwrap();
        assert_eq!(
            credit_of(&test_active),
            Credit { text: "$5.00 left (test)".into(), spendable: true }
        );

        let suspended = parse_balance(r#"{"currency":"usd","balance_usd":5.0,"held_usd":0,"available_usd":5.0,"status":"suspended","credit_mode":"live"}"#).unwrap();
        assert_eq!(
            credit_of(&suspended),
            Credit { text: "$5.00 left (unavailable)".into(), spendable: false }
        );

        let test_suspended = parse_balance(r#"{"currency":"usd","balance_usd":5.0,"held_usd":0,"available_usd":5.0,"status":"suspended","credit_mode":"test"}"#).unwrap();
        assert_eq!(
            credit_of(&test_suspended),
            Credit { text: "$5.00 left (test, unavailable)".into(), spendable: false }
        );
    }

    #[test]
    fn rejects_broken_and_non_finite_payloads() {
        assert_eq!(parse_balance("{broken"), None);
        assert_eq!(parse_balance(r#"{"status":"active"}"#), None);
    }

    async fn serve_once(status: &str, body: &str) -> (String, tokio::task::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let response = format!(
            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let handle = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut buf = vec![0u8; 2048];
            let n = stream.read(&mut buf).await.unwrap();
            stream.write_all(response.as_bytes()).await.unwrap();
            String::from_utf8_lossy(&buf[..n]).into_owned()
        });
        (format!("http://{addr}"), handle)
    }

    #[tokio::test]
    async fn fetches_with_bearer_header_and_returns_none_on_401() {
        let body = r#"{"currency":"usd","balance_usd":14.66,"held_usd":0,"available_usd":14.66,"status":"active","credit_mode":"live"}"#;
        let (url, req) = serve_once("200 OK", body).await;
        let got = fetch_balance_from(&url, "ob-secret-key").await.expect("balance");
        assert_eq!(format_balance(&got), "$14.66 left");
        let raw = req.await.unwrap();
        assert!(raw.starts_with("GET /v1/account/balance HTTP/1.1"), "{raw}");
        assert!(raw.to_ascii_lowercase().contains("authorization: bearer ob-secret-key"), "{raw}");

        let (url, req) = serve_once("401 Unauthorized", r#"{"error":"invalid_api_key"}"#).await;
        assert_eq!(fetch_balance_from(&url, "ob-revoked").await, None);
        let _ = req.await.unwrap();
    }
}
