//! The model's questions: asked through the questioner, never as a tool approval.

use super::*;
use std::future::Future;
use std::pin::Pin;
use std::sync::Mutex;
use kael_approval::domain::question::{Answer, QuestionRequest};
use crate::infrastructure::claude::claude_cli::ClaudeBackend;

struct Asking(String);
impl Backend for Asking {
    fn provider(&self) -> ProviderId { ProviderId::Claude }
    fn command(&self, _: &TurnRequest) -> tokio::process::Command {
        let mut c = tokio::process::Command::new("sh"); c.args(["-c", &self.0]); c
    }
    fn stdin_payload(&self, _: &TurnRequest) -> Option<String> { Some("prompt\n".into()) }
    fn interactive(&self) -> bool { true }
    fn parse_line(&self, line: &str) -> Vec<Event> {
        if let Some(text) = line.trim_end().strip_prefix("FIN:") {
            vec![Event::Finished(Finish { text: text.into(), session_id: None, usage: Usage::default() })]
        } else { ClaudeBackend::claude().in_session().parse_line(line) }
    }
    fn question_response(&self, req: &QuestionRequest, answers: &[Answer]) -> Option<String> {
        ClaudeBackend::claude().in_session().question_response(req, answers)
    }
    fn classify_error(&self, _: &str) -> ErrorKind { ErrorKind::Other }
}

const ASK: &str = r#"echo '{"type":"control_request","request_id":"a1","request":{"subtype":"can_use_tool","tool_name":"AskUserQuestion","input":{"questions":[{"question":"Which?","header":"H","multiSelect":false,"options":[{"label":"A","description":""},{"label":"B","description":""}]}]}}}'"#;

#[derive(Default)]
struct Person { log: Mutex<Vec<String>>, wait: Duration }
impl Approver for Person {
    fn decide<'a>(&'a self, _: &'a PermissionRequest) -> Pin<Box<dyn Future<Output = Decision> + Send + 'a>> { panic!("a question is not a tool approval") }
    fn questioner(&self) -> &dyn Questioner { self }
}
impl Questioner for Person {
    fn ask<'a>(&'a self, req: &'a QuestionRequest) -> Pin<Box<dyn Future<Output = Vec<Answer>> + Send + 'a>> {
        self.log.lock().unwrap().push(format!("asked {}", req.id));
        Box::pin(async move { tokio::time::sleep(self.wait).await; vec![Answer::label("B")] })
    }
    fn withdrawn(&self, req: &QuestionRequest) { self.log.lock().unwrap().push(format!("withdrawn {}", req.id)); }
}

#[tokio::test]
async fn a_question_waits_past_the_idle_timeout_and_is_answered_once() {
    let script = format!("read p; {ASK}; read reply; echo \"FIN:$reply\"");
    let (wait, idle) = if cfg!(windows) { (Duration::from_millis(700), Duration::from_millis(500)) } else { (Duration::from_millis(100), Duration::from_millis(50)) };
    let person = Person { wait, ..Person::default() };
    let out = run_turn_with(&Asking(script), &req(), idle, &mut |_| {}, &person).await.unwrap();
    let reply: serde_json::Value = serde_json::from_str(&out.text).unwrap();
    assert_eq!(reply["response"]["request_id"], "a1");
    assert_eq!(reply["response"]["response"]["behavior"], "allow");
    assert_eq!(reply["response"]["response"]["updatedInput"]["answers"], serde_json::json!({"Which?": "B"}));
    assert_eq!(*person.log.lock().unwrap(), ["asked a1"]);
}

#[tokio::test]
async fn a_run_without_a_person_denies_the_questions_instead_of_hanging() {
    let script = format!("read p; {ASK}; read reply; echo \"FIN:$reply\"");
    let out = run_turn_with(&Asking(script), &req(), Duration::from_secs(2), &mut |_| {}, &NoApprover).await.unwrap();
    let reply: serde_json::Value = serde_json::from_str(&out.text).unwrap();
    let answer = &reply["response"]["response"];
    assert_eq!(answer["behavior"], "deny");
    assert!(answer["message"].as_str().unwrap().contains("no one to answer"), "{answer}");
}

#[tokio::test]
async fn withdrawal_abandons_the_questions_without_writing_an_answer() {
    let script = format!("read p; {ASK}; sleep 0.1; echo '{{\"type\":\"control_cancel_request\",\"request_id\":\"a1\"}}'; echo 'FIN:done'; read late; if [ -n \"$late\" ]; then exit 9; fi");
    let person = Person { wait: Duration::from_secs(60), ..Person::default() };
    let out = run_turn_with(&Asking(script), &req(), Duration::from_secs(2), &mut |_| {}, &person).await.unwrap();
    assert_eq!(out.text, "done");
    assert_eq!(*person.log.lock().unwrap(), ["asked a1", "withdrawn a1"]);
}
