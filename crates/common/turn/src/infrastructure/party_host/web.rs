//! Lazy loopback Axum server exposing the watch-only web viewer for `kael party`.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::{Body, Bytes};
use axum::extract::ws::{CloseFrame, Message, WebSocket};
use axum::extract::{DefaultBodyLimit, FromRequestParts, Request, State, WebSocketUpgrade};
use axum::http::header::{self, HeaderValue};
use axum::http::{HeaderMap, HeaderName, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use futures_util::stream::SplitSink;
use futures_util::{SinkExt, StreamExt};
use kael_orchestration::interface::mcp::daemon::PartyWrite;
use serde::{Deserialize, Serialize};
use tokio::sync::{mpsc, oneshot, watch};

use crate::domain::party_event::PartyLine;
use crate::infrastructure::party_wire::write_line;

use super::watch::ActiveWatcher;
use super::web_auth::{
    extract_ws_token, parse_ws_query, valid_fetch_site, valid_host, valid_origin, ExchangeError,
    WebAuth,
};
use super::{lock, send, PartyHost};

const INDEX_HTML: &str = include_str!("../../../web/index.html");
const PAGE_JS: &str = include_str!("../../../web/page.js");
const PAGE_CSS: &str = include_str!("../../../web/page.css");
const PARTY_VIEW_JS: &str = include_str!("../../../web/party_view.js");
const HTML_TYPE: &str = "text/html; charset=utf-8";
const JS_TYPE: &str = "application/javascript; charset=utf-8";
const CSS_TYPE: &str = "text/css; charset=utf-8";
const CSP: &str = "default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'self'";
const UNAVAILABLE: &str = "web page unavailable";
const MAX_WATCHERS: usize = 32;
const WS_SEND_TIMEOUT: Duration = Duration::from_secs(5);
const WS_CLOSE_TIMEOUT: Duration = Duration::from_millis(500);

/// Running loopback server started on the first `PartyCommand::WebLink`.
pub(super) struct WebServer {
    port: u16,
    handle: tokio::task::JoinHandle<()>,
    auth: Arc<Mutex<WebAuth>>,
}

#[derive(Clone)]
struct WebState {
    host: PartyHost,
    port: u16,
    auth: Arc<Mutex<WebAuth>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SessionRequest {
    code: String,
}

#[derive(Serialize)]
struct SessionResponse {
    token: String,
}

impl PartyHost {
    pub(super) async fn issue_web_link(&self, id: String, write: &mut PartyWrite) -> bool {
        let result = self.ensure_web_and_code();
        match result {
            Ok((port, code)) => {
                let url = format!("http://127.0.0.1:{port}/");
                send(write, &PartyLine::WebLink { id: id.clone(), url, code }).await.is_ok()
                    && send(write, &PartyLine::Ack { id, n: 0 }).await.is_ok()
            }
            Err(()) => send(write, &PartyLine::Refused { id, why: UNAVAILABLE.into() }).await.is_ok(),
        }
    }

    fn ensure_web_and_code(&self) -> Result<(u16, String), ()> {
        let mut slot = lock(&self.inner.web);
        if lock(&self.inner.watchers).closing.is_some() {
            return Err(());
        }
        if slot.is_none() {
            let std_listener = std::net::TcpListener::bind(("127.0.0.1", 0)).map_err(|_| ())?;
            std_listener.set_nonblocking(true).map_err(|_| ())?;
            let port = std_listener.local_addr().map_err(|_| ())?.port();
            let listener = tokio::net::TcpListener::from_std(std_listener).map_err(|_| ())?;
            let auth = Arc::new(Mutex::new(WebAuth::new(self.inner.clock.clone())));
            let router = build_router(WebState {
                host: self.clone(),
                port,
                auth: auth.clone(),
            });
            let handle = tokio::spawn(async move {
                let _ = axum::serve(listener, router).await;
            });
            *slot = Some(WebServer { port, handle, auth });
        }
        let server = slot.as_ref().ok_or(())?;
        let code = lock(&server.auth).issue_code().map_err(|_| ())?;
        Ok((server.port, code))
    }

    pub(super) async fn close_web_watchers(&self, why: &'static str) {
        self.close_all_watchers(why).await;
        let server = lock(&self.inner.web).take();
        if let Some(server) = server {
            server.handle.abort();
            let _ = server.handle.await;
        }
    }
}

fn build_router(state: WebState) -> Router {
    Router::new()
        .route("/", get(index))
        .route("/page.js", get(page_js))
        .route("/page.css", get(page_css))
        .route("/party_view.js", get(party_view_js))
        .route("/session", post(create_session).layer(DefaultBodyLimit::max(4096)))
        .route("/ws", get(ws_handler))
        .fallback(|| async { StatusCode::NOT_FOUND })
        .layer(middleware::from_fn(security_headers))
        .with_state(state)
}

async fn security_headers(req: Request<Body>, next: Next) -> Response {
    let mut resp = next.run(req).await;
    let headers = resp.headers_mut();
    headers.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static(CSP));
    headers.insert(HeaderName::from_static("cross-origin-resource-policy"), HeaderValue::from_static("same-origin"));
    headers.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    headers.insert(header::REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp
}

fn single_header(headers: &HeaderMap, name: HeaderName) -> Result<Option<&str>, ()> {
    let mut values = headers.get_all(name).iter();
    match (values.next(), values.next()) {
        (None, _) => Ok(None),
        (Some(value), None) => value.to_str().map(Some).map_err(|_| ()),
        (Some(_), Some(_)) => Err(()),
    }
}

fn check_host_and_fetch_site(headers: &HeaderMap, port: u16) -> bool {
    let Ok(host) = single_header(headers, header::HOST) else { return false };
    let Ok(site) = single_header(headers, HeaderName::from_static("sec-fetch-site")) else { return false };
    valid_host(host, port) && valid_fetch_site(site)
}

fn check_host_origin_fetch_site(headers: &HeaderMap, port: u16) -> bool {
    let Ok(origin) = single_header(headers, header::ORIGIN) else { return false };
    check_host_and_fetch_site(headers, port) && valid_origin(origin, port)
}

fn is_json_content_type(headers: &HeaderMap) -> bool {
    let Ok(Some(raw)) = single_header(headers, header::CONTENT_TYPE) else { return false };
    let (essence, rest) = match raw.split_once(';') {
        Some((e, r)) => (e.trim(), Some(r.trim())),
        None => (raw.trim(), None),
    };
    if !essence.eq_ignore_ascii_case("application/json") {
        return false;
    }
    match rest {
        None | Some("") => true,
        Some(params) => params.split(';').all(|p| {
            let p = p.trim();
            !p.is_empty()
                && p.split_once('=').is_some_and(|(k, v)| {
                    k.trim().eq_ignore_ascii_case("charset") && !v.trim().is_empty()
                })
        }),
    }
}

fn ws_protocol_header(headers: &HeaderMap) -> Option<String> {
    let mut parts = Vec::new();
    for value in headers.get_all(header::SEC_WEBSOCKET_PROTOCOL) {
        parts.push(value.to_str().ok()?);
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join(", "))
    }
}

fn static_file(headers: &HeaderMap, port: u16, content_type: &'static str, body: &'static str) -> Response {
    if !check_host_and_fetch_site(headers, port) {
        return StatusCode::FORBIDDEN.into_response();
    }
    (StatusCode::OK, [(header::CONTENT_TYPE, HeaderValue::from_static(content_type))], body).into_response()
}

async fn index(State(state): State<WebState>, headers: HeaderMap) -> Response {
    static_file(&headers, state.port, HTML_TYPE, INDEX_HTML)
}

async fn page_js(State(state): State<WebState>, headers: HeaderMap) -> Response {
    static_file(&headers, state.port, JS_TYPE, PAGE_JS)
}

async fn page_css(State(state): State<WebState>, headers: HeaderMap) -> Response {
    static_file(&headers, state.port, CSS_TYPE, PAGE_CSS)
}

async fn party_view_js(State(state): State<WebState>, headers: HeaderMap) -> Response {
    static_file(&headers, state.port, JS_TYPE, PARTY_VIEW_JS)
}

async fn create_session(
    State(state): State<WebState>,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    if !check_host_origin_fetch_site(&headers, state.port) {
        return StatusCode::FORBIDDEN.into_response();
    }
    if !is_json_content_type(&headers) {
        return StatusCode::UNSUPPORTED_MEDIA_TYPE.into_response();
    }
    let Ok(req) = serde_json::from_slice::<SessionRequest>(&body) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    match lock(&state.auth).exchange(&req.code) {
        Ok(token) => (StatusCode::OK, Json(SessionResponse { token })).into_response(),
        Err(ExchangeError::Unauthorized) => StatusCode::UNAUTHORIZED.into_response(),
        Err(ExchangeError::Unavailable) => StatusCode::INTERNAL_SERVER_ERROR.into_response(),
    }
}

async fn ws_handler(State(state): State<WebState>, request: Request) -> Response {
    let (mut parts, _) = request.into_parts();
    if !check_host_origin_fetch_site(&parts.headers, state.port) {
        return StatusCode::FORBIDDEN.into_response();
    }
    let Ok((task, after, epoch)) = parse_ws_query(parts.uri.query()) else {
        return StatusCode::BAD_REQUEST.into_response();
    };
    let protocol = ws_protocol_header(&parts.headers);
    let Some(token) = extract_ws_token(protocol.as_deref()) else {
        return StatusCode::UNAUTHORIZED.into_response();
    };
    let Some(evicted_rx) = lock(&state.auth).check_token(token) else {
        return StatusCode::UNAUTHORIZED.into_response();
    };
    let ws = match WebSocketUpgrade::from_request_parts(&mut parts, &state).await {
        Ok(ws) => ws,
        Err(rejection) => return rejection.into_response(),
    };
    let Some((guard, bye_rx)) = state.host.try_register_watcher(MAX_WATCHERS) else {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    };
    ws.protocols(["kael"])
        .max_frame_size(4096)
        .max_message_size(4096)
        .on_upgrade(move |socket| handle_ws(state.host, task, after, epoch, socket, guard, bye_rx, evicted_rx))
        .into_response()
}

async fn send_ws(ws_tx: &mut SplitSink<WebSocket, Message>, msg: Message, timeout: Duration) -> bool {
    matches!(tokio::time::timeout(timeout, ws_tx.send(msg)).await, Ok(Ok(())))
}

async fn wait_evicted(rx: &mut watch::Receiver<bool>) {
    if rx.wait_for(|&evicted| evicted).await.is_err() {
        std::future::pending::<()>().await;
    }
}

fn is_capacity_error(err: &axum::Error) -> bool {
    let msg = err.to_string().to_ascii_lowercase();
    msg.contains("space limit")
        || msg.contains("too long")
        || msg.contains("too big")
        || msg.contains("capacity")
}

#[allow(clippy::too_many_arguments)]
async fn handle_ws(
    host: PartyHost,
    task: Option<String>,
    after: u64,
    epoch: Option<String>,
    socket: WebSocket,
    guard: ActiveWatcher,
    mut bye_rx: oneshot::Receiver<&'static str>,
    mut evicted_rx: watch::Receiver<bool>,
) {
    let (mut ws_tx, mut ws_rx) = socket.split();
    let (frame_tx, mut frame_rx) = mpsc::channel::<String>(64);
    let watch_task = tokio::spawn({
        let host = host.clone();
        async move {
            host.watch(task, after, epoch, frame_tx).await;
        }
    });
    loop {
        tokio::select! {
            biased;
            why = &mut bye_rx => {
                watch_task.abort();
                if let Ok(why) = why {
                    let line = write_line(&PartyLine::Bye { why: why.into() });
                    let _ = tokio::time::timeout(WS_CLOSE_TIMEOUT, async {
                        if ws_tx.send(Message::Text(line.into())).await.is_ok() {
                            let _ = ws_tx.send(Message::Close(None)).await;
                        }
                    })
                    .await;
                } else {
                    let _ = send_ws(&mut ws_tx, Message::Close(None), WS_CLOSE_TIMEOUT).await;
                }
                break;
            }
            _ = wait_evicted(&mut evicted_rx) => {
                watch_task.abort();
                let _ = send_ws(
                    &mut ws_tx,
                    Message::Close(Some(CloseFrame {
                        code: 1008,
                        reason: "session expired".into(),
                    })),
                    WS_CLOSE_TIMEOUT,
                )
                .await;
                break;
            }
            incoming = ws_rx.next() => match incoming {
                Some(Ok(Message::Ping(payload))) => {
                    if !send_ws(&mut ws_tx, Message::Pong(payload), WS_SEND_TIMEOUT).await {
                        break;
                    }
                }
                Some(Ok(Message::Pong(_))) => {}
                Some(Ok(Message::Close(_))) => {
                    let _ = send_ws(&mut ws_tx, Message::Close(None), WS_CLOSE_TIMEOUT).await;
                    break;
                }
                Some(Ok(Message::Text(_))) | Some(Ok(Message::Binary(_))) => {
                    let _ = send_ws(
                        &mut ws_tx,
                        Message::Close(Some(CloseFrame {
                            code: 1008,
                            reason: "watch only".into(),
                        })),
                        WS_CLOSE_TIMEOUT,
                    )
                    .await;
                    break;
                }
                Some(Err(err)) => {
                    let frame = if is_capacity_error(&err) {
                        CloseFrame { code: 1009, reason: "message too big".into() }
                    } else {
                        CloseFrame { code: 1008, reason: "protocol error".into() }
                    };
                    let _ = send_ws(&mut ws_tx, Message::Close(Some(frame)), WS_CLOSE_TIMEOUT).await;
                    break;
                }
                None => break,
            },
            frame = frame_rx.recv() => match frame {
                Some(line) => {
                    if !send_ws(&mut ws_tx, Message::Text(line.into()), WS_SEND_TIMEOUT).await {
                        break;
                    }
                }
                None => {
                    let _ = send_ws(&mut ws_tx, Message::Close(None), WS_CLOSE_TIMEOUT).await;
                    break;
                }
            },
        }
    }
    drop(frame_rx);
    watch_task.abort();
    drop(ws_tx);
    drop(guard);
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
    use std::time::Duration;

    use kael_backend::Event;
    use kael_orchestration::application::ports::BoxFut;
    use kael_orchestration::interface::mcp::daemon::{PartyDoor, PartyHello};
    use kael_session::domain::saved_session::SavedSession;
    use kael_session::domain::session::Sessions;
    use kael_session::domain::turn_record::TurnRecord;
    use kael_session::domain::turn_status::TurnStatus;
    use kael_session::infrastructure::session_file::{new_session_file, project_key, save as save_session};
    use kael_session::infrastructure::task_db::{self, NewSuggestion, TaskRow};
    use kael_shared::ProviderId;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tokio::net::{TcpListener, TcpStream};
    use tokio_tungstenite::connect_async;
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;
    use tokio_tungstenite::tungstenite::http::HeaderValue as WsHeaderValue;
    use tokio_tungstenite::tungstenite::Message as WsMessage;

    use super::*;
    use crate::application::cancel::Cancel;
    use crate::application::ports::Ui;
    use crate::domain::party_event::{Numbered, PartyCommand, PartyEvent};
    use crate::infrastructure::party_host::{MakeRunner, PartyTask, TaskMeta, TurnRunner};
    use crate::infrastructure::party_wire::{parse_line, write_command};

    struct PiecesRunner {
        gap: Duration,
    }

    impl TurnRunner for PiecesRunner {
        fn run<'a>(&'a mut self, prompt: &'a str, ui: &'a mut dyn Ui, _cancel: &'a Cancel) -> BoxFut<'a, (TurnStatus, String)> {
            let prompt = prompt.to_string();
            let gap = self.gap;
            Box::pin(async move {
                let answer = format!("reply:{prompt}");
                for chunk in ["rep", "ly:", &prompt] {
                    tokio::time::sleep(gap).await;
                    ui.event(&Event::TextDelta(chunk.into()));
                }
                ui.event(&Event::Text(answer.clone()));
                (TurnStatus::Answered, answer)
            })
        }
    }

    fn pieces_maker(gap: Duration) -> MakeRunner {
        Arc::new(move |_, _| Box::pin(async move { Box::new(PiecesRunner { gap }) as Box<dyn TurnRunner> }))
    }

    fn panicking_maker() -> MakeRunner {
        Arc::new(|_, _| panic!("watch must never call make"))
    }

    async fn serve_tcp(host: PartyHost) -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let (read, write) = stream.into_split();
                tokio::spawn(host.serve(
                    std::path::PathBuf::from("/repo"),
                    None,
                    PartyHello { after: 0, mode: "auto".into(), epoch: String::new() },
                    BufReader::new(read),
                    write,
                ));
            }
        });
        port
    }

    struct Term {
        write: tokio::net::tcp::OwnedWriteHalf,
        lines: tokio::io::Lines<BufReader<tokio::net::tcp::OwnedReadHalf>>,
        raw: Vec<String>,
    }

    impl Term {
        async fn open(port: u16) -> Self {
            let (read, write) = TcpStream::connect(("127.0.0.1", port)).await.unwrap().into_split();
            let mut t = Self { write, lines: BufReader::new(read).lines(), raw: Vec::new() };
            t.next_raw().await;
            t.next_raw().await;
            t
        }

        async fn send(&mut self, cmd: &PartyCommand) {
            self.write.write_all(format!("{}\n", write_command(cmd)).as_bytes()).await.unwrap();
        }

        async fn next_raw(&mut self) -> String {
            let text = tokio::time::timeout(Duration::from_secs(5), self.lines.next_line())
                .await
                .expect("tcp line in time")
                .unwrap()
                .expect("daemon stays open");
            self.raw.push(text.clone());
            text
        }

        async fn wait_joined(&mut self) -> String {
            loop {
                if let Some(PartyLine::Joined { task, .. }) = parse_line(&self.next_raw().await) {
                    if !task.is_empty() {
                        return task;
                    }
                }
            }
        }

        async fn wait_web_link(&mut self, id: &str) -> (u16, String) {
            loop {
                let line = parse_line(&self.next_raw().await).expect("valid party line");
                if let PartyLine::WebLink { id: wid, url, code } = line {
                    if wid == id {
                        let port = url
                            .strip_prefix("http://127.0.0.1:")
                            .and_then(|s| s.strip_suffix('/'))
                            .and_then(|s| s.parse::<u16>().ok())
                            .expect("loopback url");
                        let ack = parse_line(&self.next_raw().await).expect("valid ack line");
                        assert_eq!(ack, PartyLine::Ack { id: id.to_string(), n: 0 });
                        return (port, code);
                    }
                }
            }
        }

        async fn wait_turn_ended(&mut self, turn: u64) {
            let done = |raw: &String| {
                matches!(
                    parse_line(raw),
                    Some(PartyLine::Event(Numbered { event: PartyEvent::TurnEnded { turn: t, .. }, .. })) if t == turn
                )
            };
            if self.raw.iter().any(done) {
                return;
            }
            loop {
                if done(&self.next_raw().await) {
                    return;
                }
            }
        }

        async fn wait_board(&mut self, check: impl Fn(&[crate::domain::party_event::BoardTask]) -> bool) {
            let matches_board = |raw: &String| {
                matches!(parse_line(raw), Some(PartyLine::Board { tasks }) if check(&tasks))
            };
            if self.raw.iter().any(matches_board) {
                return;
            }
            loop {
                if matches_board(&self.next_raw().await) {
                    return;
                }
            }
        }
    }

    async fn http_raw(port: u16, request: &str) -> (u16, String, String) {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        stream.write_all(request.as_bytes()).await.unwrap();
        let mut buf = Vec::new();
        tokio::io::AsyncReadExt::read_to_end(&mut stream, &mut buf).await.unwrap();
        let text = String::from_utf8_lossy(&buf).into_owned();
        let (head, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
        let status = head
            .lines()
            .next()
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|s| s.parse::<u16>().ok())
            .unwrap_or(0);
        (status, head.to_ascii_lowercase(), body.to_string())
    }

    fn assert_security_headers(headers_lower: &str) {
        assert!(headers_lower.contains("cross-origin-resource-policy: same-origin"), "{headers_lower}");
        assert!(headers_lower.contains("x-content-type-options: nosniff"), "{headers_lower}");
        assert!(headers_lower.contains("referrer-policy: no-referrer"), "{headers_lower}");
        assert!(headers_lower.contains("cache-control: no-store"), "{headers_lower}");
        let csp = format!("content-security-policy: {CSP}");
        assert!(headers_lower.lines().any(|line| line == csp), "{headers_lower}");
    }

    async fn exchange_code(port: u16, code: &str) -> (u16, String, Option<String>) {
        let body = format!("{{\"code\":\"{code}\"}}");
        let req = format!(
            "POST /session HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: http://127.0.0.1:{port}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let (status, head, resp_body) = http_raw(port, &req).await;
        let token = (status == 200)
            .then(|| serde_json::from_str::<serde_json::Value>(&resp_body).ok())
            .flatten()
            .and_then(|v| v.get("token").and_then(|t| t.as_str()).map(String::from));
        (status, head, token)
    }

    async fn connect_ws(
        port: u16,
        query: &str,
        token: &str,
    ) -> tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<TcpStream>> {
        let url = if query.is_empty() {
            format!("ws://127.0.0.1:{port}/ws")
        } else {
            format!("ws://127.0.0.1:{port}/ws?{query}")
        };
        let mut req = url.into_client_request().unwrap();
        req.headers_mut().insert("Host", WsHeaderValue::from_str(&format!("127.0.0.1:{port}")).unwrap());
        req.headers_mut().insert("Origin", WsHeaderValue::from_str(&format!("http://127.0.0.1:{port}")).unwrap());
        req.headers_mut().insert(
            "Sec-WebSocket-Protocol",
            WsHeaderValue::from_str(&format!("kael, kael.{token}")).unwrap(),
        );
        let (ws, resp) = connect_async(req).await.expect("ws connects");
        assert_eq!(resp.headers().get("sec-websocket-protocol").and_then(|v| v.to_str().ok()), Some("kael"));
        ws
    }

    async fn next_ws_text(
        ws: &mut tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<TcpStream>>,
    ) -> String {
        loop {
            match tokio::time::timeout(Duration::from_secs(5), ws.next())
                .await
                .expect("ws frame in time")
                .expect("ws open")
                .expect("ws ok")
            {
                WsMessage::Text(text) => return text.to_string(),
                WsMessage::Ping(_) | WsMessage::Pong(_) => continue,
                other => panic!("unexpected ws frame: {other:?}"),
            }
        }
    }

    fn save_fake_session(state: &std::path::Path, project: &std::path::Path, key: &str, prompt: &str, reply: &str) {
        let mut sessions = Sessions::new();
        sessions.record(TurnRecord {
            prompt: prompt.into(),
            provider: ProviderId::Claude,
            model: "claude-sonnet-5-5".into(),
            reply: reply.into(),
            tools: vec![],
            ok: true,
            shown: Default::default(),
        });
        let saved = SavedSession {
            project: project_key(project),
            saved_ms: 1_000,
            sessions,
            current: None,
            mode: None,
        };
        let path = new_session_file(state, project, 1_000)
            .parent()
            .unwrap()
            .join(format!("{key}.json"));
        save_session(state, &path, &saved, None).unwrap();
        task_db::upsert(
            state,
            &TaskRow {
                key: key.into(),
                dir: project.display().to_string(),
                title: prompt.into(),
                status: "ready for review".into(),
                group: "important".into(),
                updated_ms: 1_000,
            },
        )
        .unwrap();
    }

    #[tokio::test]
    async fn lazy_server_starts_only_on_web_link_and_streams_matching_frames_without_counting_as_terminal() {
        let clock = Arc::new(AtomicU64::new(1_000));
        let host = PartyHost::new(pieces_maker(Duration::from_millis(5)), {
            let clock = clock.clone();
            Arc::new(move || clock.fetch_add(1, Ordering::SeqCst))
        });
        assert!(lock(&host.inner.web).is_none(), "no port bound before web_link");

        let tcp_port = serve_tcp(host.clone()).await;
        let mut a = Term::open(tcp_port).await;
        a.send(&PartyCommand::WebLink { id: "w1".into() }).await;
        let (web_port, code) = a.wait_web_link("w1").await;
        let (status, head, token) = exchange_code(web_port, &code).await;
        assert_eq!(status, 200);
        assert_security_headers(&head);
        let token = token.expect("token");

        let mut ws_board = connect_ws(web_port, "", &token).await;
        assert!(matches!(parse_line(&next_ws_text(&mut ws_board).await), Some(PartyLine::Joined { task, .. }) if task.is_empty()));
        assert!(matches!(parse_line(&next_ws_text(&mut ws_board).await), Some(PartyLine::Board { .. })));

        a.send(&PartyCommand::Send { id: "c1".into(), text: "hi".into() }).await;
        let key = a.wait_joined().await;
        a.wait_turn_ended(1).await;

        let board_update = next_ws_text(&mut ws_board).await;
        assert!(matches!(parse_line(&board_update), Some(PartyLine::Board { tasks }) if tasks.iter().any(|t| t.task == key)));
        drop(ws_board);

        a.wait_board(|tasks| tasks.iter().any(|t| t.task == key && t.status == "ready for review")).await;
        let saw_ready = |raw: &String| {
            matches!(
                parse_line(raw),
                Some(PartyLine::Event(Numbered { event: PartyEvent::Status { status }, .. })) if status == "ready for review"
            )
        };
        while !a.raw.iter().any(saw_ready) {
            a.next_raw().await;
        }

        let mut ws = connect_ws(web_port, &format!("task={key}"), &token).await;
        let first = next_ws_text(&mut ws).await;
        assert!(!first.contains('\n'));
        assert!(matches!(parse_line(&first), Some(PartyLine::Joined { task, terminals: 1, .. }) if task == key));
        let board = next_ws_text(&mut ws).await;
        assert!(matches!(parse_line(&board), Some(PartyLine::Board { .. })));

        loop {
            let raw = next_ws_text(&mut ws).await;
            if let Some(PartyLine::Event(ev)) = parse_line(&raw) {
                if matches!(ev.event, PartyEvent::Status { ref status } if status == "ready for review") {
                    break;
                }
            }
        }

        let live_task = lock(&host.inner.tasks).get(&key).cloned().unwrap();
        assert_eq!(live_task.feed.terminals(), 1, "ws watcher is not counted as terminal");

        let tcp_start = a.raw.len();
        a.send(&PartyCommand::Send { id: "c2".into(), text: "live".into() }).await;
        a.wait_turn_ended(2).await;

        let mut ws_live = Vec::new();
        let mut saw_turn_ended = false;
        let mut saw_board = false;
        tokio::time::timeout(Duration::from_secs(5), async {
            while !(saw_turn_ended && saw_board) {
                let raw = next_ws_text(&mut ws).await;
                assert!(!raw.contains('\n'));
                match parse_line(&raw) {
                    Some(PartyLine::Event(ev)) => {
                        assert!(!matches!(ev.event, PartyEvent::Terminals { .. }), "watcher must not trigger Terminals event");
                        if !saw_turn_ended {
                            let done = matches!(ev.event, PartyEvent::TurnEnded { turn: 2, .. });
                            ws_live.push((raw, ev));
                            if done {
                                saw_turn_ended = true;
                            }
                        }
                    }
                    Some(PartyLine::Board { .. }) => {
                        saw_board = true;
                    }
                    other => panic!("unexpected line on live ws: {other:?} ({raw})"),
                }
            }
        })
        .await
        .expect("observed both TurnEnded and Board");

        let tcp_live: Vec<(String, Numbered)> = a.raw[tcp_start..]
            .iter()
            .filter_map(|raw| match parse_line(raw) {
                Some(PartyLine::Event(ev)) if !matches!(ev.event, PartyEvent::Terminals { .. }) => {
                    Some((raw.clone(), ev))
                }
                _ => None,
            })
            .collect();
        assert!(ws_live.iter().filter(|(_, ev)| matches!(ev.event, PartyEvent::TextDelta { .. })).count() >= 3);
        assert_eq!(ws_live.len(), tcp_live.len());
        let ws_ns: Vec<u64> = ws_live.iter().map(|(_, ev)| ev.n).collect();
        assert!(ws_ns.windows(2).all(|w| w[0] < w[1]), "ordered: {ws_ns:?}");
        for (raw, ev) in &ws_live {
            let tcp_match = tcp_live.iter().find(|(_, tev)| tev.n == ev.n).expect("same event");
            assert_eq!(raw, &tcp_match.0, "ws frame equals tcp line without trailing newline");
        }
        assert_eq!(live_task.feed.terminals(), 1, "ws watcher still not counted as terminal");

        let after_n = ws_ns[0];
        let mut ws_after = connect_ws(web_port, &format!("task={key}&after={after_n}"), &token).await;
        assert!(matches!(parse_line(&next_ws_text(&mut ws_after).await), Some(PartyLine::Joined { .. })));
        assert!(matches!(parse_line(&next_ws_text(&mut ws_after).await), Some(PartyLine::Board { .. })));
        let mut after_ns = Vec::new();
        loop {
            let raw = next_ws_text(&mut ws_after).await;
            if let Some(PartyLine::Event(ev)) = parse_line(&raw) {
                let done = matches!(ev.event, PartyEvent::TurnEnded { turn: 2, .. });
                after_ns.push(ev.n);
                if done {
                    break;
                }
            }
        }
        assert!(!after_ns.is_empty());
        assert!(after_ns.iter().all(|n| *n > after_n), "replay only after={after_n}: {after_ns:?}");
        assert_eq!(live_task.feed.terminals(), 1);
    }

    #[tokio::test]
    async fn joining_a_task_with_over_2000_events_delivers_all_with_zero_drops() {
        let host = PartyHost::new(pieces_maker(Duration::ZERO), Arc::new(|| 1_000));
        let tcp_port = serve_tcp(host.clone()).await;
        let mut a = Term::open(tcp_port).await;
        a.send(&PartyCommand::WebLink { id: "w1".into() }).await;
        let (web_port, code) = a.wait_web_link("w1").await;
        let (_, _, token) = exchange_code(web_port, &code).await;
        let token = token.unwrap();

        let task = host.create_task(std::path::PathBuf::from("/repo"), kael_approval::domain::mode::Mode::Auto, "big").await;
        for i in 1..=2200 {
            task.feed.push(PartyEvent::Note { text: format!("n{i}") });
        }

        let mut ws = connect_ws(web_port, &format!("task={}", task.key), &token).await;
        assert!(matches!(parse_line(&next_ws_text(&mut ws).await), Some(PartyLine::Joined { .. })));
        assert!(matches!(parse_line(&next_ws_text(&mut ws).await), Some(PartyLine::Board { .. })));
        let mut got = Vec::with_capacity(2200);
        for _ in 0..2200 {
            let raw = next_ws_text(&mut ws).await;
            let Some(PartyLine::Event(ev)) = parse_line(&raw) else { panic!("expected event, got {raw}") };
            got.push(ev.n);
        }
        assert_eq!(got, (1u64..=2200).collect::<Vec<_>>());
    }

    #[tokio::test]
    async fn epoch_mismatch_replays_from_one_even_when_after_is_nonzero() {
        let host = PartyHost::new(pieces_maker(Duration::ZERO), Arc::new(|| 1_000))
            .with_epoch("aaaa1111bbbb2222");
        let tcp_port = serve_tcp(host.clone()).await;
        let mut a = Term::open(tcp_port).await;
        a.send(&PartyCommand::WebLink { id: "w1".into() }).await;
        let (web_port, code) = a.wait_web_link("w1").await;
        let (_, _, token) = exchange_code(web_port, &code).await;
        let token = token.unwrap();

        let task = host.create_task(std::path::PathBuf::from("/repo"), kael_approval::domain::mode::Mode::Auto, "ep").await;
        for i in 1..=5 {
            task.feed.push(PartyEvent::Note { text: format!("m{i}") });
        }

        let mut ws = connect_ws(web_port, &format!("task={}&after=50&epoch=cccc3333dddd4444", task.key), &token).await;
        assert!(matches!(parse_line(&next_ws_text(&mut ws).await), Some(PartyLine::Joined { .. })));
        assert!(matches!(parse_line(&next_ws_text(&mut ws).await), Some(PartyLine::Board { .. })));
        let mut got = Vec::new();
        for _ in 0..5 {
            let raw = next_ws_text(&mut ws).await;
            let Some(PartyLine::Event(ev)) = parse_line(&raw) else { panic!("expected event, got {raw}") };
            got.push(ev.n);
        }
        assert_eq!(got, vec![1, 2, 3, 4, 5]);
    }

    #[tokio::test]
    async fn watching_unloaded_saved_task_never_calls_make_and_wakes_on_open_accept_and_insert() {
        let state = kael_testkit::temp_folder::Dir::new();
        let project = kael_testkit::temp_folder::Dir::new();
        save_fake_session(state.path(), project.path(), "saved-1", "saved prompt", "saved reply");
        assert!(task_db::suggest(
            state.path(),
            &NewSuggestion {
                key: "suggest-1".into(),
                dir: project.path().display().to_string(),
                title: "Weekly".into(),
                dedup: "sched:1".into(),
                source: "sched".into(),
                prompt: "Run weekly check".into(),
                now_ms: 2_000,
            }
        )
        .unwrap());
        task_db::upsert(
            state.path(),
            &TaskRow {
                key: "created-1".into(),
                dir: project.path().display().to_string(),
                title: "Created".into(),
                status: "ready for review".into(),
                group: "important".into(),
                updated_ms: 3_000,
            },
        )
        .unwrap();

        let panic_host = PartyHost::with_state(panicking_maker(), Arc::new(|| 5_000), Some(state.path().to_path_buf()));
        let panic_tcp = serve_tcp(panic_host.clone()).await;
        let mut p = Term::open(panic_tcp).await;
        p.send(&PartyCommand::WebLink { id: "wp".into() }).await;
        let (panic_web, pcode) = p.wait_web_link("wp").await;
        let (_, _, ptoken) = exchange_code(panic_web, &pcode).await;
        let ptoken = ptoken.unwrap();
        let mut pws = connect_ws(panic_web, "task=saved-1", &ptoken).await;
        let j = next_ws_text(&mut pws).await;
        assert!(matches!(parse_line(&j), Some(PartyLine::Joined { task, mode, first: 1, last: 2, terminals: 0, .. }) if task == "saved-1" && mode.is_empty()));
        assert!(matches!(parse_line(&next_ws_text(&mut pws).await), Some(PartyLine::Board { .. })));
        assert!(matches!(parse_line(&next_ws_text(&mut pws).await), Some(PartyLine::Event(Numbered { n: 1, event: PartyEvent::User { text }, .. })) if text == "saved prompt"));
        assert!(matches!(parse_line(&next_ws_text(&mut pws).await), Some(PartyLine::Event(Numbered { n: 2, event: PartyEvent::Text { text, .. }, .. })) if text == "saved reply"));
        drop(pws);

        let host = PartyHost::with_state(pieces_maker(Duration::from_millis(1)), Arc::new(|| 5_000), Some(state.path().to_path_buf()));
        let tcp_port = serve_tcp(host.clone()).await;
        let mut a = Term::open(tcp_port).await;
        a.send(&PartyCommand::WebLink { id: "w1".into() }).await;
        let (web_port, code) = a.wait_web_link("w1").await;
        let (_, _, token) = exchange_code(web_port, &code).await;
        let token = token.unwrap();

        let mut ws_open = connect_ws(web_port, "task=saved-1", &token).await;
        for _ in 0..4 {
            next_ws_text(&mut ws_open).await;
        }
        a.send(&PartyCommand::Open { id: "o1".into(), task: "saved-1".into() }).await;
        let woke = next_ws_text(&mut ws_open).await;
        assert!(matches!(parse_line(&woke), Some(PartyLine::Joined { task, mode, .. }) if task == "saved-1" && mode == "auto"), "woke on open: {woke}");

        let mut ws_acc = connect_ws(web_port, "task=suggest-1", &token).await;
        let sj = next_ws_text(&mut ws_acc).await;
        assert!(matches!(parse_line(&sj), Some(PartyLine::Joined { task, first: 0, last: 0, .. }) if task == "suggest-1"));
        assert!(matches!(parse_line(&next_ws_text(&mut ws_acc).await), Some(PartyLine::Board { .. })));
        a.send(&PartyCommand::Accept { id: "acc1".into(), task: "suggest-1".into() }).await;
        let acc_woke = loop {
            let line = next_ws_text(&mut ws_acc).await;
            if let Some(PartyLine::Joined { task, mode, .. }) = parse_line(&line) {
                break (task, mode);
            }
        };
        assert_eq!(acc_woke, ("suggest-1".into(), "auto".into()));

        let mut ws_create = connect_ws(web_port, "task=created-1", &token).await;
        assert!(matches!(parse_line(&next_ws_text(&mut ws_create).await), Some(PartyLine::Joined { task, .. }) if task == "created-1"));
        assert!(matches!(parse_line(&next_ws_text(&mut ws_create).await), Some(PartyLine::Board { .. })));
        let task = PartyTask::start(
            host.clone(),
            "created-1".into(),
            project.path().to_path_buf(),
            kael_approval::domain::mode::Mode::Auto,
            TaskMeta {
                title: "Created".into(),
                status: "ready for review".into(),
                group: "important".into(),
                last_ended: "ready for review".into(),
                updated_ms: 4_000,
            },
            Box::new(PiecesRunner { gap: Duration::ZERO }),
            Vec::new(),
        );
        host.insert_task("created-1".into(), task);
        let cwoke = next_ws_text(&mut ws_create).await;
        assert!(matches!(parse_line(&cwoke), Some(PartyLine::Joined { task, mode, .. }) if task == "created-1" && mode == "auto"));
    }

    #[tokio::test]
    async fn security_refusals_and_session_eviction_are_enforced_over_http() {
        let now = Arc::new(AtomicU64::new(10_000));
        let host = PartyHost::new(pieces_maker(Duration::ZERO), {
            let now = now.clone();
            Arc::new(move || now.load(Ordering::SeqCst))
        });
        let tcp_port = serve_tcp(host).await;
        let mut a = Term::open(tcp_port).await;

        a.send(&PartyCommand::WebLink { id: "w1".into() }).await;
        let (port, code) = a.wait_web_link("w1").await;

        let (st, head, body) = http_raw(port, &format!("GET / HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n")).await;
        assert_eq!(st, 200);
        assert_security_headers(&head);
        assert_eq!(body, INDEX_HTML);

        let (st, head, _) = http_raw(port, &format!("GET /missing HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n")).await;
        assert_eq!(st, 404);
        assert_security_headers(&head);

        let (st, head, _) = http_raw(port, "GET / HTTP/1.1\r\nHost: evil.example\r\nConnection: close\r\n\r\n").await;
        assert_eq!(st, 403);
        assert_security_headers(&head);

        let (st, head, _) = http_raw(port, &format!("GET / HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nSec-Fetch-Site: cross-site\r\nConnection: close\r\n\r\n")).await;
        assert_eq!(st, 403);
        assert_security_headers(&head);

        let body = format!("{{\"code\":\"{code}\"}}");
        let (st, head, _) = http_raw(port, &format!("POST /session HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: null\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())).await;
        assert_eq!(st, 403);
        assert_security_headers(&head);

        let (st, head, _) = http_raw(port, &format!("POST /session HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())).await;
        assert_eq!(st, 403);
        assert_security_headers(&head);

        let (st, head, _) = http_raw(port, &format!("POST /session HTTP/1.1\r\nHost: evil.example\r\nOrigin: http://127.0.0.1:{port}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())).await;
        assert_eq!(st, 403);
        assert_security_headers(&head);

        let (st, head, _) = http_raw(port, &format!("POST /session HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: http://127.0.0.1:{port}\r\nSec-Fetch-Site: cross-site\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())).await;
        assert_eq!(st, 403);
        assert_security_headers(&head);

        let (st, head, _) = http_raw(port, &format!("POST /session HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: http://127.0.0.1:{port}\r\nContent-Type: text/plain\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())).await;
        assert_eq!(st, 415);
        assert_security_headers(&head);

        let (st, head, _) = http_raw(port, &format!("POST /session HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: http://127.0.0.1:{port}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())).await;
        assert_eq!(st, 415);
        assert_security_headers(&head);

        let bad_field = format!("{{\"code\":\"{code}\",\"extra\":1}}");
        let (st, head, _) = http_raw(port, &format!("POST /session HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: http://127.0.0.1:{port}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{bad_field}", bad_field.len())).await;
        assert_eq!(st, 400);
        assert_security_headers(&head);

        let big_body = format!("{{\"code\":\"{}\"}}", "A".repeat(4097));
        let (st, head, _) = http_raw(port, &format!("POST /session HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: http://127.0.0.1:{port}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{big_body}", big_body.len())).await;
        assert_eq!(st, 413);
        assert_security_headers(&head);

        let (st, head, _) = http_raw(port, &format!("GET /ws?foo=bar HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: http://127.0.0.1:{port}\r\nConnection: close\r\n\r\n")).await;
        assert_eq!(st, 400);
        assert_security_headers(&head);

        let (st, head, _) = http_raw(port, &format!("GET /ws HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: http://127.0.0.1:{port}\r\nConnection: close\r\n\r\n")).await;
        assert_eq!(st, 401);
        assert_security_headers(&head);

        let (st, head, _) = http_raw(port, &format!("GET /ws HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: http://127.0.0.1:{port}\r\nSec-WebSocket-Protocol: kael, kael.deadbeef\r\nConnection: close\r\n\r\n")).await;
        assert_eq!(st, 401);
        assert_security_headers(&head);

        let (st, _, tok) = exchange_code(port, &code).await;
        assert_eq!(st, 200);
        let tok = tok.expect("token");
        assert_eq!(exchange_code(port, &code).await.0, 401, "reused code rejected");

        for (bad_host, bad_origin, bad_site) in [
            (format!("127.0.0.1:{port}"), "null".to_string(), None),
            (format!("127.0.0.1:{port}"), format!("https://127.0.0.1:{port}"), None),
            (format!("127.0.0.1:{port}"), "http://evil.example".to_string(), None),
            ("evil.example".to_string(), format!("http://127.0.0.1:{port}"), None),
            (format!("127.0.0.1:{port}"), format!("http://127.0.0.1:{port}"), Some("cross-site")),
        ] {
            let site_hdr = bad_site.map(|s| format!("Sec-Fetch-Site: {s}\r\n")).unwrap_or_default();
            let req = format!(
                "GET /ws HTTP/1.1\r\nHost: {bad_host}\r\nOrigin: {bad_origin}\r\n{site_hdr}Sec-WebSocket-Protocol: kael, kael.{tok}\r\nConnection: close\r\n\r\n"
            );
            let (st, head, _) = http_raw(port, &req).await;
            assert_eq!(st, 403, "{req}");
            assert_security_headers(&head);
        }

        a.send(&PartyCommand::WebLink { id: "wc".into() }).await;
        let (_, charset_code) = a.wait_web_link("wc").await;
        let charset_body = format!("{{\"code\":\"{charset_code}\"}}");
        let (st, head, _) = http_raw(port, &format!("POST /session HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: http://127.0.0.1:{port}\r\nContent-Type: application/json; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{charset_body}", charset_body.len())).await;
        assert_eq!(st, 200);
        assert_security_headers(&head);

        a.send(&PartyCommand::WebLink { id: "w2".into() }).await;
        let (_, expired_code) = a.wait_web_link("w2").await;
        now.fetch_add(60_000, Ordering::SeqCst);
        assert_eq!(exchange_code(port, &expired_code).await.0, 401, "expired code rejected");

        a.send(&PartyCommand::WebLink { id: "w3".into() }).await;
        let (_, guessed_code) = a.wait_web_link("w3").await;
        for _ in 0..5 {
            assert_eq!(exchange_code(port, "ZZZZZZZZ").await.0, 401);
        }
        assert_eq!(exchange_code(port, &guessed_code).await.0, 401, "5 wrong tries kills code");

        let mut tokens = Vec::new();
        let mut first_ws = None;
        for i in 0..9 {
            let id = format!("ev{i}");
            a.send(&PartyCommand::WebLink { id: id.clone() }).await;
            let (_, c) = a.wait_web_link(&id).await;
            let (st, _, tok) = exchange_code(port, &c).await;
            assert_eq!(st, 200);
            let tok = tok.unwrap();
            if i == 0 {
                let mut ws = connect_ws(port, "", &tok).await;
                let _ = next_ws_text(&mut ws).await;
                let _ = next_ws_text(&mut ws).await;
                first_ws = Some(ws);
            }
            tokens.push(tok);
        }
        let mut evicted_ws = first_ws.expect("first ws");
        let close_frame = tokio::time::timeout(Duration::from_secs(5), evicted_ws.next())
            .await
            .expect("eviction closes live ws in time")
            .expect("close frame")
            .expect("valid close");
        match close_frame {
            WsMessage::Close(Some(close)) => {
                assert_eq!(u16::from(close.code), 1008);
                assert_eq!(close.reason.as_str(), "session expired");
            }
            other => panic!("expected close 1008 session expired, got {other:?}"),
        }

        let (st, _, _) = http_raw(port, &format!("GET /ws HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: http://127.0.0.1:{port}\r\nSec-WebSocket-Protocol: kael, kael.{}\r\nConnection: close\r\n\r\n", tokens[0])).await;
        assert_eq!(st, 401, "evicted first session rejected");
        let _ws = connect_ws(port, "", &tokens[8]).await;
    }

    #[tokio::test]
    async fn static_files_are_typed_guarded_and_carry_the_security_headers() {
        let host = PartyHost::new(panicking_maker(), Arc::new(|| 1_000));
        let (port, _) = host.ensure_web_and_code().expect("web server");

        for (path, content_type, expected) in [
            ("/", "text/html; charset=utf-8", INDEX_HTML),
            ("/page.js", "application/javascript; charset=utf-8", PAGE_JS),
            ("/page.css", "text/css; charset=utf-8", PAGE_CSS),
            ("/party_view.js", "application/javascript; charset=utf-8", PARTY_VIEW_JS),
        ] {
            for site in ["", "Sec-Fetch-Site: same-origin\r\n", "Sec-Fetch-Site: none\r\n"] {
                let request = format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n{site}Connection: close\r\n\r\n");
                let (status, head, body) = http_raw(port, &request).await;
                assert_eq!(status, 200, "{request}");
                let typed = format!("content-type: {content_type}");
                assert!(head.lines().any(|line| line == typed), "{head}");
                assert_security_headers(&head);
                assert_eq!(body, expected, "{path}");
            }

            for headers in [
                "Host: evil.example\r\n".to_string(),
                format!("Host: localhost:{port}\r\n"),
                format!("Host: 127.0.0.1:{port}\r\nSec-Fetch-Site: cross-site\r\n"),
                format!("Host: 127.0.0.1:{port}\r\nSec-Fetch-Site: same-site\r\n"),
            ] {
                let request = format!("GET {path} HTTP/1.1\r\n{headers}Connection: close\r\n\r\n");
                let (status, head, body) = http_raw(port, &request).await;
                assert_eq!(status, 403, "{request}");
                assert_security_headers(&head);
                assert!(body.is_empty(), "{body}");
            }
        }

        host.close_web_watchers("idle").await;
    }

    #[tokio::test]
    async fn client_text_binary_or_oversized_frame_closes_connection() {
        let host = PartyHost::new(pieces_maker(Duration::ZERO), Arc::new(|| 1_000));
        let tcp_port = serve_tcp(host).await;
        let mut a = Term::open(tcp_port).await;
        a.send(&PartyCommand::WebLink { id: "w1".into() }).await;
        let (port, code) = a.wait_web_link("w1").await;
        let (_, _, token) = exchange_code(port, &code).await;
        let token = token.unwrap();

        for msg in [WsMessage::Text("hi".into()), WsMessage::Binary(vec![1, 2].into())] {
            let mut ws = connect_ws(port, "", &token).await;
            let _ = next_ws_text(&mut ws).await;
            let _ = next_ws_text(&mut ws).await;
            ws.send(msg).await.unwrap();
            let frame = tokio::time::timeout(Duration::from_secs(5), ws.next())
                .await
                .expect("close frame in time")
                .expect("stream item")
                .expect("valid close");
            match frame {
                WsMessage::Close(Some(close)) => assert_eq!(u16::from(close.code), 1008),
                other => panic!("expected close 1008, got {other:?}"),
            }
        }

        let mut ws = connect_ws(port, "", &token).await;
        let _ = next_ws_text(&mut ws).await;
        let _ = next_ws_text(&mut ws).await;
        let _ = ws.send(WsMessage::Binary(vec![0u8; 5000].into())).await;
        let res = tokio::time::timeout(Duration::from_secs(5), ws.next())
            .await
            .expect("oversized frame closes in time");
        match res {
            Some(Ok(WsMessage::Close(Some(close)))) => assert_eq!(u16::from(close.code), 1009),
            Some(Ok(WsMessage::Close(None))) | Some(Err(_)) | None => {}
            other => panic!("expected connection close on oversized frame, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn close_watchers_sends_bye_and_close_for_idle_and_superseded() {
        for why in ["idle", "superseded"] {
            let closed = Arc::new(AtomicUsize::new(0));
            let host = PartyHost::new(pieces_maker(Duration::ZERO), Arc::new(|| 1_000));
            let tcp_port = serve_tcp(host.clone()).await;
            let mut a = Term::open(tcp_port).await;
            a.send(&PartyCommand::WebLink { id: "w1".into() }).await;
            let (port, code) = a.wait_web_link("w1").await;
            let (_, _, token) = exchange_code(port, &code).await;
            let token = token.unwrap();

            let task = host
                .create_task(std::path::PathBuf::from("/repo"), kael_approval::domain::mode::Mode::Auto, "stream")
                .await;
            let mut ws = connect_ws(port, &format!("task={}", task.key), &token).await;
            let _ = next_ws_text(&mut ws).await;
            let _ = next_ws_text(&mut ws).await;
            for i in 1..=200 {
                task.feed.push(PartyEvent::Note { text: format!("flood-{i}") });
            }
            tokio::time::sleep(Duration::from_millis(20)).await;

            let closer = tokio::spawn({
                let host = host.clone();
                let closed = closed.clone();
                async move {
                    PartyDoor::close_watchers(&host, why).await;
                    closed.fetch_add(1, Ordering::SeqCst);
                }
            });

            let mut saw_bye = false;
            let mut saw_close = false;
            tokio::time::timeout(Duration::from_secs(5), async {
                while let Some(item) = ws.next().await {
                    match item.expect("valid ws frame") {
                        WsMessage::Text(text) => {
                            if parse_line(&text) == Some(PartyLine::Bye { why: why.into() }) {
                                saw_bye = true;
                            }
                        }
                        WsMessage::Close(_) => {
                            saw_close = true;
                            break;
                        }
                        WsMessage::Ping(_) | WsMessage::Pong(_) => {}
                        other => panic!("unexpected frame during close: {other:?}"),
                    }
                }
            })
            .await
            .expect("bye and close received in time");

            assert!(saw_bye, "expected Bye({why})");
            assert!(saw_close, "expected Close frame");
            closer.await.unwrap();
            assert_eq!(closed.load(Ordering::SeqCst), 1);
            assert_eq!(lock(&host.inner.watchers).running, 0);
            assert!(lock(&host.inner.web).is_none());
            assert!(TcpStream::connect(("127.0.0.1", port)).await.is_err(), "server aborted");
        }
    }
}
