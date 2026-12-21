use super::*;
use crate::{ElicitationAnswer, ElicitationKind, ElicitationValue};

fn agent(agent: Agent) -> Acp {
    Acp { agent, session: Some("session".into()), active: true, ..Acp::default() }
}

fn ask(acp: &mut Acp, id: Value, params: Value) -> Vec<Event> {
    acp.parse(&json!({"jsonrpc":"2.0","id":id,"method":"elicitation/create","params":params}))
}

#[test]
fn form_and_url_capabilities_are_explicit() {
    let initialized: Value = serde_json::from_str(&initialize_request()).unwrap();
    assert_eq!(initialized["params"]["clientCapabilities"]["elicitation"], json!({"form":{},"url":{}}));
}

#[test]
fn every_acp_agent_correlates_form_answers_without_permission_rules() {
    for a in [Agent::Antigravity, Agent::Grok, Agent::DeepSeek] {
        let mut acp = agent(a);
        let events = ask(&mut acp, json!("elicit-1"), json!({"sessionId":"session","mode":"form","message":"Ready?",
            "requestedSchema":{"type":"object","properties":{"ready":{"type":"boolean"}},"required":["ready"]}}));
        let [Event::ElicitationRequest(req)] = events.as_slice() else { panic!("{events:?}") };
        assert!(matches!(req.kind, ElicitationKind::Form(_)));
        let line = acp.elicitation_answer(req, &ElicitationAnswer::Accept(vec![("ready".into(), ElicitationValue::Boolean(false))])).unwrap();
        assert_eq!(serde_json::from_str::<Value>(&line).unwrap(), json!({"jsonrpc":"2.0","id":"elicit-1","result":{"action":"accept","content":{"ready":false}}}));
        assert!(acp.elicitation_answer(req, &ElicitationAnswer::Cancel).is_none());
    }
}

#[test]
fn url_decline_cancel_and_withdrawal_are_distinct() {
    for answer in [ElicitationAnswer::Decline, ElicitationAnswer::Cancel] {
        let mut acp = agent(Agent::Grok);
        let events = ask(&mut acp, json!(42), json!({"sessionId":"session","mode":"url","message":"Authorize?","url":"https://example.com/auth","elicitationId":"flow"}));
        let [Event::ElicitationRequest(req)] = events.as_slice() else { panic!() };
        let line = acp.elicitation_answer(req, &answer).unwrap();
        assert_eq!(serde_json::from_str::<Value>(&line).unwrap()["result"]["action"], if matches!(answer, ElicitationAnswer::Decline) { "decline" } else { "cancel" });
    }
    let mut acp = agent(Agent::DeepSeek);
    let events = ask(&mut acp, json!(43), json!({"sessionId":"session","mode":"form","message":"?","requestedSchema":{"type":"object"}}));
    let [Event::ElicitationRequest(req)] = events.as_slice() else { panic!() };
    let cancel = json!({"method":"$/cancel_request","params":{"requestId":43}});
    assert_eq!(acp.parse(&cancel), vec![Event::PermissionWithdrawn { id:"43".into() }]);
    assert!(acp.parse(&cancel).is_empty());
    assert_eq!(serde_json::from_str::<Value>(&acp.drain()[0]).unwrap()["error"]["code"], -32800);
    assert!(acp.elicitation_answer(req, &ElicitationAnswer::Cancel).is_none());
}

#[test]
fn wrong_session_missing_mode_and_request_scope_fail_explicitly() {
    for params in [json!({"sessionId":"other","mode":"form","message":"?"}),
        json!({"sessionId":"session","message":"?"}), json!({"requestId":5,"mode":"form","message":"?"})] {
        let mut acp = agent(Agent::Antigravity);
        assert!(ask(&mut acp, json!(9), params).is_empty());
        assert_eq!(serde_json::from_str::<Value>(&acp.drain()[0]).unwrap()["error"]["code"], -32602);
    }
}
