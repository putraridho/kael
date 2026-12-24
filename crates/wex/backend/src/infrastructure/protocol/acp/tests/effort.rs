//! Antigravity's effort: set only through an effort option its session advertises.

use super::*;

/// Opens a session whose `session/new` answer carries `config_options`, and returns what is
/// sent after `session/set_mode` is answered.
fn after_mode(effort: Option<crate::Effort>, config_options: Value) -> Value {
    let mut acp = Acp::default();
    if let Some(effort) = effort {
        acp.set_effort(effort);
    }
    acp.start(&request(Mode::Edit, None));
    acp.parse(&json!({"id":1,"result":{"protocolVersion":1}}));
    acp.drain();
    acp.parse(&json!({"id":2,"result":{"sessionId":"s","modes":{"availableModes":[{"id":"default"},{"id":"accept-edits"}]},
        "configOptions":config_options}}));
    acp.drain();
    acp.parse(&json!({"id":3,"result":{}}));
    acp.drain();
    acp.parse(&json!({"id":4,"result":{}}));
    serde_json::from_str(&acp.drain()[0]).unwrap()
}

fn thought_level() -> Value {
    json!([{"id":"model","category":"model","type":"select","currentValue":"m","options":[{"value":"m","name":"M"}]},
        {"id":"thinking","name":"Thinking","category":"thought_level","type":"select","currentValue":"medium","options":[
            {"value":"low","name":"Low"},{"value":"medium","name":"Medium"},{"value":"high","name":"High"}]}])
}

#[test]
fn an_advertised_thought_level_is_set_to_the_turns_effort_before_the_prompt() {
    let sent = after_mode(Some(crate::Effort::High), thought_level());
    assert_eq!(sent["method"], "session/set_config_option");
    assert_eq!(sent["params"], json!({"sessionId":"s","configId":"thinking","value":"high"}));
    let mut acp = Acp::default();
    acp.set_effort(crate::Effort::High);
    setup_with_options(&mut acp, thought_level());
    acp.parse(&json!({"id":6,"result":{"configOptions":[]}}));
    let prompt: Value = serde_json::from_str(&acp.drain()[0]).unwrap();
    assert_eq!(prompt["method"], "session/prompt");
}

#[test]
fn grouped_values_and_names_are_matched_too() {
    let grouped = json!([{"id":"effort","type":"select","currentValue":"e-2","options":[
        {"group":"g","name":"Levels","options":[{"value":"e-1","name":"Low"},{"value":"e-2","name":"Medium"}]}]}]);
    let sent = after_mode(Some(crate::Effort::Low), grouped);
    assert_eq!(sent["params"], json!({"sessionId":"s","configId":"effort","value":"e-1"}));
}

#[test]
fn without_an_advertised_option_or_a_listed_value_the_prompt_goes_straight_out() {
    for (effort, options) in [
        (Some(crate::Effort::High), json!(null)),
        (Some(crate::Effort::High), json!([{"id":"speed","category":"speed","type":"select","currentValue":"x","options":[{"value":"x","name":"X"}]}])),
        (Some(crate::Effort::Low), json!([{"id":"thinking","category":"thought_level","type":"select","currentValue":"high","options":[{"value":"high","name":"High"}]}])),
        (None, thought_level()),
    ] {
        assert_eq!(after_mode(effort, options)["method"], "session/prompt");
    }
}

fn setup_with_options(acp: &mut Acp, options: Value) {
    acp.start(&request(Mode::Edit, None));
    acp.parse(&json!({"id":1,"result":{"protocolVersion":1}}));
    acp.parse(&json!({"id":2,"result":{"sessionId":"s","modes":{"availableModes":[{"id":"accept-edits"}]},"configOptions":options}}));
    acp.parse(&json!({"id":3,"result":{}}));
    acp.parse(&json!({"id":4,"result":{}}));
    acp.drain();
}
