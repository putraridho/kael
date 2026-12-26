//! Going on in a copy of a session, which the agent makes: the original is never loaded.

use super::*;

/// An agent that was told to copy session `orig` and answered `initialize` with `caps`; what it
/// was sent next, and what the turn came to.
fn told_to_copy(agent: Agent, caps: Value) -> (Acp, Vec<Value>, Vec<Event>) {
    let mut acp = Acp::for_agent(agent);
    acp.copy_session();
    acp.start(&request(Mode::Edit, Some("orig")));
    let events = acp.parse(&json!({"id":1,"result":{"protocolVersion":1,"agentCapabilities":caps}}));
    let sent = sent(&mut acp);
    (acp, sent, events)
}

fn sent(acp: &mut Acp) -> Vec<Value> {
    acp.drain().iter().map(|line| serde_json::from_str(line).unwrap()).filter(|m: &Value| m["method"] != "initialize").collect()
}

fn can_not_copy(events: &[Event]) -> bool {
    matches!(events, [Event::Failed { message }] if message == crate::CANT_COPY)
}

#[test]
fn antigravity_goes_on_in_the_session_its_fork_answers_with() {
    let (mut acp, asked, events) = told_to_copy(Agent::Antigravity, json!({"loadSession":true,"sessionCapabilities":{"fork":{}}}));
    assert!(events.is_empty());
    assert_eq!(asked.len(), 1, "{asked:?}");
    assert_eq!((asked[0]["method"].as_str(), asked[0]["params"]["sessionId"].as_str()), (Some("session/fork"), Some("orig")));
    assert_eq!(asked[0]["params"]["cwd"], "/tmp");
    acp.parse(&json!({"id":2,"result":{"sessionId":"copy","modes":{"availableModes":[{"id":"accept-edits"}]}}}));
    assert_eq!(sent(&mut acp)[0]["params"]["sessionId"], "copy");
}

#[test]
fn grok_copies_with_its_own_request_and_loads_the_copy() {
    let (mut acp, asked, events) = told_to_copy(Agent::Grok, json!({"loadSession":true}));
    assert!(events.is_empty());
    assert_eq!(asked.len(), 1, "{asked:?}");
    assert_eq!((asked[0]["method"].as_str(), asked[0]["params"]["sourceSessionId"].as_str()), (Some("_x.ai/session/fork"), Some("orig")));
    let id = asked[0]["id"].clone();
    assert!(acp.parse(&json!({"id":id,"result":{"newSessionId":"copy"}})).is_empty());
    let next = sent(&mut acp);
    assert_eq!((next[0]["method"].as_str(), next[0]["params"]["sessionId"].as_str()), (Some("session/load"), Some("copy")));
    acp.parse(&json!({"id":2,"result":{}}));
    assert_eq!(sent(&mut acp)[0]["params"]["sessionId"], "copy");
}

#[test]
fn an_agent_that_can_not_copy_is_not_given_the_original() {
    let (_, asked, events) = told_to_copy(Agent::Antigravity, json!({"loadSession":true}));
    assert!(asked.is_empty() && can_not_copy(&events), "{asked:?} {events:?}");
    let (mut grok, asked, _) = told_to_copy(Agent::Grok, json!({"loadSession":true}));
    let id = &asked[0]["id"];
    assert!(can_not_copy(&grok.parse(&json!({"id":id,"error":{"code":-32601,"message":"Method not found"}}))));
    let (mut grok, _, _) = told_to_copy(Agent::Grok, json!({"loadSession":true}));
    assert!(can_not_copy(&grok.parse(&json!({"id":id,"result":{}}))));
    assert!(sent(&mut grok).is_empty());
}

#[test]
fn why_grok_refused_a_copy_is_passed_on() {
    let (mut grok, asked, _) = told_to_copy(Agent::Grok, json!({"loadSession":true}));
    let events = grok.parse(&json!({"id":asked[0]["id"],"error":{"code":-32000,"message":"Authentication required"}}));
    assert!(matches!(&events[..], [Event::Failed { message }] if message.contains("Authentication required")), "{events:?}");
}

#[test]
fn without_a_session_to_copy_a_new_one_is_opened() {
    let mut acp = Acp::for_agent(Agent::Grok);
    acp.copy_session();
    acp.start(&request(Mode::Edit, None));
    acp.parse(&json!({"id":1,"result":{"protocolVersion":1}}));
    assert_eq!(sent(&mut acp)[0]["method"], "session/new");
}
