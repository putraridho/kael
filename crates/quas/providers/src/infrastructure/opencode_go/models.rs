//! The plan's own model list, read without the key, so a model that left it or whose terms
//! changed is not picked.

use std::path::Path;

use kael_catalog::domain::opencode_go::{still_offered as kept, Offered};
use serde::Deserialize;
use serde_json::Value;

/// What the list said when it was last read, in the state folder.
const FILE_NAME: &str = "opencode-go-models.json";

#[derive(Deserialize)]
struct List {
    data: Vec<Value>,
}

/// What the list says of each model. Terms that Kael can't read are unknown terms, so a new kind
/// of entry hides nothing of the others.
fn parse(body: &str) -> Vec<Offered> {
    let List { data } = serde_json::from_str(body).unwrap_or(List { data: Vec::new() });
    let offered = |item: &Value| {
        let go = &item["go"];
        Some(Offered {
            id: item["id"].as_str()?.to_string(),
            trains: go["training"].as_bool(),
            keeps_nothing: go["zdr"].as_bool(),
            limited_regions: go["limited_regions"].as_bool(),
        })
    };
    data.iter().filter_map(offered).collect()
}

/// The ids of Kael's Go models that the plan at `address` still offers on the same terms. When the
/// list cannot be read, what it said last time stands (kept in the folder `state`), however long
/// ago, so a model that left does not come back; `None` when it was never read, which leaves all of them.
pub async fn still_offered(address: &str, state: Option<&Path>) -> Option<Vec<String>> {
    or_last_time(read(address).await, state.map(|dir| dir.join(FILE_NAME)).as_deref())
}

/// `read`, remembered in the file `kept`, or else what that file holds.
fn or_last_time(read: Option<Vec<String>>, kept: Option<&Path>) -> Option<Vec<String>> {
    let Some(kept) = kept else { return read };
    let Some(ids) = read else { return serde_json::from_str(&std::fs::read_to_string(kept).ok()?).ok() };
    if let Ok(text) = serde_json::to_string(&ids) {
        let _ = kael_shared::infrastructure::private_file::write_atomic(kept, &text);
    }
    Some(ids)
}

async fn read(address: &str) -> Option<Vec<String>> {
    let response = super::client()?.get(format!("{address}/v1/models")).send().await.ok()?;
    if response.status() != reqwest::StatusCode::OK {
        return None;
    }
    kept(&parse(&response.text().await.ok()?))
}

#[cfg(test)]
mod tests {
    use super::super::answering;
    use super::*;

    #[tokio::test]
    async fn the_list_is_read_without_the_key() {
        let body = r#"{"object":"list","data":[{"id":"glm-5.4","object":"model","go":{"monthly_usage":60,"training":false,"zdr":true,"limited_regions":false}},{"id":"minimax-m4","go":{"training":true,"zdr":false}},{"id":"hy4"}]}"#;
        let (address, got) = answering(&[("/v1/models", "200 OK", body)]).await;
        assert_eq!(read(&address).await, Some(vec!["glm-5.4".to_string()]));
        let request = got.lock().unwrap()[0].clone();
        assert!(!request.contains("authorization"), "{request}");
    }

    #[tokio::test]
    async fn an_unreadable_list_drops_nothing() {
        for (status, body) in [("200 OK", "{}"), ("200 OK", r#"{"data":[]}"#), ("200 OK", r#"{"data":[{"id":"glm-5.4"}]}"#), ("500 Oops", r#"{"data":[{"id":"glm-5.4"}]}"#)] {
            let (address, _) = answering(&[("/v1/models", status, body)]).await;
            assert_eq!(read(&address).await, None, "{status} {body}");
        }
    }

    #[test]
    fn an_entry_kael_cannot_read_hides_nothing_of_the_others() {
        for odd in [r#"{"id":"kimi-k3","go":{"training":"opt-in","zdr":true}}"#, r#"{"id":"kimi-k3","go":{"training":false,"zdr":"30d"}}"#, r#"{"name":"new"}"#, r#"{"id":"kimi-k3","go":7}"#, "null"] {
            let body = format!(r#"{{"data":[{{"id":"glm-5.4","go":{{"training":true,"zdr":false}}}},{{"id":"hy4","go":{{"training":false,"zdr":true}}}},{odd}]}}"#);
            assert_eq!(kept(&parse(&body)), Some(vec!["hy4".to_string()]), "{odd}");
        }
    }

    #[test]
    fn a_failed_read_keeps_what_the_list_said_last_time() {
        let kept = std::env::temp_dir().join(format!("kael-go-models-{}.json", std::process::id()));
        let _ = std::fs::remove_file(&kept);
        assert_eq!(or_last_time(None, Some(&kept)), None, "never read");
        let ids = Some(vec!["hy4".to_string()]);
        assert_eq!(or_last_time(ids.clone(), Some(&kept)), ids);
        assert_eq!(or_last_time(None, Some(&kept)), ids, "a model that left stays out");
        let _ = std::fs::remove_file(&kept);
    }
}
