//! TypeSafe System One (Jev) client over raw HTTP.
//! We ask typed judgments — Choice and Noul — never free text.

use anyhow::{bail, Context, Result};
use crate::application::ports::{BoxFut, JevTransport};
use crate::domain::routing_image::{ImageFormat, RoutingImage};
use serde_json::{json, Value};

/// The real Jev transport: one HTTPS round trip per [`JevTransport::ask_many`].
pub struct TypeSafe {
    key: String,
    url: String,
    http: std::sync::OnceLock<reqwest::Client>,
    /// Whether secrets in text sent to Jev are masked first (see [`TypeSafe::masking`]).
    mask_text: bool,
    /// Whether attached routing images are dropped before sending (only enabled by [`TypeSafe::masking`]).
    strip_images: bool,
    /// The Jev model every request asks for (see [`model`]).
    model: String,
}

const TYPESAFE_URL: &str = "https://api.typesafe.ai/v1/systemone";

/// The header without which TypeSafe refuses a request that carries pictures.
const IMAGES_HEADER: &str = "TypeSafe-Danger-Zone-Images";

/// The Jev model asked for when `JEV_MODEL` is not set: a pinned version, as TypeSafe advises
/// for production, so routing does not shift when TypeSafe moves its `jev-latest` alias.
/// Jev 1.16 is TypeSafe's long-term-support model (supported through at least 2028-12-16).
/// The routing thresholds were tuned on 1.14; on the 30 `tune` cases (2026-12-18), 1.16 sent
/// every case to the same model as 1.14, with its scores varying by up to about 0.07 between
/// runs. `JEV_MODEL=jev-1.14.0` goes back to 1.14.
pub const DEFAULT_MODEL: &str = "jev-1.16.0";

/// The Jev model to ask for: `JEV_MODEL` (environment or env file) when it is set, such as
/// `jev-1.14.0` or `jev-latest`; otherwise [`DEFAULT_MODEL`].
pub fn model(setting: Option<&str>) -> String {
    setting.map(str::trim).filter(|m| !m.is_empty()).unwrap_or(DEFAULT_MODEL).to_string()
}

/// Backstop for every Jev request. Routing applies its own shorter limit
/// (`Router::jev_timeout`); batch tools (`route`, `tune`) rely on this one.
const HTTP_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(20);

/// The Jev endpoint: `JEV_TYPESAFE_URL` (environment or env file) when it is set, for a
/// proxy or a test server; otherwise the public API.
pub fn endpoint(override_url: Option<&str>) -> String {
    override_url.map(str::trim).filter(|u| !u.is_empty()).unwrap_or(TYPESAFE_URL).to_string()
}

fn http_client() -> reqwest::Client {
    reqwest::Client::builder().timeout(HTTP_TIMEOUT).build().unwrap_or_default()
}

impl JevTransport for TypeSafe {
    fn ask_many(&self, state: Value, questions: Value) -> BoxFut<'_, Result<Value>> {
        Box::pin(self.ask(state, questions, &[]))
    }

    fn ask_many_seeing<'a>(&'a self, state: Value, questions: Value, images: &'a [RoutingImage]) -> BoxFut<'a, Result<Value>> {
        Box::pin(self.ask(state, questions, images))
    }

    fn configured(&self) -> bool {
        !self.key.is_empty()
    }
}

impl TypeSafe {
    pub fn from_env() -> Result<Self> {
        let key = key_lookup()
            .context("Jev key not found: run `kael key` to add one, or set JEV_API_KEY")?;
        let url = endpoint(kael_shared::infrastructure::env_file::lookup("JEV_TYPESAFE_URL").as_deref());
        let model = model(kael_shared::infrastructure::env_file::lookup("JEV_MODEL").as_deref());
        Ok(Self::from_parts(key, url, model))
    }

    /// Build an environment-configured client from resolved values, masking text secrets by default
    /// while preserving attached routing images.
    fn from_parts(key: String, url: String, model: String) -> Self {
        Self { key, url, http: std::sync::OnceLock::new(), mask_text: true, strip_images: false, model }
    }

