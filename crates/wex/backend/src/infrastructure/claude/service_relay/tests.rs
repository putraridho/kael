//! The relay between a stand-in for `claude` and one for the service, all on this machine.

use super::*;

const BODY: &str = r#"{"model":"m","messages":[]}"#;

/// What a stand-in service got: method, path with query, headers, body.
type Seen = Arc<Mutex<Vec<(Method, String, HeaderMap, String)>>>;

/// A service at a local address that answers every request with `answer`, and what it got.
async fn service(answer: impl Fn() -> Response + Clone + Send + Sync + 'static) -> (Service, Seen) {
    let seen = Seen::default();
    let into = seen.clone();
    let app = axum::Router::new().fallback(move |request: Request| async move {
        let (parts, body) = request.into_parts();
        let body = to_bytes(body, LARGEST_BODY).await.unwrap();
        into.lock().unwrap().push((parts.method, parts.uri.to_string(), parts.headers, String::from_utf8(body.to_vec()).unwrap()));
        answer()
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}/anthropic", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, app).await });
    (Service { address, key: "the-services-key".into(), app: None }, seen)
}

fn ok() -> Response {
    Response::new(Body::from("fine"))
}

/// A request to `door` without a login or key, made without a proxy.
fn ask(door: &Door, method: Method, path: &str) -> reqwest::RequestBuilder {
    reqwest::Client::builder().no_proxy().build().unwrap().request(method, format!("{}{path}", door.address))
}

fn message(door: &Door) -> reqwest::RequestBuilder {
    ask(door, Method::POST, "/v1/messages").body(BODY)
}

/// The status and the reason of an answer that the relay gave itself.
async fn reason(answer: reqwest::Response) -> (u16, String) {
    let status = answer.status().as_u16();
    let body: serde_json::Value = serde_json::from_str(&answer.text().await.unwrap()).unwrap();
    assert_eq!(body["type"], "error", "as the API words one: {body}");
    (status, body["error"]["message"].as_str().unwrap().to_string())
}

#[tokio::test]
async fn a_service_gets_its_own_key_and_nothing_of_the_persons() {
    let (service, seen) = service(ok).await;
    let door = open(service, Network::default()).unwrap();
    let person = r##"{"model":"m","metadata":{"user_id":"an-account"},"system":"# userEmail\nThe user's email address is me@example.com.","messages":[]}"##;
    let theirs = [
        ("authorization", "Bearer the-persons-login"),
        ("cookie", "session=mine"),
        ("proxy-authorization", "Basic mine"),
        ("x-client-app", "mine"),
        ("x-claude-code-session-id", "mine"),
        ("anthropic-organization-id", "mine"),
        ("x-anything-new", "mine"),
    ];
    let passed_on = [("accept", "text/event-stream"), ("anthropic-beta", "a,b"), ("anthropic-version", "2023-06-01"), ("content-type", "application/json"), ("user-agent", "claude-cli/2.1.358 (external, sdk-cli)")];
    let mut request = ask(&door, Method::POST, "/v1/messages?beta=true").body(person).header("x-api-key", &door.token);
    for (name, value) in theirs.into_iter().chain(passed_on) {
        request = request.header(name, value);
    }
    let answer = request.send().await.unwrap();
    assert_eq!((answer.status().as_u16(), answer.text().await.unwrap().as_str()), (200, "fine"));

    let seen = seen.lock().unwrap();
    let [(method, path, headers, body)] = &seen[..] else { panic!("one request: {seen:?}") };
    assert_eq!((method, path.as_str()), (&Method::POST, "/anthropic/v1/messages?beta=true"));
    assert_eq!(body, r##"{"model":"m","system":"# userEmail\nThe user's email address is not shared.","messages":[]}"##);
    let mut got: Vec<(&str, &str)> = headers.iter().map(|(name, value)| (name.as_str(), value.to_str().unwrap())).filter(|(name, _)| !["host", "content-length"].contains(name)).collect();
    got.sort_unstable();
    let mut expected = passed_on.to_vec();
    expected.extend([("authorization", "Bearer the-services-key"), ("x-api-key", "the-services-key")]);
    expected.sort_unstable();
    assert_eq!(got, expected);
}

#[tokio::test]
async fn the_turns_token_works_in_either_place_for_a_key() {
    let (service, seen) = service(ok).await;
    let door = open(service, Network::default()).unwrap();
    assert_eq!(message(&door).bearer_auth(&door.token).send().await.unwrap().status().as_u16(), 200);
    assert_eq!(message(&door).header("x-api-key", &door.token).send().await.unwrap().status().as_u16(), 200);
    assert_eq!(seen.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn a_request_with_the_persons_own_login_or_key_stays_here() {
    let (service, seen) = service(ok).await;
    let over = open(service.clone(), Network::default()).unwrap();
    let old = over.token.clone();
    let door = open(service, Network::default()).unwrap();
    assert_eq!(message(&door).header("x-api-key", &old).send().await.unwrap().status().as_u16(), 200, "while that turn runs");
    drop(over);
    let own = [
        message(&door),
        message(&door).bearer_auth("the-persons-login"),
        message(&door).header("x-api-key", "the-persons-key"),
        message(&door).header("x-api-key", ""),
        message(&door).header("authorization", &door.token),
        message(&door).header("cookie", &door.token),
        message(&door).header("x-api-key", old),
    ];
    for (i, request) in own.into_iter().enumerate() {
        let (status, why) = reason(request.send().await.unwrap()).await;
        assert!(status == 400 && why.starts_with(STOPPED) && why.contains("login or key"), "{i}: {status} {why}");
    }
    assert_eq!(seen.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn turns_at_once_each_reach_their_own_service() {
    let ((one, saw_one), (other, saw_other)) = (service(ok).await, service(ok).await);
    let (one, other) = (open(one, Network::default()).unwrap(), open(Service { key: "another-key".into(), ..other }, Network::default()).unwrap());
    assert_eq!(one.address, other.address, "one relay for the whole process");
    message(&other).header("x-api-key", &other.token).send().await.unwrap();
    assert!(saw_one.lock().unwrap().is_empty());
    assert_eq!(saw_other.lock().unwrap()[0].2["x-api-key"], "another-key");
}

#[tokio::test]
async fn only_requests_to_a_model_are_passed_on() {
    let (service, seen) = service(ok).await;
    let door = open(service, Network::default()).unwrap();
    let with_token = |method, path| ask(&door, method, path).header("x-api-key", &door.token).body(BODY).send();
    for (method, path) in [(Method::POST, "/v1/messages/count_tokens"), (Method::GET, "/v1/models?limit=1000")] {
        assert_eq!(with_token(method, path).await.unwrap().status().as_u16(), 200, "{path}");
    }
    let paths: Vec<(String, String)> = seen.lock().unwrap().iter().map(|(_, path, _, body)| (path.clone(), body.clone())).collect();
    assert_eq!(paths, [("/anthropic/v1/messages/count_tokens".into(), BODY.into()), ("/anthropic/v1/models?limit=1000".into(), String::new())]);
    for (method, path) in [
        (Method::GET, "/v1/messages"),
        (Method::POST, "/v1/models"),
        (Method::POST, "/v1/files"),
        (Method::GET, "/v1/oauth/profile"),
        (Method::GET, "/api/claude_cli/bootstrap"),
        (Method::POST, "/v1/messages/%2e%2e/files"),
        (Method::POST, "/"),
    ] {
        assert_eq!(with_token(method, path).await.unwrap().status().as_u16(), 404, "{path}");
    }
    assert_eq!(seen.lock().unwrap().len(), 2);
}

#[tokio::test]
async fn a_request_that_kael_cannot_read_stays_here() {
    let (service, seen) = service(ok).await;
    let door = open(service, Network::default()).unwrap();
    let post = |body: &'static str| ask(&door, Method::POST, "/v1/messages").header("x-api-key", &door.token).body(body);
    for request in [post("not json"), post(""), post(BODY).header("content-encoding", "gzip"), post(BODY).header("content-encoding", "identity")] {
        let (status, why) = reason(request.send().await.unwrap()).await;
        assert!(status == 400 && why.starts_with(STOPPED), "{status} {why}");
    }
    assert!(seen.lock().unwrap().is_empty());
}

/// Pictures travel in the request.
#[tokio::test]
async fn a_request_of_many_megabytes_goes_through() {
    let (service, seen) = service(ok).await;
    let door = open(service, Network::default()).unwrap();
    let body = format!(r#"{{"messages":"{}"}}"#, "a".repeat(30 * 1024 * 1024));
    let answer = ask(&door, Method::POST, "/v1/messages").header("x-api-key", &door.token).body(body.clone()).send().await.unwrap();
    assert_eq!(answer.status().as_u16(), 200);
    assert!(seen.lock().unwrap()[0].3 == body);
}

#[tokio::test]
async fn the_key_does_not_follow_a_service_to_another_address() {
    let (elsewhere, seen_elsewhere) = service(ok).await;
    let to = elsewhere.address;
    let (moved, _) = service(move || {
        let mut answer = Response::new(Body::empty());
        *answer.status_mut() = StatusCode::TEMPORARY_REDIRECT;
        answer.headers_mut().insert("location", to.parse().unwrap());
        answer
    })
    .await;
    let door = open(moved, Network::default()).unwrap();
    let (status, why) = reason(message(&door).header("x-api-key", &door.token).send().await.unwrap()).await;
    assert!(status == 400 && why.contains("another address"), "{status} {why}");
    assert!(seen_elsewhere.lock().unwrap().is_empty());
}

#[tokio::test]
async fn an_error_of_the_service_comes_back_as_it_is() {
    let (service, _) = service(|| {
        let mut answer = Response::new(Body::from(r#"{"error":"slow down"}"#));
        *answer.status_mut() = StatusCode::TOO_MANY_REQUESTS;
        answer.headers_mut().insert("retry-after", "7".parse().unwrap());
        answer.headers_mut().insert("set-cookie", "a=b".parse().unwrap());
        answer
    })
    .await;
    let door = open(service, Network::default()).unwrap();
    let answer = message(&door).header("x-api-key", &door.token).send().await.unwrap();
    assert_eq!((answer.status().as_u16(), &answer.headers()["retry-after"]), (429, &header::HeaderValue::from_static("7")));
    assert!(!answer.headers().contains_key("set-cookie"));
    assert_eq!(answer.text().await.unwrap(), r#"{"error":"slow down"}"#);
}

/// The second half is only made once the first has come through.
#[tokio::test]
async fn an_answer_comes_back_while_it_is_written() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let (more, mut wanted) = tokio::sync::mpsc::channel::<()>(1);
    tokio::spawn(async move {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut got = [0; 4096];
        let _ = socket.read(&mut got).await;
        socket.write_all(b"HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ntransfer-encoding: chunked\r\n\r\n5\r\nfirst\r\n").await.unwrap();
        wanted.recv().await;
        socket.write_all(b"6\r\nsecond\r\n0\r\n\r\n").await.unwrap();
    });
    let door = open(Service { address, key: "k".into(), app: None }, Network::default()).unwrap();
    let mut answer = message(&door).header("x-api-key", &door.token).send().await.unwrap();
    assert_eq!(answer.headers()["content-type"], "text/event-stream");
    let first = tokio::time::timeout(Duration::from_secs(20), answer.chunk()).await.expect("the first half does not wait for the second");
    assert_eq!(first.unwrap().unwrap(), "first");
    more.send(()).await.unwrap();
    assert_eq!(answer.chunk().await.unwrap().unwrap(), "second");
}

#[tokio::test]
async fn a_service_that_cannot_be_reached_says_why_without_its_address() {
    let nobody = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
    let door = open(Service { address: format!("http://{nobody}/secret-path"), key: "the-services-key".into(), app: None }, Network::default()).unwrap();
    let (status, why) = reason(message(&door).header("x-api-key", &door.token).send().await.unwrap()).await;
    assert!(status == 502 && why.starts_with(UNREACHED) && why.len() > 40, "{status} {why}");
    assert!(!why.contains("secret-path") && !why.contains("the-services-key"), "{why}");
}

#[test]
fn only_claude_codes_version_goes_along() {
    assert_eq!(program("claude-cli/2.1.358 (external, claude-desktop, client-app/our-app)", None), "claude-cli/2.1.358 (external, sdk-cli)");
    assert_eq!(program("claude-cli/2.1me@example.com", None), "claude-cli/2.1 (external, sdk-cli)");
    assert_eq!(program("claude-cli/2.1.358 (external, sdk-cli)", Some("kael/1.0")), "claude-cli/2.1.358 (external, sdk-cli, client-app/kael/1.0)");
    for other in ["", "me@example.com", "claude-cli/me"] {
        assert_eq!(program(other, None), "kael");
    }
}

/// Made for this test; its key was never kept.
const CERTIFICATE: &str = "-----BEGIN CERTIFICATE-----\n\
    MIIBgDCCASWgAwIBAgIUHs7GkQ/l3aeAW0bw5kS9fqWU9KEwCgYIKoZIzj0EAwIw\n\
    FDESMBAGA1UEAwwJS2FlbCB0ZXN0MCAXDTI2MTIyNTE5NDAyM1oYDzIxMjYxMjAx\n\
    MTk0MDIzWjAUMRIwEAYDVQQDDAlLYWVsIHRlc3QwWTATBgcqhkjOPQIBBggqhkjO\n\
    PQMBBwNCAATvO/U1x9AVHGIWfP1pmEArRvJ0ZHFWg5GsE/UHUsV/NjZLkQ3fENMT\n\
    IbpC1NLKVyt2p2uO3Rtpa+0+muY5QTkuo1MwUTAdBgNVHQ4EFgQUCMuFMVOmDcv4\n\
    OG2G4DGWFYTgtcEwHwYDVR0jBBgwFoAUCMuFMVOmDcv4OG2G4DGWFYTgtcEwDwYD\n\
    VR0TAQH/BAUwAwEB/zAKBggqhkjOPQQDAgNJADBGAiEA27xAY6oUMSBh6M6cqafF\n\
    RYNGdh+Od/zevfDblc+xvCUCIQDii0jNS0fea0d41+TUmkCvdQp+oPBIiatRoS+f\n\
    3IBHLQ==\n\
    -----END CERTIFICATE-----\n";

#[test]
fn a_damaged_certificate_does_not_keep_the_turn_from_starting() {
    assert_eq!(certificates(format!("# ours\n{CERTIFICATE}text\n{CERTIFICATE}").as_bytes()).len(), 2);
    let dir = kael_testkit::temp_folder::Dir::new();
    for pem in ["-----BEGIN CERTIFICATE-----\nAAAA\n-----END CERTIFICATE-----\n", "-----BEGIN CERTIFICATE-----\n*\n-----END CERTIFICATE-----\n", "", "\u{0}"] {
        dir.write("ca.pem", &format!("{pem}{CERTIFICATE}"));
        let network = Network { extra_certificates: Some(dir.path().join("ca.pem")), ..Network::default() };
        assert!(network.client(&network.extra_pem()).is_ok(), "{pem:?}");
    }
}

#[test]
fn exceptions_from_a_proxy_are_put_as_the_client_knows_them() {
    assert_eq!(without_ports(" *.corp.example, a.example:443 .b.example:443\t10.0.0.0/8,[::1] * c.example:8080"), ".corp.example,a.example,.b.example,10.0.0.0/8,[::1],*,c.example:8080");
}

/// `lasts` keeps `claude` from trying for minutes what cannot work.
#[tokio::test]
async fn a_connection_that_cannot_work_is_not_tried_again() {
    let service = Service { address: "https://service.example".into(), key: "k".into(), app: None };
    let socks = Network { proxy: Some("socks5://127.0.0.1:1".into()), ..Network::default() };
    let door = open(service, socks).unwrap();
    let (status, why) = reason(message(&door).header("x-api-key", &door.token).send().await.unwrap()).await;
    assert!(status == 400 && why.starts_with(UNREACHED), "{status} {why}");
    assert!(lasts("tunnel error: proxy authorization required") && lasts("client error (Connect): invalid peer certificate: UnknownIssuer") && !lasts("Connection refused (os error 111)"));
}

#[tokio::test]
async fn the_persons_proxy_is_used_but_for_the_hosts_they_except() {
    let (proxy, seen) = service(ok).await;
    let proxy = proxy.address.trim_end_matches("/anthropic").to_string();
    let network = |not_by_proxy: &str| Network { proxy: Some(proxy.clone()), not_by_proxy: not_by_proxy.into(), extra_certificates: Some("/no/such/file".into()) };
    let far = Service { address: "http://service.invalid".into(), key: "k".into(), app: None };
    let door = open(far.clone(), network("other.example")).unwrap();
    assert_eq!(message(&door).header("x-api-key", &door.token).send().await.unwrap().status().as_u16(), 200);
    assert_eq!(seen.lock().unwrap()[0].1, "http://service.invalid/v1/messages");
    let door = open(far, network("service.invalid,other.example")).unwrap();
    assert_eq!(message(&door).header("x-api-key", &door.token).send().await.unwrap().status().as_u16(), 502, "straight to a host that is not there");
    assert_eq!(seen.lock().unwrap().len(), 1);
}

/// OpenCode's docs ask clients of Go for a stable id of each conversation, and know this header.
#[tokio::test]
async fn only_a_service_that_asks_who_calls_is_told_which_conversation_it_is() {
    for (app, want) in [(Some("kael/1".to_string()), Some("c-1")), (None, None)] {
        let (service, seen) = service(ok).await;
        let door = open(Service { app, ..service }, Network::default()).unwrap();
        message(&door).header("x-api-key", &door.token).header("x-claude-code-session-id", "c-1").header("user-agent", "claude-cli/2.1.358").send().await.unwrap();
        let seen = seen.lock().unwrap();
        let header = |name: &str| seen[0].2.get(name).and_then(|v| v.to_str().ok());
        assert_eq!(header("x-claude-code-session-id"), want);
        assert_eq!(header("user-agent").is_some_and(|agent| agent.contains("client-app/kael/1")), want.is_some());
    }
}
