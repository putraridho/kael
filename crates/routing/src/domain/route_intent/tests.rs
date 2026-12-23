use super::*;
use ProviderId::{Claude, Codex, Gemini, Grok};

/// The session after each message in turn, and the intent of the last one.
fn after(messages: &[&str]) -> (SessionAsks, RouteIntent) {
    let mut session = SessionAsks::default();
    let mut intent = RouteIntent::default();
    for message in messages {
        let read = PromptRoute::read(message);
        let cleared = session.take(&read);
        intent = RouteIntent::new(read, &session, cleared);
    }
    (session, intent)
}

#[test]
fn a_one_off_ask_holds_for_its_turn_only() {
    let (session, intent) = after(&["use codex"]);
    assert!(session.is_empty());
    assert_eq!(intent.want(), Some((&Pin::Provider(Codex), Span::Turn)));
    assert_eq!(RouteIntent::standing(&session), RouteIntent::default());
}

#[test]
fn a_lasting_ask_holds_until_routing_is_handed_back() {
    let (session, intent) = after(&["never use claude", "fix the parser", "add a test"]);
    assert_eq!(session.describe().as_deref(), Some("avoid claude"));
    assert!(intent.rules_out(Claude, "claude-sonnet-5-5") && intent.rules_out(Gemini, "claude-opus-5-5-high"));
    assert!(RouteIntent::standing(&session).rules_out(Claude, "claude-haiku-5-5"));
    for back in ["back to auto", "you choose", "lupakan", "use anything"] {
        let (session, intent) = after(&["never use claude", "from now on use codex", back]);
        assert!(session.is_empty(), "{back}");
        assert!(!intent.rules_out(Claude, "claude-sonnet-5-5") && intent.want().is_none(), "{back}");
        assert_eq!(intent.clauses(), ["back to automatic routing, as you asked"], "{back}");
    }
    let (_, nothing_to_drop) = after(&["you choose"]);
    assert!(nothing_to_drop.clauses().is_empty());
}

#[test]
fn the_later_word_wins_within_the_session() {
    let (session, _) = after(&["from now on use codex", "never use codex"]);
    assert_eq!(session.describe().as_deref(), Some("avoid codex"));
    let (session, _) = after(&["never use codex", "from now on use codex"]);
    assert_eq!(session.describe().as_deref(), Some("use codex"));
    let (session, intent) = after(&["never use claude", "from now on use opus"]);
    assert_eq!(session.describe().as_deref(), Some("use claude-opus-5-6 · avoid claude"));
    assert!(!intent.rules_out(Claude, "claude-opus-5-6") && intent.rules_out(Claude, "claude-sonnet-5-6"));
    let (session, _) = after(&["never use opus", "always use opus"]);
    assert_eq!(session.describe().as_deref(), Some("use claude-opus-5-6"));
}

#[test]
fn the_message_comes_before_the_session_and_the_session_before_the_pin() {
    let (_, intent) = after(&["from now on use codex", "use grok for this"]);
    assert_eq!(intent.want(), Some((&Pin::Provider(Grok), Span::Turn)));
    let (session, intent) = after(&["from now on use codex", "not codex this time"]);
    assert_eq!(intent.want(), None);
    assert_eq!(session.describe().as_deref(), Some("use codex"));
    assert_eq!(intent.replaces(&Pin::Provider(Codex)), Some(Pin::Auto));

    let (_, intent) = after(&["never use claude", "use opus"]);
    assert!(!intent.rules_out(Claude, "claude-opus-5-6") && intent.rules_out(Claude, "claude-sonnet-5-6"));

    let (_, intent) = after(&["from now on use codex"]);
    assert_eq!(intent.replaces(&Pin::Provider(Claude)), Some(Pin::Provider(Codex)));
    assert_eq!(intent.replaces(&Pin::Model(Codex, "gpt-6-luna".into())), None, "asking for the pinned model's provider keeps the model");
    let (_, intent) = after(&["never use claude"]);
    assert_eq!(intent.replaces(&Pin::Provider(Claude)), Some(Pin::Auto));
    assert_eq!(intent.replaces(&Pin::Provider(Codex)), None);
    let (_, intent) = after(&["avoid opus"]);
    assert_eq!(intent.replaces(&Pin::Provider(Claude)), None, "Claude's other models still serve the pin");
    assert_eq!(intent.replaces(&Pin::Model(Claude, "claude-opus-5-5".into())), Some(Pin::Auto));
    assert_eq!(RouteIntent::default().replaces(&Pin::Provider(Codex)), None);
}

