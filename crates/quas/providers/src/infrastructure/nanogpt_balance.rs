//! NanoGPT account balances (`POST https://nano-gpt.com/api/check-balance`), kept separate from
//! UI so callers can choose when to fetch them.

use std::time::Duration;

use serde::Deserialize;
use serde_json::Value;

use crate::domain::credit::Credit;

#[derive(Deserialize)]
struct BalanceResponse {
    usd_balance: Value,
    #[serde(default)]
    nano_balance: Option<Value>,
}

/// NanoGPT's prepaid account balance.
#[derive(Debug, Clone, PartialEq)]
pub struct Balance {
    pub usd: f64,
    pub nano: Option<f64>,
}

fn parse_amount(value: &Value) -> Option<f64> {
    let n = match value {
        Value::String(s) => s.trim().parse::<f64>().ok()?,
        Value::Number(n) => n.as_f64()?,
        _ => return None,
    };
    n.is_finite().then_some(n)
}

/// Parse NanoGPT's `/api/check-balance` JSON payload.
pub fn parse_balance(body: &str) -> Option<Balance> {
    let response: BalanceResponse = serde_json::from_str(body).ok()?;
    let usd = parse_amount(&response.usd_balance)?;
    let nano = response.nano_balance.as_ref().and_then(parse_amount);
    Some(Balance { usd, nano })
}

/// Format the USD balance for a compact credit indicator.
pub fn format_balance(b: &Balance) -> String {
    format!("${:.2} left", b.usd)
}

/// Routing requires a positive USD balance. A zero or negative balance never qualifies as spendable.
pub fn credit_of(b: &Balance) -> Credit {
    Credit {
        text: format_balance(b),
        spendable: b.usd > 0.0,
    }
}

/// Fetch the account balance with a short timeout so a credit indicator cannot stall a turn.
/// NanoGPT requires `POST` (`GET` returns HTTP 405) with the key in `x-api-key`.
pub async fn fetch_nanogpt_balance(key: &str) -> Option<Balance> {
    fetch_balance_from("https://nano-gpt.com", key).await
}

/// Accept a base URL so callers can exercise the request against a local server.
pub async fn fetch_balance_from(base_url: &str, key: &str) -> Option<Balance> {
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()
        .ok()?;
    let response = client
        .post(format!("{}/api/check-balance", base_url.trim_end_matches('/')))
        .header("x-api-key", key)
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
    fn parses_string_and_numeric_balances() {
        let body = r#"{"usd_balance":"129.46","nano_balance":"26.71","nanoDepositAddress":"nano_abc"}"#;
        let b = parse_balance(body).expect("valid balance");
        assert_eq!(b, Balance { usd: 129.46, nano: Some(26.71) });
        assert_eq!(credit_of(&b), Credit { text: "$129.46 left".into(), spendable: true });

        let numeric = parse_balance(r#"{"usd_balance":12.5,"nano_balance":3.25}"#).unwrap();
        assert_eq!(numeric, Balance { usd: 12.5, nano: Some(3.25) });
    }

    #[test]
    fn non_positive_balances_are_not_spendable() {
        let zero = parse_balance(r#"{"usd_balance":"0.00","nano_balance":"0"}"#).unwrap();
        assert_eq!(credit_of(&zero), Credit { text: "$0.00 left".into(), spendable: false });

        let neg = parse_balance(r#"{"usd_balance":"-0.10"}"#).unwrap();
        assert_eq!(credit_of(&neg), Credit { text: "$-0.10 left".into(), spendable: false });
    }

    #[test]
    fn rejects_invalid_payloads() {
        assert_eq!(parse_balance("{broken"), None);
        assert_eq!(parse_balance(r#"{"nano_balance":"1.00"}"#), None);
        assert_eq!(parse_balance(r#"{"usd_balance":"bad"}"#), None);
        assert_eq!(parse_balance(r#"{"usd_balance":"NaN"}"#), None);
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
    async fn posts_with_x_api_key_header_and_returns_none_on_error_status() {
        let body = r#"{"usd_balance":"129.46","nano_balance":"26.71","nanoDepositAddress":"nano_123"}"#;
        let (url, req) = serve_once("200 OK", body).await;
        let got = fetch_balance_from(&url, "ng-secret-key").await.expect("balance");
        assert_eq!(format_balance(&got), "$129.46 left");
        let raw = req.await.unwrap();
        assert!(raw.starts_with("POST /api/check-balance HTTP/1.1"), "{raw}");
        assert!(raw.to_ascii_lowercase().contains("x-api-key: ng-secret-key"), "{raw}");

        let (url, req) = serve_once("401 Unauthorized", r#"{"error":"unauthorized"}"#).await;
        assert_eq!(fetch_balance_from(&url, "ng-bad").await, None);
        let _ = req.await.unwrap();
    }
}
