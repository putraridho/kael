//! `AskUserQuestion`: the control request and the reply that answers it.

use super::*;
use kael_approval::domain::question::{self, Answer, QuestionRequest};

fn control_request(input: Value) -> String {
    json!({"type":"control_request","request_id":"ask-1","request":{"subtype":"can_use_tool","tool_name":"AskUserQuestion","input":input}}).to_string()
}

fn two_questions() -> Value {
    json!({"questions":[
        {"question":"Which library?","header":"Library","multiSelect":false,"options":[
            {"label":"serde","description":"derive based"},{"label":"miniserde","description":"small","preview":"ignored"}]},
        {"question":"Which checks?","header":"Checks","multiSelect":true,"options":[
            {"label":"fmt","description":"format"},{"label":"test","description":"unit tests"},{"label":"lint","description":"clippy"}]}
    ]})
}

fn asked(line: &str) -> QuestionRequest {
    match session().parse_line(line).into_iter().next().expect("one event") {
        Event::QuestionRequest(r) => r,
        e => panic!("{e:?}"),
    }
}

fn reply_of(req: &QuestionRequest, answers: &[Answer]) -> Value {
    json_of(&session().question_response(req, answers).unwrap())
}

#[test]
fn the_tool_call_becomes_questions_and_not_a_tool_approval() {
    let req = asked(&control_request(two_questions()));
    assert_eq!(req.id, "ask-1");
    assert_eq!(req.questions.len(), 2);
    let first = &req.questions[0];
    assert_eq!((first.header.as_str(), first.text.as_str(), first.multi_select), ("Library", "Which library?", false));
    assert_eq!(first.options.iter().map(|o| (o.label.as_str(), o.description.as_str())).collect::<Vec<_>>(), [("serde", "derive based"), ("miniserde", "small")]);
    assert!(req.questions[1].multi_select);
    let events = session().parse_line(&control_request(two_questions()));
    assert!(events.iter().all(|e| !matches!(e, Event::PermissionRequest(_))), "{events:?}");
}

#[test]
fn a_request_with_unreadable_questions_still_comes_back_with_none() {
    for input in [json!({}), json!({"questions":"nope"}), json!({"questions":[{"header":"x"}]})] {
        let req = asked(&control_request(input));
        assert!(req.questions.is_empty());
        let reply = reply_of(&req, &[]);
        assert_eq!(reply["response"]["response"], json!({"behavior":"deny","message":question::MALFORMED}));
    }
}

#[test]
fn other_tools_and_other_requests_are_not_questions() {
    let bash = json!({"type":"control_request","request_id":"r","request":{"subtype":"can_use_tool","tool_name":"Bash","input":{"command":"ls"}}}).to_string();
    assert!(matches!(session().parse_line(&bash)[..], [Event::PermissionRequest(_)]));
}

#[test]
fn answers_are_sent_with_the_original_input_under_the_exact_question_text() {
    let req = asked(&control_request(two_questions()));
    let answers = [
        Answer::label("serde"),
        Answer::Picked { labels: vec!["fmt".into(), "lint".into()], other: Some("doc".into()) },
    ];
    let reply = reply_of(&req, &answers);
    assert_eq!(reply["type"], "control_response");
    assert_eq!(reply["response"]["subtype"], "success");
    assert_eq!(reply["response"]["request_id"], "ask-1");
    let allow = &reply["response"]["response"];
    assert_eq!(allow["behavior"], "allow");
    assert_eq!(allow["updatedInput"]["answers"], json!({"Which library?":"serde","Which checks?":"fmt, lint, doc"}));
    let mut echoed = allow["updatedInput"].clone();
    echoed.as_object_mut().unwrap().remove("answers");
    assert_eq!(echoed, two_questions(), "the rest of the input comes back unchanged");
}

#[test]
fn free_text_other_is_the_typed_text() {
    let req = asked(&control_request(two_questions()));
    let reply = reply_of(&req, &[Answer::other("something else"), Answer::label("test")]);
    assert_eq!(reply["response"]["response"]["updatedInput"]["answers"]["Which library?"], "something else");
}

#[test]
fn declining_and_nobody_there_deny_with_a_message() {
    let req = asked(&control_request(two_questions()));
    let declined = reply_of(&req, &[Answer::label("serde"), Answer::Declined]);
    assert_eq!(declined["response"]["response"], json!({"behavior":"deny","message":question::DECLINED}));
    let nobody = reply_of(&req, &[Answer::NobodyThere]);
    assert_eq!(nobody["response"]["response"], json!({"behavior":"deny","message":question::NOBODY_THERE}));
}

#[test]
fn cancellation_is_explicit_and_duplicate_text_is_not_silently_overwritten() {
    let mut req = asked(&control_request(two_questions()));
    let cancelled = reply_of(&req, &[Answer::Cancelled]);
    assert_eq!(cancelled["response"]["response"]["message"], question::CANCELLED);
    req.questions[1].text = req.questions[0].text.clone();
    let reply = reply_of(&req, &[Answer::label("serde"), Answer::label("test")]);
    assert_eq!(reply["response"]["response"], json!({"behavior":"deny","message":question::MALFORMED}));
}

#[test]
fn display_labels_are_joined_only_by_the_claude_adapter() {
    let mut req = asked(&control_request(two_questions()));
    req.questions[0].options[0].value = "stable-serde".into();
    let reply = reply_of(&req, &[Answer::label("stable-serde"), Answer::label("test")]);
    assert_eq!(reply["response"]["response"]["updatedInput"]["answers"]["Which library?"], "serde");
}
