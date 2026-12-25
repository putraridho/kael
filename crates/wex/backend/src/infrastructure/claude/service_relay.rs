//! The way from the `claude` CLI to another service (DeepSeek, OpenCode Go, NanoGPT, Oathbreaker): a relay in
//! this process, on this machine only.
//!
//! Claude Code decides by itself which login or key it sends to the address it is given, and what it
//! starts (hooks, MCP servers, commands, another `claude`) gets that address too. So it is never
//! given the service's. It gets this relay's, and a token that is good for one turn. The relay
//! refuses a request without that token, passes on only what a model request needs, takes out who
//! the person is ([`super::service_request`]) and adds the service's own key. Whatever `claude` or a
//! program sends here, a login or key of the person's ends here.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::path::PathBuf;
use std::time::Duration;

use axum::body::{to_bytes, Body};
use axum::extract::{Request, State};
use axum::http::{header, HeaderMap, HeaderName, Method, StatusCode};
use axum::response::Response;

use super::service_request::without_the_person;

/// The headers of a request that a service gets as they are, beside its key and [`program`].
const PASSED_ON: [&str; 5] = ["accept", "accept-encoding", "anthropic-beta", "anthropic-version", "content-type"];

/// The headers of an answer that belong to one connection only.
const OF_THE_CONNECTION: [&str; 5] = ["connection", "keep-alive", "transfer-encoding", "upgrade", "set-cookie"];

/// More than any model takes.
const LARGEST_BODY: usize = 256 * 1024 * 1024;

const CONNECT_WITHIN: Duration = Duration::from_secs(30);

/// Shorter than servers keep an idle connection, so that none is closed as it is used again.
const IDLE_CONNECTION: Duration = Duration::from_secs(20);

/// Where a turn's requests go, and with which key.
#[derive(Clone)]
pub(super) struct Service {
    pub address: String,
    pub key: String,
    /// How Kael names itself there, beside `claude`; not said to a service that doesn't ask.
    pub app: Option<String>,
}

/// How Claude Code would leave this machine, by the person's shell and Claude settings.
#[derive(Clone, Default, PartialEq, Eq)]
pub(super) struct Network {
    pub proxy: Option<String>,
    /// The hosts it goes to without that proxy, as in `NO_PROXY`.
    pub not_by_proxy: String,
    /// A file of further certificates to trust, as in `NODE_EXTRA_CA_CERTS`.
    pub extra_certificates: Option<PathBuf>,
}

impl Network {
    /// A client that takes this way and no other, and follows no redirect, which would take the
    /// key to an address nobody chose. Like Claude Code, it goes on without a file of certificates
    /// that cannot be read.
    fn client(&self) -> reqwest::Result<reqwest::Client> {
        let mut client = reqwest::Client::builder().no_proxy().redirect(reqwest::redirect::Policy::none()).connect_timeout(CONNECT_WITHIN).pool_idle_timeout(IDLE_CONNECTION);
        if let Some(proxy) = &self.proxy {
            client = client.proxy(reqwest::Proxy::all(proxy)?.no_proxy(reqwest::NoProxy::from_string(&self.not_by_proxy)));
        }
        let more = self.extra_certificates.as_ref().and_then(|file| std::fs::read(file).ok());
        if let Some(certificates) = more.and_then(|pem| reqwest::Certificate::from_pem_bundle(&pem).ok()) {
            client = client.tls_certs_merge(certificates);
        }
        client.build()
    }
}

type Services = Arc<Mutex<HashMap<String, (Service, reqwest::Client)>>>;

fn locked(services: &Services) -> MutexGuard<'_, HashMap<String, (Service, reqwest::Client)>> {
    services.lock().unwrap_or_else(PoisonError::into_inner)
}

/// One turn's way through the relay, closed when this is dropped.
pub(super) struct Door {
    /// The relay, for `ANTHROPIC_BASE_URL`.
    pub address: String,
    /// What stands in for the service's key.
    pub token: String,
    services: Services,
}

