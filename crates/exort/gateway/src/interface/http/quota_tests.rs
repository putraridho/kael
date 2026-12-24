//! A routed turn records the quota the account's last response reported, whichever session
//! that response belonged to.

use serde_json::Value;

use super::golden_rig::{anthropic_answers, jev_answers, Rig};

const ONE: &str = r#"{"model":"jev-code","max_tokens":5,"messages":[{"role":"user","content":"fix the login bug in the settings page"}]}"#;
const TWO: &str = r#"{"model":"jev-code","max_tokens":5,"messages":[{"role":"user","content":"now make the button blue"}]}"#;

/// Anthropic's answer, with a subscription's quota headers after the content type (the fake
/// server writes that value into the response head as it is).
fn answers_with_quota(body: &str) -> (u16, &'static str, String) {
    let (status, _, out) = anthropic_answers(body);
    (status, "application/json\r\nanthropic-ratelimit-unified-5h-utilization: 0.42\r\nanthropic-ratelimit-unified-5h-reset: 1766451600\r\nanthropic-ratelimit-unified-7d-utilization: 0.9", out)
}

fn decisions(rig: &Rig) -> Vec<Value> {
    rig.log("turns.jsonl").lines().map(|l| serde_json::from_str::<Value>(l).unwrap()["decision"].clone()).collect()
}

#[tokio::test]
async fn a_turn_records_its_rule_and_the_quota_the_last_response_reported() {
    let rig = Rig::with_upstream("quota", jev_answers, answers_with_quota).await;
    rig.send("a", Some("p1"), "main", ONE).await;
    rig.send("b", Some("p1"), "main", TWO).await;
    rig.send("a", Some("p2"), "main", TWO).await;
    rig.send("b", Some("p2"), "main", ONE).await;
    let routes: Vec<Value> = decisions(&rig).into_iter().map(|d| d["route"].clone()).collect();
    let rules: Vec<&str> = routes.iter().map(|r| r["rule"].as_str().unwrap()).collect();
    assert_eq!(rules, ["first_turn", "first_turn", "held_for_cache", "upgrade"]);
    assert!(routes[0].get("quota").is_none(), "nothing had answered before the first turn: {}", routes[0]);
    let reported = serde_json::json!([
        { "provider": "claude", "window": "five_hour", "used": 42, "resets_at": 1766451600u64 },
        { "provider": "claude", "window": "seven_day", "used": 90 }
    ]);
    assert_eq!(routes[1]["quota"], reported, "session b sees the quota session a's answer reported");
    assert!(routes[2..].iter().all(|r| r["quota"] == reported), "{routes:?}");
}
