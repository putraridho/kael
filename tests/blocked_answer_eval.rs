//! How often the blocked-answer check would move a turn that had answered (a false positive)
//! or keep one its environment stopped (a miss), on labelled answers in
//! `eval/blocked_answers.json` and on the routing eval requests read as answers.

use kael::backend::domain::blocked_answer::{blocked_by, BlockedBy, Evidence};
use serde_json::Value;

fn kind(name: &str) -> BlockedBy {
    match name {
        "network" => BlockedBy::Network,
        "permission" => BlockedBy::Permission,
        "sandbox" => BlockedBy::Sandbox,
        "tool_cancelled" => BlockedBy::ToolCancelled,
        "missing_tool" => BlockedBy::MissingTool,
        other => panic!("unknown kind {other}"),
    }
}

fn check(answer: &str, failed: &[String]) -> Option<BlockedBy> {
    blocked_by(&Evidence { answer, failed_tools: failed, plan_mode: false })
}

#[test]
fn labelled_answers_have_no_false_positives_and_few_misses() {
    let set: Value = serde_json::from_str(include_str!("../eval/blocked_answers.json")).unwrap();
    let mut false_positives = Vec::new();
    for case in set["negative"].as_array().unwrap() {
        let answer = case["answer"].as_str().unwrap();
        if let Some(by) = check(answer, &[]) {
            false_positives.push(format!("{by:?}: {answer}"));
        }
    }
    let requests: Value = serde_json::from_str(include_str!("../eval/cases.json")).unwrap();
    for case in requests.as_array().unwrap() {
        let text = case["request"].as_str().unwrap();
        if let Some(by) = check(text, &[]) {
            false_positives.push(format!("{by:?}: {text}"));
        }
    }
    let positives = set["positive"].as_array().unwrap();
    let (mut misses, mut wrong_kind) = (Vec::new(), Vec::new());
    for case in positives {
        let answer = case["answer"].as_str().unwrap();
        let failed: Vec<String> = case["failed_tools"].as_array().unwrap().iter().map(|t| t.as_str().unwrap().to_string()).collect();
        match check(answer, &failed) {
            None => misses.push(answer.to_string()),
            Some(by) if by != kind(case["expect"].as_str().unwrap()) => wrong_kind.push(format!("{by:?}: {answer}")),
            Some(_) => {}
        }
    }
    let negatives = set["negative"].as_array().unwrap().len() + requests.as_array().unwrap().len();
    eprintln!("blocked answers: {} of {negatives} negatives flagged, {} of {} positives missed, {} with another kind", false_positives.len(), misses.len(), positives.len(), wrong_kind.len());
    assert!(false_positives.is_empty(), "false positives:\n{}", false_positives.join("\n"));
    assert!(misses.len() * 10 <= positives.len(), "more than 10% missed:\n{}", misses.join("\n"));
    assert!(wrong_kind.len() * 10 <= positives.len(), "more than 10% with another kind:\n{}", wrong_kind.join("\n"));
}