impl Drop for Door {
    fn drop(&mut self) {
        locked(&self.services).remove(&self.token);
    }
}

/// Open a way to `service` over `network`, starting the relay of this process with the first one.
/// An error says why there is none, in words for the person.
pub(super) fn open(service: Service, network: Network) -> Result<Door, String> {
    static RELAY: Mutex<Option<(String, Services)>> = Mutex::new(None);
    static LAST_CLIENT: Mutex<Option<(Network, reqwest::Client)>> = Mutex::new(None);
    let mut last = LAST_CLIENT.lock().unwrap_or_else(PoisonError::into_inner);
    let client = match &*last {
        Some((of, client)) if *of == network => client.clone(),
        _ => network.client().map_err(|e| format!("Kael cannot connect with this computer's proxy or certificate settings: {}", causes(&e)))?,
    };
    *last = Some((network, client.clone()));
    drop(last);
    let mut relay = RELAY.lock().unwrap_or_else(PoisonError::into_inner);
    if relay.is_none() {
        *relay = Some(start().map_err(|e| format!("Kael could not open a local connection: {e}"))?);
    }
    let (address, services) = relay.clone().expect("just started");
    let token = format!("kael-{}", kael_shared::infrastructure::secret::new_token());
    locked(&services).insert(token.clone(), (service, client));
    Ok(Door { address, token, services })
}

/// Start the relay on a thread of its own, which lives as long as this process. A
/// runtime may only be dropped there, so it is made there too.
fn start() -> std::io::Result<(String, Services)> {
    let listener = std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))?;
    listener.set_nonblocking(true)?;
    let address = format!("http://{}", listener.local_addr()?);
    let services = Services::default();
    let app = axum::Router::new().fallback(relay).with_state(services.clone());
    let (started, starts) = std::sync::mpsc::channel();
    std::thread::Builder::new().name("service-relay".into()).spawn(move || {
        let runtime = match tokio::runtime::Builder::new_current_thread().enable_all().build() {
            Ok(runtime) => runtime,
            Err(error) => return drop(started.send(Err(error))),
        };
        runtime.block_on(async move {
            let listener = tokio::net::TcpListener::from_std(listener);
            let _ = match listener {
                Ok(listener) => started.send(Ok(())).is_ok() && axum::serve(listener, app).await.is_ok(),
                Err(error) => started.send(Err(error)).is_ok(),
            };
        });
    })?;
    starts.recv().map_err(std::io::Error::other)??;
    Ok((address, services))
}

/// The service whose turn's token `headers` carry, in one of the two places for a key. What else is
/// there is the person's, and goes no further.
fn service_of(services: &Services, headers: &HeaderMap) -> Option<(Service, reqwest::Client)> {
    let text = |name: &str| headers.get(name).and_then(|value| value.to_str().ok());
    let given = [text("authorization").and_then(|value| value.strip_prefix("Bearer ")), text("x-api-key")];
    let services = locked(services);
    given.into_iter().flatten().find_map(|token| services.get(token).cloned())
}

/// Whether `path` is one that Claude Code asks a model service: messages, their token counts, models.
fn is_known(method: &Method, path: &str) -> bool {
    match path.strip_prefix("/v1/") {
        Some("messages" | "messages/count_tokens") => method == Method::POST,
        Some("models") => method == Method::GET,
        _ => false,
    }
}