    /// A client for a different endpoint (tests, proxies).
    pub fn with_url(key: &str, url: &str) -> Self {
        Self { key: key.into(), url: url.into(), http: std::sync::OnceLock::new(), mask_text: false, strip_images: false, model: DEFAULT_MODEL.into() }
    }

    /// A placeholder client when no Jev key is configured, so routing falls back cleanly.
    pub fn unconfigured() -> Self {
        Self { key: String::new(), url: String::new(), http: std::sync::OnceLock::new(), mask_text: false, strip_images: false, model: DEFAULT_MODEL.into() }
    }

    /// Mask secrets (token shapes, `KEY=value` settings, bearer tokens, private keys) in every
    /// text sent to Jev and strip attached images, preserving the strict `/privacy mask` guarantee
    /// that neither unmasked text nor images leave the machine.
    pub fn masking(mut self) -> Self {
        self.mask_text = true;
        self.strip_images = true;
        self
    }

    /// Disable secret masking and image stripping, for callers that pre-mask prompts.
    pub fn unmasked(mut self) -> Self {
        self.mask_text = false;
        self.strip_images = false;
        self
    }

    /// The Jev model this client asks for.
    pub fn model_name(&self) -> &str {
        &self.model
    }

    /// One judgment. Each of `images` goes in Jev's `assets` and is named by a plain field of
    /// `state` (`attached_image`, then `attached_image_2`, …), the shape the 2026-12-19 probes
    /// confirmed Jev reads, with the header that turns pictures on. A `.masking()` client sends
    /// none, since a picture's secrets cannot be masked. When Jev refuses a request that
    /// carries pictures as malformed (a 4xx other than a key or rate problem), it is asked once
    /// more without them, so a picture Jev cannot read never costs the turn its routing.
    async fn ask(&self, mut state: Value, questions: Value, images: &[RoutingImage]) -> Result<Value> {
        if self.mask_text {
            mask_strings(&mut state);
        }
        if self.key.is_empty() {
            bail!("Jev key not configured");
        }
        let images = if self.strip_images { &[][..] } else { images };
        let (mut status, mut body) = self.post(&state, &questions, images).await?;
        if !images.is_empty() && picture_refused(status) {
            (status, body) = self.post(&state, &questions, &[]).await?;
        }
        if !status.is_success() {
            bail!("typesafe {}: {}", status, body);
        }
        let v: Value = serde_json::from_str(&body).context("parse typesafe response")?;
        Ok(v.get("answers").cloned().unwrap_or(Value::Null))
    }

    /// One HTTP round trip: its status and body.
    async fn post(&self, state: &Value, questions: &Value, images: &[RoutingImage]) -> Result<(reqwest::StatusCode, String)> {
        let mut req = json!({ "state": state, "model": self.model, "questions": questions });
        if !images.is_empty() {
            let mut assets = serde_json::Map::new();
            for (n, image) in (1..).zip(images) {
                let name = format!("attached-image-{n}");
                if let Some(state) = req["state"].as_object_mut() {
                    let field = if n == 1 { "attached_image".to_string() } else { format!("attached_image_{n}") };
                    state.insert(field, json!(name));
                }
                let data = kael_shared::domain::base64::encode(&image.bytes);
                assets.insert(name, json!({ "type": "image", "format": format_name(image.format), "data_base64": data }));
            }
            req["assets"] = Value::Object(assets);
        }
        let mut post = self.http.get_or_init(http_client).post(&self.url).header("authorization", format!("Bearer {}", self.key));
        if !images.is_empty() {
            post = post.header(IMAGES_HEADER, "true");
        }
        let resp = post.json(&req).send().await.context("typesafe request failed")?;
        let status = resp.status();
        let body = resp.text().await.context("read typesafe body")?;
        Ok((status, body))
    }
}

/// The `format` of a Jev image asset.
fn format_name(format: ImageFormat) -> &'static str {
    match format {
        ImageFormat::Png => "png",
        ImageFormat::Jpeg => "jpeg",
    }
}

