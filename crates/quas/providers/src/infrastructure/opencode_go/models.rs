//! The plan's own model list, read without the key, so a model that left it or whose terms
//! changed is not picked.

use std::path::Path;

use kael_catalog::domain::opencode_go::{still_offered as kept, Offered, ADDRESS};
use serde::Deserialize;

/// What the list said when it was last read, in the state folder.
const FILE_NAME: &str = "opencode-go-models.json";

#[derive(Deserialize)]
struct List {
    data: Vec<Item>,
}

#[derive(Deserialize)]
struct Item {
    id: String,
    #[serde(default)]
    go: Option<Terms>,
}

#[derive(Deserialize)]
struct Terms {
    #[serde(default)]
    training: Option<bool>,
    /// "Zero data retention": requests are not kept.
    #[serde(default)]
    zdr: Option<bool>,
}

fn parse(body: &str) -> Option<Vec<Offered>> {
    let List { data } = serde_json::from_str(body).ok()?;
    let offered = data.into_iter().map(|item| {
        let (trains, keeps_nothing) = item.go.map_or((None, None), |t| (t.training, t.zdr));
        Offered { id: item.id, trains, keeps_nothing }
    });
    Some(offered.collect::<Vec<_>>()).filter(|list| !list.is_empty())
}

/// The ids of Kael's Go models that the plan still offers on the same terms. When the list cannot
/// be read, what it said last time stands, however long ago, so a model that left does not come
/// back; `None` when it was never read, which leaves all of them.
pub async fn still_offered() -> Option<Vec<String>> {
    let kept = kael_shared::infrastructure::jsonl_log::state_dir().map(|dir| dir.join(FILE_NAME));
    or_last_time(still_offered_at(ADDRESS).await, kept.as_deref())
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

async fn still_offered_at(address: &str) -> Option<Vec<String>> {
    let response = super::client()?.get(format!("{address}/v1/models")).send().await.ok()?;
    if response.status() != reqwest::StatusCode::OK {
        return None;
    }
    kept(&parse(&response.text().await.ok()?)?)
}

#[cfg(test)]
mod tests {
    use super::super::answering;
    use super::*;

    #[tokio::test]
    async fn the_list_is_read_without_the_key() {
        let body = r#"{"object":"list","data":[{"id":"glm-5.4","object":"model","go":{"monthly_usage":60,"training":false,"zdr":true,"limited_regions":[]}},{"id":"minimax-m4","go":{"training":true,"zdr":false}},{"id":"hy4"}]}"#;
        let (address, got) = answering("200 OK", body).await;
        assert_eq!(still_offered_at(&address).await, Some(vec!["glm-5.4".to_string()]));
        let request = got.await.unwrap();
        assert!(request.starts_with("get /v1/models ") && !request.contains("authorization"), "{request}");
    }

    #[tokio::test]
    async fn an_unreadable_list_drops_nothing() {
        for (status, body) in [("200 OK", "{}"), ("200 OK", r#"{"data":[]}"#), ("200 OK", r#"{"data":[{"id":"glm-5.4"}]}"#), ("500 Oops", r#"{"data":[{"id":"glm-5.4"}]}"#)] {
            let (address, _got) = answering(status, body).await;
            assert_eq!(still_offered_at(&address).await, None, "{status} {body}");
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
