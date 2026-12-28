//! Claude's `AskUserQuestion` tool as the CLI sends it and expects its answer. Keep wire
//! schemas here.
//!
//! It arrives as a `can_use_tool` control request with `tool_name: "AskUserQuestion"` and
//! `input: { questions: [ { question, header, options: [ { label, description, preview? } ],
//! multiSelect } ] }`. The host answers with the usual allow response whose `updatedInput` is
//! the original input plus `answers: { "<question text>": "<chosen label(s)>" }`, or with the
//! usual deny response to skip it (Anthropic's Agent SDK documentation).

use serde_json::{json, Value};

use kael_approval::domain::auto_skip;
use kael_approval::domain::question::{self, Answer, Question, QuestionOption, QuestionRequest, Reply};
use kael_approval::infrastructure::tool_input_wire::{tool_input_from_json, tool_input_to_json};

/// The tool's name in a `can_use_tool` request.
const TOOL: &str = "AskUserQuestion";

/// The model's questions from a `can_use_tool` control request for [`TOOL`]. A request whose
/// questions cannot be read still comes back, with none: the person is not asked and the CLI
/// is told it was malformed, rather than the call being offered as a tool approval.
pub(super) fn request(ev: &Value) -> Option<QuestionRequest> {
    let r = &ev["request"];
    if r["subtype"] != "can_use_tool" || r["tool_name"] != TOOL {
        return None;
    }
    Some(QuestionRequest {
        id: ev["request_id"].as_str()?.to_string(),
        questions: questions(&r["input"]["questions"]).unwrap_or_default(),
        input: tool_input_from_json(&r["input"]),
    })
}

fn questions(list: &Value) -> Option<Vec<Question>> {
    list.as_array()?.iter().enumerate().map(|(i, q)| one(i, q)).collect()
}

fn one(index: usize, q: &Value) -> Option<Question> {
    let options = q["options"].as_array()?.iter().map(|o| {
        Some(QuestionOption { value: o["label"].as_str()?.to_string(), label: o["label"].as_str()?.to_string(), description: o["description"].as_str().unwrap_or_default().to_string() })
    }).collect::<Option<Vec<_>>>()?;
    Some(Question {
        id: index.to_string(),
        allow_other: true,
        header: q["header"].as_str().unwrap_or_default().to_string(),
        text: q["question"].as_str()?.to_string(),
        options,
        multi_select: q["multiSelect"].as_bool().unwrap_or(false),
    })
}

/// The control response line (without the newline) that answers `req`.
pub(super) fn response(req: &QuestionRequest, answers: &[Answer]) -> String {
    let mut texts = std::collections::HashSet::new();
    let reply = if req.questions.iter().any(|q| !texts.insert(&q.text)) {
        Reply::Declined(question::MALFORMED)
    } else { question::reply(req, answers) };
    let answer = match reply {
        Reply::Answered(pairs) => {
            let mut input = tool_input_to_json(&req.input);
            let answers: serde_json::Map<String, Value> = pairs.into_iter().filter_map(|a| {
                let q = req.questions.iter().find(|q| q.id == a.id)?;
                let labels = a.values.iter().map(|v| q.options.iter().find(|o| o.value == *v).map(|o| o.label.as_str()).unwrap_or(v));
                let text = labels.chain(a.text.as_deref().map(str::trim)).collect::<Vec<_>>().join(", ");
                Some((q.text.clone(), json!(text)))
            }).collect();
            if let Some(map) = input.as_object_mut() {
                map.insert("answers".into(), Value::Object(answers));
            }
            json!({ "behavior": "allow", "updatedInput": input })
        }
        Reply::Declined(reason) => json!({ "behavior": "deny", "message": reason }),
        Reply::Cancelled => json!({ "behavior": "deny", "message": question::CANCELLED }),
        Reply::PickYourself => json!({ "behavior": "deny", "message": auto_skip::PICK_YOURSELF }),
        Reply::Unavailable => json!({ "behavior": "deny", "message": question::NOBODY_THERE }),
    };
    json!({ "type": "control_response", "response": { "subtype": "success", "request_id": req.id, "response": answer } }).to_string()
}
