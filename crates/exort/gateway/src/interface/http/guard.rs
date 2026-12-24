//! The gateway's front gate: loopback-only hosts, no browser origins, and a cap on
//! requests in flight that is held until the response body has been read.

use std::sync::Arc;

use anyhow::Result;
use axum::body::Body;
use axum::extract::{Request, State};
use axum::http::{HeaderMap, Response, StatusCode};
use axum::middleware::Next;
use futures_util::StreamExt as _;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};

#[derive(Clone)]
pub(super) struct GatewayGuard {
    pub(super) loopback: bool,
    pub(super) token: Option<Arc<String>>,
    pub(super) permits: Arc<Semaphore>,
}

pub(super) fn validate_bind_addresses(addresses: &[std::net::SocketAddr], allow_remote: bool) -> Result<()> {
    anyhow::ensure!(!addresses.is_empty(), "JEV_GATEWAY_ADDR resolved to no addresses");
    anyhow::ensure!(allow_remote || addresses.iter().all(|address| address.ip().is_loopback()),
        "JEV_GATEWAY_ADDR resolves to a non-loopback address; set JEV_GATEWAY_ALLOW_REMOTE=1 to allow remote access");
    Ok(())
}

fn allowed_headers(headers: &HeaderMap, loopback: bool) -> bool {
    if headers.contains_key("origin") {
        return false;
    }
    if !loopback {
        return true;
    }
    let mut hosts = headers.get_all("host").iter();
    let Some(host) = hosts.next() else { return false };
    if hosts.next().is_some() {
        return false;
    }
    host.to_str().ok().and_then(|value| value.parse::<axum::http::uri::Authority>().ok())
        .is_some_and(|authority| {
            let hostname = authority.host();
            let suffix = authority.as_str().strip_prefix(hostname).unwrap_or("invalid");
            matches!(hostname.to_ascii_lowercase().as_str(), "localhost" | "127.0.0.1" | "[::1]")
                && (suffix.is_empty() || suffix.strip_prefix(':').is_some_and(|port| port.parse::<u16>().is_ok()))
        })
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

const GATEWAY_TOKEN_HEADER: &str = "x-kael-gateway-token";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AuthMethod {
    Loopback,
    GatewayHeader,
    Bearer,
}

fn header_token(headers: &HeaderMap) -> Option<&str> {
    let mut values = headers.get_all(GATEWAY_TOKEN_HEADER).iter();
    let value = values.next()?;
    if values.next().is_some() {
        return None;
    }
    value.to_str().ok().map(str::trim).filter(|token| !token.is_empty())
}

fn bearer_token(headers: &HeaderMap) -> Option<&str> {
    let mut values = headers.get_all(axum::http::header::AUTHORIZATION).iter();
    let value = values.next()?;
    if values.next().is_some() {
        return None;
    }
    let text = value.to_str().ok()?;
    let prefix = text.get(..7)?;
    prefix.eq_ignore_ascii_case("bearer ").then(|| &text[7..]).filter(|token| !token.is_empty())
}

fn authorized(headers: &HeaderMap, loopback: bool, expected: Option<&str>) -> Option<AuthMethod> {
    match expected {
        Some(token) if headers.contains_key(GATEWAY_TOKEN_HEADER) => header_token(headers)
            .filter(|provided| constant_time_eq(provided.as_bytes(), token.as_bytes()))
            .map(|_| AuthMethod::GatewayHeader),
        Some(token) => bearer_token(headers)
            .filter(|provided| constant_time_eq(provided.as_bytes(), token.as_bytes()))
            .map(|_| AuthMethod::Bearer),
        None => loopback.then_some(AuthMethod::Loopback),
    }
}

impl GatewayGuard {
    fn acquire(&self, headers: &HeaderMap, path: &str) -> std::result::Result<(OwnedSemaphorePermit, Option<AuthMethod>), StatusCode> {
        if !allowed_headers(headers, self.loopback) {
            return Err(StatusCode::FORBIDDEN);
        }
        let auth = if path == "/healthz" {
            None
        } else {
            Some(
                authorized(headers, self.loopback, self.token.as_deref().map(String::as_str))
                    .ok_or(StatusCode::UNAUTHORIZED)?,
            )
        };
        let permit = self.permits.clone().try_acquire_owned().map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
        Ok((permit, auth))
    }
}

fn limit_response(response: Response<Body>, permit: OwnedSemaphorePermit) -> Response<Body> {
    let (parts, body) = response.into_parts();
    let stream = futures_util::stream::unfold((body.into_data_stream(), permit), |(mut stream, permit)| async move {
        stream.next().await.map(|chunk| (chunk, (stream, permit)))
    });
    Response::from_parts(parts, Body::from_stream(stream))
}

pub(super) async fn guard_request(State(guard): State<GatewayGuard>, mut request: Request, next: Next) -> Response<Body> {
    let (permit, auth) = match guard.acquire(request.headers(), request.uri().path()) {
        Ok(acquired) => acquired,
        Err(StatusCode::UNAUTHORIZED) => {
            return Response::builder()
                .status(StatusCode::UNAUTHORIZED)
                .header(axum::http::header::WWW_AUTHENTICATE, "Bearer")
                .body(Body::empty())
                .unwrap();
        }
        Err(status) => return Response::builder().status(status).body(Body::empty()).unwrap(),
    };
    request.headers_mut().remove(GATEWAY_TOKEN_HEADER);
    if auth == Some(AuthMethod::Bearer) {
        request.headers_mut().remove(axum::http::header::AUTHORIZATION);
    }
    limit_response(next.run(request).await, permit)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::to_bytes;

    #[test]
    fn only_loopback_hosts_without_origin_are_allowed() {
        let mut headers = HeaderMap::new();
        assert!(!allowed_headers(&headers, true));
        for host in ["127.0.0.1", "127.0.0.1:18780", "localhost:443", "LOCALHOST", "[::1]:18780", "[::1]"] {
            headers.insert("host", host.parse().unwrap());
            assert!(allowed_headers(&headers, true), "{host}");
        }
        for host in ["evil.example", "localhost.evil.example", "127.0.0.1.evil.example", "localhost@evil.example", "evil.example@localhost", "127.0.0.2", "localhost:bad", "localhost:"] {
            headers.insert("host", host.parse().unwrap());
            assert!(!allowed_headers(&headers, true), "{host}");
        }
        headers.insert("host", "localhost".parse().unwrap());
        headers.append("host", "localhost".parse().unwrap());
        assert!(!allowed_headers(&headers, true));
        headers.remove("host");
        assert!(allowed_headers(&headers, false));
        headers.insert("origin", "null".parse().unwrap());
        assert!(!allowed_headers(&headers, true));
        assert!(!allowed_headers(&headers, false));
    }

    #[test]
    fn remote_binding_requires_explicit_permission() {
        let local = "127.0.0.1:18780".parse().unwrap();
        let ipv6 = "[::1]:18780".parse().unwrap();
        let remote = "0.0.0.0:18780".parse().unwrap();
        assert!(validate_bind_addresses(&[local, ipv6], false).is_ok());
        assert!(validate_bind_addresses(&[local, remote], false).is_err());
        assert!(validate_bind_addresses(&[remote], true).is_ok());
        assert!(validate_bind_addresses(&[], true).is_err());
    }

    #[tokio::test]
    async fn request_limit_covers_the_response_body_and_releases_on_drop() {
        let guard = GatewayGuard { loopback: true, token: None, permits: Arc::new(Semaphore::new(1)) };
        let mut headers = HeaderMap::new();
        headers.insert("host", "localhost".parse().unwrap());
        let (permit, _) = guard.acquire(&headers, "/v1/messages").unwrap();
        assert_eq!(guard.acquire(&headers, "/v1/messages").unwrap_err(), StatusCode::SERVICE_UNAVAILABLE);
        headers.insert("origin", "null".parse().unwrap());
        assert_eq!(guard.acquire(&headers, "/v1/messages").unwrap_err(), StatusCode::FORBIDDEN);
        headers.remove("origin");
        let response = limit_response(Response::new(Body::from("stream")), permit);
        assert_eq!(guard.acquire(&headers, "/v1/messages").unwrap_err(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(to_bytes(response.into_body(), 100).await.unwrap(), "stream");
        let (permit, _) = guard.acquire(&headers, "/v1/messages").unwrap();
        let response = limit_response(Response::new(Body::from("stream")), permit);
        drop(response);
        assert!(guard.acquire(&headers, "/v1/messages").is_ok());
    }

    #[test]
    fn bearer_auth_protects_routes_while_keeping_healthz_open() {
        let mut headers = HeaderMap::new();
        headers.insert("host", "127.0.0.1:18780".parse().unwrap());

        let configured = GatewayGuard {
            loopback: true,
            token: Some(Arc::new("secret-token".into())),
            permits: Arc::new(Semaphore::new(4)),
        };
        assert!(configured.acquire(&headers, "/healthz").is_ok());
        for path in ["/kael/orchestrate", "/kael/worker", "/kael/stop", "/jev/orchestrate", "/v1/messages"] {
            assert_eq!(configured.acquire(&headers, path).unwrap_err(), StatusCode::UNAUTHORIZED, "{path}");
        }
        headers.insert("authorization", "Basic c2VjcmV0".parse().unwrap());
        assert_eq!(configured.acquire(&headers, "/v1/messages").unwrap_err(), StatusCode::UNAUTHORIZED);
        headers.insert("authorization", "Bearer wrong-token".parse().unwrap());
        assert_eq!(configured.acquire(&headers, "/v1/messages").unwrap_err(), StatusCode::UNAUTHORIZED);
        headers.insert("authorization", "Bearer secret-token".parse().unwrap());
        assert_eq!(configured.acquire(&headers, "/v1/messages").unwrap().1, Some(AuthMethod::Bearer));
        assert_eq!(configured.acquire(&headers, "/kael/orchestrate").unwrap().1, Some(AuthMethod::Bearer));
        headers.append("authorization", "Bearer secret-token".parse().unwrap());
        assert_eq!(configured.acquire(&headers, "/v1/messages").unwrap_err(), StatusCode::UNAUTHORIZED);

        let remote_missing = GatewayGuard { loopback: false, token: None, permits: Arc::new(Semaphore::new(4)) };
        let mut remote_headers = HeaderMap::new();
        assert!(remote_missing.acquire(&remote_headers, "/healthz").is_ok());
        assert_eq!(remote_missing.acquire(&remote_headers, "/v1/messages").unwrap_err(), StatusCode::UNAUTHORIZED);
        remote_headers.insert("authorization", "Bearer anything".parse().unwrap());
        assert_eq!(remote_missing.acquire(&remote_headers, "/kael/worker").unwrap_err(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn gateway_token_header_auth_preserves_oauth_authorization_and_strips_gateway_token() {
        use axum::extract::Json;
        use axum::routing::{get, post};
        use axum::{middleware, Router};

        async fn echo_headers(headers: HeaderMap) -> Json<serde_json::Value> {
            let auth = headers
                .get(axum::http::header::AUTHORIZATION)
                .and_then(|v| v.to_str().ok())
                .map(str::to_string);
            let gw = headers
                .get(GATEWAY_TOKEN_HEADER)
                .and_then(|v| v.to_str().ok())
                .map(str::to_string);
            Json(serde_json::json!({ "authorization": auth, "gateway_token": gw }))
        }

        let guard = GatewayGuard {
            loopback: true,
            token: Some(Arc::new("gw-secret".into())),
            permits: Arc::new(Semaphore::new(4)),
        };
        let app = Router::new()
            .route("/healthz", get(|| async { StatusCode::OK }))
            .route("/v1/messages", post(echo_headers))
            .layer(middleware::from_fn_with_state(guard, guard_request));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move { axum::serve(listener, app).await });
        let client = reqwest::Client::new();
        let base = format!("http://{addr}");

        let hz = client.get(format!("{base}/healthz")).send().await.unwrap();
        assert_eq!(hz.status(), StatusCode::OK);

        let wrong = client
            .post(format!("{base}/v1/messages"))
            .header("X-KAEL-GATEWAY-TOKEN", "wrong")
            .header("authorization", "Bearer claude-oauth-token")
            .send()
            .await
            .unwrap();
        assert_eq!(wrong.status(), StatusCode::UNAUTHORIZED);

        let oauth = client
            .post(format!("{base}/v1/messages"))
            .header("X-Kael-Gateway-Token", "gw-secret")
            .header("authorization", "Bearer claude-oauth-token")
            .send()
            .await
            .unwrap();
        assert_eq!(oauth.status(), StatusCode::OK);
        let seen: serde_json::Value = oauth.json().await.unwrap();
        assert_eq!(seen["authorization"], "Bearer claude-oauth-token");
        assert!(seen["gateway_token"].is_null());

        let bearer_only = client
            .post(format!("{base}/v1/messages"))
            .header("authorization", "Bearer gw-secret")
            .send()
            .await
            .unwrap();
        assert_eq!(bearer_only.status(), StatusCode::OK);
        let seen_bearer: serde_json::Value = bearer_only.json().await.unwrap();
        assert!(seen_bearer["authorization"].is_null(), "gateway bearer token must never leak upstream");

        let bearer_with_key = client
            .post(format!("{base}/v1/messages"))
            .header("authorization", "Bearer gw-secret")
            .header("x-api-key", "sk-ant-test")
            .send()
            .await
            .unwrap();
        assert_eq!(bearer_with_key.status(), StatusCode::OK);
        let seen_key: serde_json::Value = bearer_with_key.json().await.unwrap();
        assert!(seen_key["authorization"].is_null());

        server.abort();
    }
}