/// Whether `status` says Jev could not take the request as sent, so asking without its
/// pictures may work: a 4xx, but not a refused key (401, 403) or a rate limit (429), which
/// a second request cannot fix.
fn picture_refused(status: reqwest::StatusCode) -> bool {
    status.is_client_error() && !matches!(status.as_u16(), 401 | 403 | 429)
}

/// What Jev said when asked one tiny question with a key, before the key is saved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyCheck {
    /// Jev answered: the key works.
    Works,
    /// Jev turned the key away (401 or 403): it is wrong, revoked or expired.
    Refused,
    /// Jev could not be asked or did not answer; the reason is said in plain words.
    Unreachable(String),
}

/// How long checking a key waits for Jev.
const KEY_CHECK_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

/// Check `key` with Jev at the endpoint and model this machine uses (`JEV_TYPESAFE_URL`,
/// `JEV_MODEL`), without saving it anywhere.
pub async fn check_key(key: &str) -> KeyCheck {
    let lookup = kael_shared::infrastructure::env_file::lookup;
    check_key_at(key, &endpoint(lookup("JEV_TYPESAFE_URL").as_deref()), &model(lookup("JEV_MODEL").as_deref())).await
}

/// [`check_key`] against `url` and `model`.
pub async fn check_key_at(key: &str, url: &str, model: &str) -> KeyCheck {
    let question = crate::application::wire::choice_question("Pick option a.", json!({ "a": "the only real option", "b": "never pick this" }));
    let req = json!({ "state": "key check", "model": model, "questions": { "q": question } });
    let http = reqwest::Client::builder().timeout(KEY_CHECK_TIMEOUT).build().unwrap_or_default();
    let resp = match http.post(url).header("authorization", format!("Bearer {key}")).json(&req).send().await {
        Ok(resp) => resp,
        Err(e) if e.is_timeout() => return KeyCheck::Unreachable("Jev did not answer within 10 seconds".into()),
        Err(e) if e.is_connect() => return KeyCheck::Unreachable("could not connect to Jev".into()),
        Err(_) => return KeyCheck::Unreachable("the request to Jev failed".into()),
    };
    match resp.status().as_u16() {
        200..=299 => KeyCheck::Works,
        401 | 403 => KeyCheck::Refused,
        429 => KeyCheck::Unreachable("Jev is busy right now".into()),
        500..=599 => KeyCheck::Unreachable("Jev had a problem on its side".into()),
        status => KeyCheck::Unreachable(format!("Jev answered with status {status}")),
    }
}

/// The names a Jev key may be filed under, in order of preference.
const KEY_NAMES: [&str; 2] = ["TYPESAFE_API_KEY", "JEV_API_KEY"];

/// The environment wins over the key file (so a shell override works); the file is
/// what lets installed binaries work from any directory without sourcing anything.
fn key_lookup() -> Option<String> {
    KEY_NAMES.iter().find_map(|n| kael_shared::infrastructure::env_file::from_env(n)).or_else(|| kael_shared::infrastructure::env_file::from_file_any(&KEY_NAMES))
}

