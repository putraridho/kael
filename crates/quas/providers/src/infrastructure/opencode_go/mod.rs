//! Talking to OpenCode's Go plan: where a turn goes ([`route`]), what a limit means ([`usage`]),
//! and which models the plan still lists ([`models`]).

pub mod models;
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

/// One answer of a stand-in for the plan: its address, and the request it got.
#[cfg(test)]
async fn answering(status: &str, body: &str) -> (String, tokio::task::JoinHandle<String>) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let answer = format!("HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len());
    let got = tokio::spawn(async move {
        let (mut stream, _) = listener.accept().await.unwrap();
        let mut buf = vec![0; 8192];
        let n = stream.read(&mut buf).await.unwrap();
        stream.write_all(answer.as_bytes()).await.unwrap();
        String::from_utf8_lossy(&buf[..n]).to_ascii_lowercase()
    });
    (address, got)
}
