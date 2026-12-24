//! Timing harness: the gateway's own added latency on a realistic 1.5 MB streamed request.
//! `cargo test --release -p kael-gateway latency_bench -- --ignored --nocapture`

use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::extract::Request;
use futures_util::StreamExt as _;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::Mutex;

use crate::application::app_state::{App, Orch};
use crate::application::session_state::Sessions;
use kael_catalog::domain::model_table::MODEL_STRONG;
use kael_judgment::application::judge::Router;
use kael_judgment::infrastructure::typesafe_http::TypeSafe;

use super::golden_rig::{fake_server, jev_answers};
use super::proxy_handler::tests::big_request;

/// A keep-alive upstream: reads the whole request, then at once answers 200 KB of SSE.
async fn sse_upstream() -> String {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let event = format!("data: {{\"type\":\"content_block_delta\",\"index\":0,\"delta\":{{\"type\":\"text_delta\",\"text\":\"{}\"}}}}\n\n", "x".repeat(180));
    let mut sse = String::from("data: {\"type\":\"message_start\",\"message\":{\"id\":\"m\",\"model\":\"claude-sonnet-x\",\"usage\":{\"input_tokens\":10,\"output_tokens\":1}}}\n\n");
    while sse.len() < 200_000 {
        sse.push_str(&event);
    }
    sse.push_str("data: {\"type\":\"message_delta\",\"delta\":{\"stop_reason\":\"end_turn\"},\"usage\":{\"output_tokens\":7}}\n\ndata: {\"type\":\"message_stop\"}\n\n");
    let head = format!("HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncontent-length: {}\r\n\r\n", sse.len());
    let reply: Arc<Vec<u8>> = Arc::new([head.as_bytes(), sse.as_bytes()].concat());
    tokio::spawn(async move {
        while let Ok((mut sock, _)) = listener.accept().await {
            let reply = reply.clone();
            tokio::spawn(async move {
                let mut buf = Vec::new();
                let mut chunk = vec![0u8; 65536];
                loop {
                    let Ok(n) = sock.read(&mut chunk).await else { return };
                    if n == 0 {
                        return;
                    }
                    buf.extend_from_slice(&chunk[..n]);
                    let Some(end) = buf.windows(4).position(|w| w == b"\r\n\r\n") else { continue };
                    let head = String::from_utf8_lossy(&buf[..end]).to_lowercase();
                    let len: usize = head.lines().find_map(|l| l.strip_prefix("content-length:")).and_then(|v| v.trim().parse().ok()).unwrap_or(0);
                    if buf.len() >= end + 4 + len {
                        buf.drain(..end + 4 + len);
                        if sock.write_all(&reply).await.is_err() {
                            return;
                        }
                    }
                }
            });
        }
    });
    url
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore]
async fn latency_bench_added_time_on_a_1_5_mb_stream() {
    let dir = std::env::temp_dir().join(format!("jev-latency-bench-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = |f: &str| Some(dir.join(f).to_string_lossy().into_owned());
    let (jev_url, _) = fake_server(jev_answers).await;
    let upstream = sse_upstream().await;
    let app = Arc::new(App {
        kept_here: Box::new(|_| None),
        router: Router::new(TypeSafe::with_url("k", &format!("{jev_url}/v1/systemone")), 1.0),
        http: reqwest::Client::new(),
        upstream: upstream.clone(),
        downgrade_after: 2,
        sessions: Mutex::new(Sessions::new(Arc::new(kael_shared::infrastructure::system_host::SystemHost))),
        auxiliary_cooldown: Mutex::default(),
        log_path: path("gateway.jsonl"),
        usage_path: path("usage.jsonl"),
        turns_path: path("turns.jsonl"),
        orch: Orch { cutoff: 0.5, planner: MODEL_STRONG, planner_pinned: false, require_opus: true, log_path: path("orch.jsonl") },
    });
    let body = big_request();
    eprintln!("request bytes: {}", body.len());
    let client = reqwest::Client::new();
    let url = format!("{upstream}/v1/messages");

    let direct = || async {
        let t = Instant::now();
        let resp = client.post(&url).header("x-api-key", "k").body(body.clone()).send().await.unwrap();
        let mut stream = resp.bytes_stream();
        let mut first = None;
        let mut chunks = 0;
        while let Some(c) = stream.next().await {
            c.unwrap();
            chunks += 1;
            first.get_or_insert(t.elapsed());
        }
        (first.unwrap(), t.elapsed(), chunks)
    };
    let proxied = |class: &'static str| {
        let app = app.clone();
        let body = body.clone();
        async move {
            let req = Request::builder()
                .method("POST")
                .uri("/v1/messages")
                .header("x-api-key", "sk-test")
                .header("user-agent", "bench/1.0")
                .header("anthropic-beta", "context-1m-2025-08-07,fine-grained-tool-streaming-2025-05-14")
                .header("x-claude-code-session-id", "bench")
                .header("x-claude-code-request-class", class)
                .header("x-claude-code-prompt-id", "p1")
                .body(Body::from(body))
                .unwrap();
            let t = Instant::now();
            let resp = super::proxy_handler::forward(&app, req).await.unwrap();
            let mut stream = resp.into_body().into_data_stream();
            let mut first = None;
            let mut chunks = 0;
            while let Some(c) = stream.next().await {
                c.unwrap();
                chunks += 1;
                first.get_or_insert(t.elapsed());
            }
            (first.unwrap(), t.elapsed(), chunks)
        }
    };
    let best = |runs: Vec<(Duration, Duration, usize)>| (runs.iter().map(|r| r.0).min().unwrap(), runs.iter().map(|r| r.1).min().unwrap(), runs[0].2);
    proxied("main").await;
    let mut d = vec![];
    for _ in 0..30 {
        d.push(direct().await);
    }
    let d = best(d);
    eprintln!("direct to upstream           ttfb {:>9.3?}  total {:>9.3?}  chunks {}", d.0, d.1, d.2);
    for class in ["main", "subagent", "auxiliary"] {
        let mut runs = vec![];
        for _ in 0..30 {
            runs.push(proxied(class).await);
        }
        let r = best(runs);
        eprintln!("proxied {class:<10}           ttfb {:>9.3?}  total {:>9.3?}  chunks {}  added ttfb {:>9.3?}  added total {:>9.3?}", r.0, r.1, r.2, r.0.saturating_sub(d.0), r.1.saturating_sub(d.1));
    }
    let _ = std::fs::remove_dir_all(&dir);
}