#[test]
fn only_one_target_rules_out_everything_else() {
    let (_, intent) = after(&["from now on only claude"]);
    assert!(intent.rules_out(Codex, "gpt-6.2-sol") && !intent.rules_out(Claude, "claude-sonnet-5-5"));
    assert_eq!(intent.clauses(), ["only claude, as you asked (this session)"]);
    let (_, intent) = after(&["from now on only claude", "use codex for this"]);
    assert!(!intent.rules_out(Codex, "gpt-6.2-sol") && intent.rules_out(Grok, "grok-4.7"));
}

#[test]
fn the_route_line_says_what_was_followed() {
    let (_, intent) = after(&["use codex"]);
    assert_eq!(intent.clauses(), ["using codex as you asked"]);
    let (_, intent) = after(&["never use claude", "use opus"]);
    assert_eq!(intent.clauses(), ["using claude-opus-5-6 as you asked", "not using claude, as you asked (this session)"]);
    let (_, intent) = after(&["from now on use codex", "don't use grok or opus"]);
    assert_eq!(intent.clauses(), ["using codex as you asked (this session)", "not using grok or opus, as you asked"]);
    assert_eq!(intent.avoid_summary().as_deref(), Some("you asked not to use grok or opus"));
    let (_, intent) = after(&["fix the integration with claude"]);
    assert!(intent.clauses().is_empty() && intent.is_empty());
    let (_, intent) = after(&["use claude and codex to compare"]);
    assert_eq!(intent.unclear_clause().as_deref(), Some("your message names several (claude, codex), so none is taken"));
}

#[test]
fn workers_get_every_model_the_turn_may_not_use() {
    let (_, intent) = after(&["never use claude"]);
    let ruled_out = intent.ruled_out_models();
    assert!(ruled_out.contains(&"claude:claude-sonnet-5-5".to_string()) && ruled_out.contains(&"antigravity:claude-opus-5-5-high".to_string()));
    assert!(ruled_out.contains(&"codex:claude-sonnet-5-5".to_string()));
    assert!(!ruled_out.iter().any(|m| m.starts_with("codex:gpt-")));
    assert!(RouteIntent::default().ruled_out_models().is_empty());
}

#[test]
fn a_message_on_its_own_takes_its_lasting_asks_too() {
    let intent = RouteIntent::of_message(PromptRoute::read("from now on never use opus"));
    assert!(intent.rules_out(Claude, "claude-opus-5-5"));
}

#[test]
fn work_that_goes_on_keeps_what_its_message_ruled_out_in_the_same_words() {
    for message in ["fix it, don't use codex", "fix it, avoid gpt-6.1-sol", "fix it, don't use opus", "fix it, only use claude", "only use claude-opus-5-5 here"] {
        let first = RouteIntent::of_message(PromptRoute::read(message));
        assert!(first.avoids(), "{message}");
        let later = RouteIntent::standing(&SessionAsks::default()).avoiding_too(&first.turn_avoids());
        assert_eq!(later.ruled_out_models(), first.ruled_out_models(), "{message}");
        assert_eq!((later.avoid_clauses(), later.avoid_summary()), (first.avoid_clauses(), first.avoid_summary()), "{message}");
    }
    let session = RouteIntent::of_message(PromptRoute::read("from now on don't use codex"));
    assert!(session.avoids() && session.turn_avoids().is_empty(), "the session holds that one itself");
    assert!(RouteIntent::default().avoiding_too(&["nonsense=".into(), "nobody".into()]).is_empty());
}
