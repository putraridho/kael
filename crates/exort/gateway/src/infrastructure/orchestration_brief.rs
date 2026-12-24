//! Reading the kael-orchestrate brief out of an Anthropic request body.

use serde_json::Value;

use crate::domain::orchestration_brief::has_orchestrate_block;

/// Whether the turn that this request starts carries the kael-orchestrate brief: the
/// marker in any user message after the last assistant one, reminders included (the
/// brief may arrive wrapped in one, or as its own block or message).
pub fn is_orchestrated(req: &Value) -> bool {
    let Some(msgs) = req.get("messages").and_then(Value::as_array) else { return false };
    msgs.iter()
        .rev()
        .take_while(|m| m.get("role").and_then(Value::as_str) != Some("assistant"))
        .filter(|m| m.get("role").and_then(Value::as_str) == Some("user"))
        .any(|m| match m.get("content") {
            Some(Value::String(s)) => has_orchestrate_block(s),
            Some(Value::Array(blocks)) => blocks
                .iter()
                .filter_map(|b| b.get("text").and_then(Value::as_str))
                .any(has_orchestrate_block),
            _ => false,
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn orchestration_marker_is_found_wherever_the_brief_lands() {
        let brief = "<kael-orchestrate>plan, delegate, review</kael-orchestrate>";
        let before = json!([{"role": "user", "content": "old task"}, {"role": "assistant", "content": "done"}]);
        let with = |tail: Value| {
            let mut m = before.as_array().unwrap().clone();
            m.extend(tail.as_array().unwrap().iter().cloned());
            json!({ "messages": m })
        };
        assert!(is_orchestrated(&with(json!([{"role": "user", "content": [{"type": "text", "text": "build X"}, {"type": "text", "text": brief}]}]))));
        assert!(is_orchestrated(&with(json!([{"role": "user", "content": format!("build X\n<system-reminder>{brief}</system-reminder>")}]))));
        assert!(is_orchestrated(&with(json!([{"role": "user", "content": "build X"}, {"role": "user", "content": brief}]))));
        assert!(!is_orchestrated(&with(json!([{"role": "user", "content": "build X"}]))));
        let older = "<jev-orchestrate>plan, delegate, review</jev-orchestrate>";
        assert!(is_orchestrated(&with(json!([{"role": "user", "content": format!("build X {older}")}]))), "an older mod's brief");
        let earlier = json!({ "messages": [
            {"role": "user", "content": format!("old task {brief}")},
            {"role": "assistant", "content": "done"},
            {"role": "user", "content": "thanks"},
        ]});
        assert!(!is_orchestrated(&earlier));
    }
}