/// Reads the whole request before any answer: one that comes earlier can be lost.
async fn relay(State(services): State<Services>, request: Request) -> Response {
    let (parts, body) = request.into_parts();
    let body = to_bytes(body, LARGEST_BODY).await;
    let Some((service, http)) = service_of(&services, &parts.headers) else {
        return stopped("it came with another login or key", "A script around `claude`, or your company's settings for it, can cause that.");
    };
    if !is_known(&parts.method, parts.uri.path()) {
        return refused(StatusCode::NOT_FOUND, "Kael passes on only requests to a model");
    }
    let Ok(body) = body else {
        return refused(StatusCode::PAYLOAD_TOO_LARGE, "Kael could not read this request");
    };
    let body = if parts.method == Method::POST {
        match without_the_person(&body) {
            Ok(body) if !parts.headers.contains_key(header::CONTENT_ENCODING) => body,
            _ => return stopped("it is not readable", "So Kael can't tell whether it names your account."),
        }
    } else {
        String::new()
    };
    let query = parts.uri.query().map(|query| format!("?{query}")).unwrap_or_default();
    let mut up = http.request(parts.method, format!("{}{}{query}", service.address.trim_end_matches('/'), parts.uri.path()));
    for name in PASSED_ON {
        for value in parts.headers.get_all(name) {
            up = up.header(name, value);
        }
    }
    if let Some(program) = parts.headers.get(header::USER_AGENT).and_then(|value| value.to_str().ok()).and_then(|asks| program(asks, service.app.as_deref())) {
        up = up.header(header::USER_AGENT, program);
    }
    match up.bearer_auth(&service.key).header("x-api-key", &service.key).body(body).send().await {
        Ok(answer) if answer.status().is_redirection() => refused(StatusCode::BAD_REQUEST, &format!("{UNREACHED}it named another address")),
        Ok(answer) => passed_back(answer),
        Err(error) => {
            let why = causes(&error);
            let status = if lasts(&why) { StatusCode::BAD_REQUEST } else { StatusCode::BAD_GATEWAY };
            refused(status, &format!("{UNREACHED}{why}"))
        }
    }
}

/// Which program asks, from its `user-agent`: the name and version. What Claude Code adds in
/// brackets can name an app of the person's or their company's. `app` is Kael's own name.
fn program(user_agent: &str, app: Option<&str>) -> Option<String> {
    let name = user_agent.split_whitespace().next()?;
    let app = app.map(|app| format!(", client-app/{app}")).unwrap_or_default();
    Some(if name.starts_with("claude-cli/") { format!("{name} (external, sdk-cli{app})") } else { name.to_string() })
}

/// Whether a connection that failed for the reason `why` would fail again: Claude Code tries a 502
/// for minutes.
fn lasts(why: &str) -> bool {
    ["certificate", "unsupported scheme"].iter().any(|sign| why.contains(sign))
}

/// The service's answer as it comes in.
fn passed_back(answer: reqwest::Response) -> Response {
    let mut response = Response::new(Body::empty());
    *response.status_mut() = answer.status();
    let of_the_connection = |name: &HeaderName| OF_THE_CONNECTION.contains(&name.as_str());
    response.headers_mut().extend(answer.headers().iter().filter(|(name, _)| !of_the_connection(name)).map(|(name, value)| (name.clone(), value.clone())));
    *response.body_mut() = Body::from_stream(answer.bytes_stream());
    response
}

/// Starts what the relay says when it keeps a request in.
pub(super) const STOPPED: &str = "Kael stopped this request: ";

/// Starts what the relay says when it got no answer from the service.
pub(super) const UNREACHED: &str = "Kael could not reach the service: ";

/// 400 is an answer that Claude Code shows as it is and does not try again.
fn stopped(why: &str, more: &str) -> Response {
    refused(StatusCode::BAD_REQUEST, &format!("{STOPPED}{why}\n{more}"))
}

/// An error as the API words one, so that Claude Code shows it.
fn refused(status: StatusCode, why: &str) -> Response {
    let body = serde_json::json!({ "type": "error", "error": { "type": "invalid_request_error", "message": why } });
    let mut response = Response::new(Body::from(body.to_string()));
    *response.status_mut() = status;
    response.headers_mut().insert(header::CONTENT_TYPE, header::HeaderValue::from_static("application/json"));
    response
}

/// What caused `error`, the first cause first: that is what the person can act on, and the screen cuts
/// a long line. The error itself is left out, for it names the address.
fn causes(error: &reqwest::Error) -> String {
    let mut out = Vec::new();
    let mut source = std::error::Error::source(error);
    while let Some(cause) = source {
        out.insert(0, cause.to_string());
        source = cause.source();
    }
    out.join(", ")
}

#[cfg(test)]
mod tests;
