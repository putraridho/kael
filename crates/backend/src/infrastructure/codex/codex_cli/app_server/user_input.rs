//! Codex agent questions. IDs and answer arrays stay intact on the wire.
//! Reference: openai/codex app-server-protocol/schema/typescript/v2/
//! ToolRequestUserInput{Params,Question,Response,Answer}.ts (2026-12-16).

use serde_json::{json, Value};
use kael_approval::domain::question::{Answer, Question, QuestionOption, QuestionRequest};

pub(super) fn request(id: String, params: &Value) -> Option<QuestionRequest> {
    let list = params["questions"].as_array()?;
    if list.is_empty() { return None; }
    let mut ids = std::collections::HashSet::new();
    let questions = list.iter().map(|q| {
        let id = q["id"].as_str()?;
        if id.is_empty() || !ids.insert(id) || q["isSecret"] == true { return None; }
        let text = q["question"].as_str()?.to_string();
        if text.trim().is_empty() { return None; }
        let options = match &q["options"] {
            Value::Null => Vec::new(),
            Value::Array(options) => options.iter().map(|o| Some(QuestionOption {
                value: o["label"].as_str()?.to_string(),
                label: o["label"].as_str()?.to_string(),
                description: o["description"].as_str().unwrap_or_default().to_string(),
            })).collect::<Option<Vec<_>>>()?,
            _ => return None,
        };
        let allow_other = q["isOther"] == true || options.is_empty();
        Some(Question { id: id.to_string(), allow_other, header: q["header"].as_str().unwrap_or_default().to_string(), text, options, multi_select: false })
    }).collect::<Option<Vec<_>>>()?;
    Some(QuestionRequest { id, questions, input: Default::default() })
}

/// Empty answers are Codex's skipped/unavailable response. Never turn a cancellation
/// into text that might be mistaken for the person's choice.
pub(super) fn result(req: &QuestionRequest, answers: &[Answer]) -> Value {
    let kael_approval::domain::question::Reply::Answered(answers) = kael_approval::domain::question::reply(req, answers)
        else { return json!({"answers": {}}) };
    let result: serde_json::Map<String, Value> = answers.into_iter().map(|a| {
        let values: Vec<String> = a.values.into_iter().chain(a.text).collect();
        (a.id, json!({"answers": values}))
    }).collect();
    json!({"answers":result})
}