/// Replace every secret in every string of `value` with the shared mask.
fn mask_strings(value: &mut Value) {
    match value {
        Value::String(s) => *s = kael_shared::domain::redact::redact(s),
        Value::Array(items) => items.iter_mut().for_each(mask_strings),
        Value::Object(fields) => fields.values_mut().for_each(mask_strings),
        Value::Null | Value::Bool(_) | Value::Number(_) => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::application::wire::{choice_question, noul_question};

    #[tokio::test]
    async fn without_a_key_nothing_is_sent_and_the_client_says_it_is_unconfigured() {
        let ts = TypeSafe::unconfigured();
        assert!(!ts.configured());
        assert!(ts.ask_many(json!({}), json!({})).await.is_err());
        assert!(ts.http.get().is_none(), "no HTTP client is ever built without a key");
    }

    #[test]
    fn masking_replaces_secrets_in_every_string_of_the_state() {
        let mut state = json!({ "request": "use sk-ant-api03-abcdefghijklmnopqrstuvwxyz0123456789 here", "context": ["API_KEY=hunter2hunter2hunter2", 3], "n": 1 });
        mask_strings(&mut state);
        let text = state.to_string();
        assert!(!text.contains("sk-ant-api03-abcdefghijklmnopqrstuvwxyz0123456789") && !text.contains("hunter2hunter2hunter2"), "{text}");
        assert!(text.contains(kael_shared::domain::redact::MASK) && text.contains("\"n\":1"), "{text}");
    }

    #[test]
    fn the_endpoint_defaults_to_the_public_api_and_can_be_overridden() {
        assert_eq!(endpoint(None), TYPESAFE_URL);
        assert_eq!(endpoint(Some("")), TYPESAFE_URL);
        assert_eq!(endpoint(Some("  ")), TYPESAFE_URL);
        assert_eq!(endpoint(Some(" http://127.0.0.1:9/v1/systemone ")), "http://127.0.0.1:9/v1/systemone");
    }

    #[test]
    fn the_model_is_pinned_unless_jev_model_names_another() {
        assert_eq!(model(None), DEFAULT_MODEL);
        assert_eq!(model(Some(" ")), DEFAULT_MODEL);
        assert_eq!(model(Some(" jev-1.14.0 ")), "jev-1.14.0");
        assert_eq!(model(Some("jev-latest")), "jev-latest");
        assert_eq!(TypeSafe::with_url("k", "http://x").model_name(), DEFAULT_MODEL);
    }

    /// A loopback server that answers one request with `answers` and returns the exact
    /// bytes of the body it received.
    async fn body_sent(call: impl std::future::Future<Output = ()>, listener: tokio::net::TcpListener) -> String {
        request_sent(call, listener).await.1
    }

    /// [`body_sent`] that also returns the request's head (request line and headers), lower-cased.
    async fn request_sent(call: impl std::future::Future<Output = ()>, listener: tokio::net::TcpListener) -> (String, String) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let server = async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut buf = Vec::new();
            let mut chunk = [0u8; 4096];
            let body = loop {
                let n = sock.read(&mut chunk).await.unwrap();
                buf.extend_from_slice(&chunk[..n]);
                let Some(end) = buf.windows(4).position(|w| w == b"\r\n\r\n") else { continue };
                let head = String::from_utf8_lossy(&buf[..end]).to_lowercase();
                let len: usize = head.lines().find_map(|l| l.strip_prefix("content-length:")).unwrap().trim().parse().unwrap();
                if buf.len() >= end + 4 + len {
                    break (head, String::from_utf8(buf[end + 4..end + 4 + len].to_vec()).unwrap());
                }
            };
            let reply = r#"{"answers":{"q":{"choice":"a","confidence":0.5},"n":{"noul":0.5}}}"#;
            let resp = format!("HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{reply}", reply.len());
            sock.write_all(resp.as_bytes()).await.unwrap();
            body
        };
        let (sent, ()) = tokio::join!(server, call);
        sent
    }

    /// A loopback server that answers every request with `status`, and its endpoint.
    async fn answering(status: u16) -> String {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/v1/systemone", listener.local_addr().unwrap());
        tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                let mut buf = [0u8; 8192];
                let _ = sock.read(&mut buf).await;
                let body = r#"{"answers":{"q":{"choice":"a","confidence":0.9}}}"#;
                let resp = format!("HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len());
                let _ = sock.write_all(resp.as_bytes()).await;
            }
        });
        url
    }

    #[tokio::test]
    async fn a_key_check_tells_a_working_key_from_a_refused_one_and_from_jev_being_out_of_reach() {
        assert_eq!(check_key_at("k", &answering(200).await, DEFAULT_MODEL).await, KeyCheck::Works);
        assert_eq!(check_key_at("k", &answering(401).await, DEFAULT_MODEL).await, KeyCheck::Refused);
        assert_eq!(check_key_at("k", &answering(403).await, DEFAULT_MODEL).await, KeyCheck::Refused);
        assert_eq!(check_key_at("k", &answering(500).await, DEFAULT_MODEL).await, KeyCheck::Unreachable("Jev had a problem on its side".into()));
        assert_eq!(check_key_at("k", &answering(429).await, DEFAULT_MODEL).await, KeyCheck::Unreachable("Jev is busy right now".into()));
        assert_eq!(check_key_at("k", &answering(404).await, DEFAULT_MODEL).await, KeyCheck::Unreachable("Jev answered with status 404".into()));
        let closed = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/v1/systemone", closed.local_addr().unwrap());
        drop(closed);
        assert_eq!(check_key_at("k", &url, DEFAULT_MODEL).await, KeyCheck::Unreachable("could not connect to Jev".into()));
    }

    #[tokio::test]
    async fn a_picture_turns_on_typesafes_image_header_and_a_masking_client_sends_none() {
        let shot = || vec![RoutingImage { format: ImageFormat::Png, bytes: b"hello".to_vec() }];
        let ask = |client: TypeSafe, images: Vec<RoutingImage>| async move {
            client.ask_many_seeing(json!({ "request": "fix this" }), json!({ "q": choice_question("pick", json!({ "a": "A" })) }), &images).await.unwrap();
        };
        let at = |listener: &tokio::net::TcpListener| format!("http://{}/v1/systemone", listener.local_addr().unwrap());

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let client = TypeSafe::with_url("k", &at(&listener));
        let (head, body) = request_sent(ask(client, shot()), listener).await;
        assert!(head.contains("typesafe-danger-zone-images: true"), "{head}");
        let body: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(body["assets"]["attached-image-1"]["data_base64"], "aGVsbG8=");
        assert_eq!(body["state"]["attached_image"], "attached-image-1");

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let client = TypeSafe::with_url("k", &at(&listener));
        let (head, body) = request_sent(ask(client, Vec::new()), listener).await;
        assert!(!head.contains("danger-zone") && !body.contains("assets"), "{head}\n{body}");

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let client = TypeSafe::with_url("k", &at(&listener)).masking();
        let (head, body) = request_sent(ask(client, shot()), listener).await;
        assert!(!head.contains("danger-zone") && !body.contains("assets") && !body.contains("aGVsbG8="), "a picture's secrets cannot be masked: {body}");
    }

    #[tokio::test]
    async fn a_request_whose_picture_jev_refuses_is_asked_again_without_it() {
        use kael_testkit::fake_jev::fake_jev;
        fn refuse_pictures(req: &Value) -> (u16, String) {
            if req.get("assets").is_some() {
                (400, r#"{"error":"bad image"}"#.into())
            } else {
                (200, r#"{"answers":{"q":{"choice":"a","confidence":0.9}}}"#.into())
            }
        }
        let (url, seen) = fake_jev(refuse_pictures).await;
        let shot = [RoutingImage { format: ImageFormat::Png, bytes: b"not really a png".to_vec() }];
        let answers = TypeSafe::with_url("k", &url).ask_many_seeing(json!({ "request": "fix this" }), json!({ "q": choice_question("pick", json!({ "a": "A" })) }), &shot).await.unwrap();
        assert_eq!(answers["q"]["choice"], "a");
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 2);
        assert!(seen[0].get("assets").is_some() && seen[1].get("assets").is_none() && seen[1]["state"].get("attached_image").is_none());
    }

    #[tokio::test]
    async fn a_refused_key_or_a_rate_limit_is_not_asked_again() {
        use kael_testkit::fake_jev::fake_jev;
        let (url, seen) = fake_jev(|_| (429, "busy".into())).await;
        let shot = [RoutingImage { format: ImageFormat::Png, bytes: b"x".to_vec() }];
        assert!(TypeSafe::with_url("k", &url).ask_many_seeing(json!({}), json!({}), &shot).await.is_err());
        assert_eq!(seen.lock().unwrap().len(), 1);
        assert!(!picture_refused(reqwest::StatusCode::UNAUTHORIZED) && !picture_refused(reqwest::StatusCode::FORBIDDEN));
        assert!(picture_refused(reqwest::StatusCode::PAYLOAD_TOO_LARGE) && !picture_refused(reqwest::StatusCode::INTERNAL_SERVER_ERROR));
    }

    #[tokio::test]
    async fn golden_jev_request() {
        const MASKED: &str = "# masked: nothing (the key \"k\" and the loopback port are not part of the body)";
        const GOLDEN: &str = golden!("judgment/jev_request.txt");
        let sent = |call: std::pin::Pin<Box<dyn std::future::Future<Output = ()>>>, listener| body_sent(call, listener);

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let client = TypeSafe::with_url("k", &format!("http://{}/v1/systemone", listener.local_addr().unwrap()));
        let state = json!({ "request": "fix the \"login\" bug\n", "recent_context": "earlier text", "previous": { "ask": "a", "answer": "b" } });
        let questions = json!({
            "q": choice_question("pick one", json!({ "a": "the first", "b": { "what": "second", "not_for": "x", "examples": ["e1", "e2"] } })),
            "n": noul_question("is it so", json!({ "true": "yes", "false": "no" })),
        });
        let full = sent(Box::pin(async { client.ask_many(state, questions).await.unwrap(); }), listener).await;

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let client = TypeSafe::with_url("k", &format!("http://{}/v1/systemone", listener.local_addr().unwrap()));
        let solo = sent(Box::pin(async { client.ask_many(json!({ "request": "hi" }), json!({ "q": choice_question("pick", json!({ "a": "A" })) })).await.unwrap(); }), listener).await;

        let actual = format!("=== all_parts\n{full}\n=== minimal_solo\n{solo}\n");
        let (head, body) = GOLDEN.split_once('\n').unwrap();
        assert_eq!(head, MASKED);
        assert_eq!(body, actual);
    }

    #[tokio::test]
    async fn from_env_masks_by_default_and_unmasked_opts_out() {
        let env_client = TypeSafe::from_parts("k".into(), TYPESAFE_URL.into(), DEFAULT_MODEL.into());
        assert!(env_client.mask_text && !env_client.strip_images);
        let opted_out = env_client.unmasked();
        assert!(!opted_out.mask_text && !opted_out.strip_images);
        let re_enabled = opted_out.masking();
        assert!(re_enabled.mask_text && re_enabled.strip_images);

        let shot = || vec![RoutingImage { format: ImageFormat::Png, bytes: b"hello".to_vec() }];
        let secret = "sk-ant-api03-abcdefghijklmnopqrstuvwxyz0123456789";
        let ask_secret = |client: TypeSafe| {
            let images = shot();
            async move {
                client
                    .ask_many_seeing(
                        json!({ "request": format!("fix {secret}") }),
                        json!({ "q": choice_question("pick", json!({ "a": "A" })) }),
                        &images,
                    )
                    .await
                    .unwrap();
            }
        };

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/v1/systemone", listener.local_addr().unwrap());
        let default_client = TypeSafe::from_parts("k".into(), url, DEFAULT_MODEL.into());
        let (head, body) = request_sent(ask_secret(default_client), listener).await;
        assert!(head.contains("typesafe-danger-zone-images: true"), "{head}");
        let parsed: Value = serde_json::from_str(&body).unwrap();
        assert!(!body.contains(secret), "from_parts masks text secrets: {body}");
        assert!(parsed["state"]["request"].as_str().unwrap().contains(kael_shared::domain::redact::MASK));
        assert_eq!(parsed["assets"]["attached-image-1"]["data_base64"], "aGVsbG8=");

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/v1/systemone", listener.local_addr().unwrap());
        let masked_client = TypeSafe::from_parts("k".into(), url, DEFAULT_MODEL.into()).masking();
        let (head, body) = request_sent(ask_secret(masked_client), listener).await;
        assert!(!head.contains("danger-zone") && !body.contains("assets") && !body.contains(secret), "{head}\n{body}");

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/v1/systemone", listener.local_addr().unwrap());
        let unmasked_client = TypeSafe::from_parts("k".into(), url, DEFAULT_MODEL.into()).unmasked();
        let (head, body) = request_sent(ask_secret(unmasked_client), listener).await;
        assert!(head.contains("typesafe-danger-zone-images: true"), "{head}");
        assert!(body.contains(secret) && body.contains("aGVsbG8="), "{body}");
    }
}
