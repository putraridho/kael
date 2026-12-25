//! The plan's own model list, read without the key, so a model that left it or whose terms
//! changed is not picked.

use kael_catalog::domain::opencode_go::{still_offered as kept, Offered, ADDRESS};
use serde::Deserialize;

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

/// The ids of Kael's Go models that the plan still offers on the same terms; `None` when the list
/// cannot be read, which leaves all of them.
pub async fn still_offered() -> Option<Vec<String>> {
    still_offered_at(ADDRESS).await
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
}
