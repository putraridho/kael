use axum::extract::{Json, State};
use axum::http::{HeaderMap, StatusCode};
use serde_json::{json, Value};

use super::check_handlers::{orchestrate_check, worker_check, OrchCheck, WorkerCheck};
use super::kept_here::{self, FOLDER_HEADER};
use super::golden_rig::{anthropic_answers, jev_answers, Rig};

const TITLE: &str = r#"{"model":"jev-code","max_tokens":5,"messages":[{"role":"user","content":"name this chat"}]}"#;

fn in_folder(folder: &str) -> String {
    json!({"model": "jev-code", "max_tokens": 5, "system": format!("# Environment\n - Primary working directory: {folder}\n"), "messages": [{"role": "user", "content": "fix it"}]}).to_string()
}

fn message(body: &[u8]) -> String {
    serde_json::from_slice::<Value>(body).unwrap()["error"]["message"].as_str().unwrap().to_string()
}

#[tokio::test]
async fn nothing_reaches_anthropic_while_the_person_keeps_everything_here() {
    let rig = Rig::keeping_here("kept", jev_answers, anthropic_answers, Box::new(|_| Some("local-only mode is on".into()))).await;
    for body in [TITLE, &in_folder("/home/u/app"), "not json"] {
        let (status, _, answer) = rig.send_response("s", Some("p"), "main", body).await;
        assert_eq!((status, message(&answer).as_str()), (StatusCode::BAD_REQUEST, "Kael sent nothing: local-only mode is on"));
    }
    assert!(rig.upstream.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_project_that_keeps_everything_here_is_remembered_for_its_session() {
    let private = |folder: Option<&std::path::Path>| folder.is_some_and(|f| f.ends_with("private")).then(|| "local-only mode is on".to_string());
    let rig = Rig::keeping_here("kept-project", jev_answers, anthropic_answers, Box::new(private)).await;
    assert_eq!(rig.send_response("a", Some("p1"), "main", &in_folder("/home/u/private")).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(rig.send_response("a", None, "auxiliary", TITLE).await.0, StatusCode::BAD_REQUEST, "the title request does not name the folder");
    let orchestrate = OrchCheck { prompt: "do two things".into(), context: String::new(), session: "a".into() };
    assert_eq!(orchestrate_check(State(rig.app.clone()), HeaderMap::new(), Json(orchestrate)).await["skipped"], "local-only mode is on");
    let worker = WorkerCheck { prompt: "one of them".into(), session: "a".into(), tool_use_id: String::new() };
    assert_eq!(worker_check(State(rig.app.clone()), HeaderMap::new(), Json(worker)).await["reason"], "local-only mode is on");
    assert!(rig.upstream.lock().unwrap().is_empty());
    assert_eq!(rig.send_response("b", Some("p1"), "main", &in_folder("/home/u/open")).await.0, StatusCode::OK, "another project is not held back");
}

#[tokio::test]
async fn the_folder_a_session_was_started_in_counts_from_its_first_request() {
    let private = |folder: Option<&std::path::Path>| folder.is_some_and(|f| f == std::path::Path::new("/home/u/privé")).then(|| "local-only mode is on".to_string());
    let rig = Rig::keeping_here("kept-from-start", jev_answers, anthropic_answers, Box::new(private)).await;
    let hex: String = "/home/u/privé".bytes().map(|b| format!("{b:02x}")).collect();
    let headers: HeaderMap = [(FOLDER_HEADER.parse().unwrap(), hex.parse().unwrap())].into_iter().collect();
    let title: Value = serde_json::from_str(TITLE).unwrap();
    assert!(kept_here::why(&rig.app, &headers, Some("new"), Some(&title)).await.is_some());
    let check = OrchCheck { prompt: "do two things".into(), context: String::new(), session: "new".into() };
    assert_eq!(orchestrate_check(State(rig.app.clone()), headers, Json(check)).await["skipped"], "local-only mode is on");
    for spoiled in ["zz", "2", "ff"] {
        let headers: HeaderMap = [(FOLDER_HEADER.parse().unwrap(), spoiled.parse().unwrap())].into_iter().collect();
        assert_eq!(kept_here::why(&rig.app, &headers, None, Some(&title)).await, None, "{spoiled}");
    }
}

#[tokio::test]
async fn a_session_that_moves_to_a_private_project_stays_here_from_then_on() {
    let private = |folder: Option<&std::path::Path>| folder.is_some_and(|f| f.ends_with("private")).then(|| "local-only mode is on".to_string());
    let rig = Rig::keeping_here("kept-moved", jev_answers, anthropic_answers, Box::new(private)).await;
    assert_eq!(rig.send_response("m", Some("p1"), "main", &in_folder("/home/u/open")).await.0, StatusCode::OK);
    assert_eq!(rig.send_response("m", Some("p2"), "main", &in_folder("/home/u/private")).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(rig.send_response("m", None, "auxiliary", TITLE).await.0, StatusCode::BAD_REQUEST, "the title request names no folder");
    assert_eq!(rig.upstream.lock().unwrap().len(), 1);
}
