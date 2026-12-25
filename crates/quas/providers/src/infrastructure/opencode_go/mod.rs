//! Talking to OpenCode's Go plan: whether it can be used ([`probe`]), where a turn goes ([`route`]),
//! what a limit means ([`usage`]), and which models the plan still lists ([`models`]).

pub mod models;
pub mod probe;
pub mod route;
pub mod usage;

/// How long one question to the plan may take.
const PATIENCE: std::time::Duration = std::time::Duration::from_secs(3);

/// A client that names Kael, as OpenCode asks of the tools that use the plan, and follows no
/// redirect, so the key goes nowhere but the address it is meant for.
fn client() -> Option<reqwest::Client> {
    reqwest::Client::builder()
        .timeout(PATIENCE)
        .redirect(reqwest::redirect::Policy::none())
        .user_agent(CLIENT)
        .build()
        .ok()
}

/// How Kael names itself to the plan.
const CLIENT: &str = concat!("kael/", env!("CARGO_PKG_VERSION"));

/// A mark that changes with the key: 16 bits of a hash, enough to see that it is another key and
/// too few to tell anything of it.
fn key_mark(key: &str) -> String {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    key.hash(&mut hasher);
    format!("{:04x}", hasher.finish() & 0xffff)
}

/// The [`key_mark`] of the key that is set, if one is.
pub fn mark_of_key(lookup: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    kael_catalog::domain::opencode_go::key(lookup).map(|key| key_mark(&key))
}

/// A stand-in for the plan: its address, and the requests it got so far. It answers each path in
/// `pages` with that status and body, and any other with a 404.
#[cfg(test)]
async fn answering(pages: &[(&str, &str, &str)]) -> (String, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let pages: Vec<(String, String)> = pages
        .iter()
        .map(|(path, status, body)| (format!("get {path} "), format!("HTTP/1.1 {status}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len())))
        .collect();
    let requests = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let got = requests.clone();
    tokio::spawn(async move {
        while let Ok((mut stream, _)) = listener.accept().await {
            let mut buf = vec![0; 8192];
            let n = stream.read(&mut buf).await.unwrap_or(0);
            let request = String::from_utf8_lossy(&buf[..n]).to_ascii_lowercase();
            let answer = pages.iter().find(|(path, _)| request.starts_with(path)).map_or("HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\n\r\n", |(_, a)| a);
            got.lock().unwrap().push(request.clone());
            let _ = stream.write_all(answer.as_bytes()).await;
        }
    });
    (address, requests)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_key_has_another_mark_and_no_mark_shows_the_key() {
        let mark = |key: &'static str| mark_of_key(&move |name| (name == "OPENCODE_API_KEY").then(|| key.to_string()));
        assert_eq!(mark("oc_sk_one"), mark(" oc_sk_one\n"));
        assert_ne!(mark("oc_sk_one"), mark("oc_sk_two"));
        assert_eq!(mark("oc_sk_one").map(|m| m.len()), Some(4));
        assert_eq!(mark("  "), None);
    }

    /// The key goes along with what a redirect asks for, so none is followed, also to a host that
    /// is there.
    #[tokio::test]
    async fn a_redirect_is_not_followed() {
        let (elsewhere, reached) = answering(&[("/v1/usage", "200 OK", "{}")]).await;
        let moved = format!("302 Found\r\nlocation: {elsewhere}/v1/usage");
        let (address, _) = answering(&[("/v1/usage", &moved, "")]).await;
        let response = client().unwrap().get(format!("{address}/v1/usage")).bearer_auth("oc_sk_x").send().await.unwrap();
        assert_eq!(response.status().as_u16(), 302);
        assert_eq!(*reached.lock().unwrap(), Vec::<String>::new());
    }
}
