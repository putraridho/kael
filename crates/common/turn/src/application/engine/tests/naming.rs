//! Naming the session: the provisional name at once, then a cheap model's name, saved.

use super::*;
use crate::application::engine::Naming;
use kael_session::domain::session_name::NameSource;

/// A CLI that answers the naming request with a title and every other prompt as usual.
const NAMES_IT: &str = "case \"$FAKE_PROMPT\" in *'You name coding sessions'*) printf 'FIN:Title: **Parser fix.**\\n';; *) printf 'FIN:done\\n';; esac";

fn naming_rig(ready: &[ProviderId], script: &'static str) -> Rig {
    let mut r = rig(ready);
    for p in [Claude, Codex, Gemini, Grok, DeepSeek] {
        r.script(p, script);
    }
    let started = r.started.clone();
    let (scripts, clock, attempt_ms, usage, attached) = (r.scripts.clone(), r.clock.clone(), r.attempt_ms.clone(), r.usage.clone(), r.attached.clone());
    r.engine = std::mem::replace(&mut r.engine, rig(&[]).engine).with_backend_factory(Box::new(move |p| {
        let script = scripts.lock().unwrap()[&p];
        Box::new(fake_cli(p, script, &started, &attached, &clock, &attempt_ms, *usage.lock().unwrap()).with_prompt_env())
    }));
    r
}

fn naming_asks(r: &Rig) -> Vec<Started> {
    r.started().into_iter().filter(|s| s.prompt.contains("You name coding sessions")).collect()
}

#[tokio::test]
async fn the_first_message_names_the_session_at_once_and_a_cheap_model_names_it_properly() {
    let mut r = naming_rig(&[Claude, Codex], NAMES_IT);
    r.engine.name_from_first_message("please review https://github.com/o/api/pull/12 for races");
    assert_eq!((r.engine.sessions.name(), r.engine.sessions.name_source()), (Some("Review api PR #12 for races"), Some(NameSource::FirstMessage)));
    assert_eq!(r.engine.name_session().await, Naming::NotNeeded, "nothing answered yet");
    r.turn("please review https://github.com/o/api/pull/12 for races", want(TaskType::Feature)).await;
    assert!(r.engine.wants_session_name());
    assert_eq!(r.engine.name_session().await, Naming::Named("Parser fix".into()));
    assert_eq!((r.engine.sessions.name(), r.engine.sessions.name_source()), (Some("Parser fix"), Some(NameSource::Generated)));
    let asked = naming_asks(&r);
    assert_eq!(asked.len(), 1);
    let spec = catalog::find(asked[0].provider, &asked[0].model).unwrap();
    assert_ne!(spec.tier, catalog::Tier::Top, "a name never costs a top model");
    assert_eq!(asked[0].session, None, "the naming request resumes no CLI session");
    assert!(asked[0].prompt.contains("api/pull/12"), "the model sees the exchange");
    assert_eq!(r.engine.name_session().await, Naming::NotNeeded, "named once");
    assert_eq!(naming_asks(&r).len(), 1);
}

#[tokio::test]
async fn a_name_the_person_gave_is_never_replaced() {
    let mut r = naming_rig(&[Claude], NAMES_IT);
    r.turn("fix the parser", want(TaskType::Feature)).await;
    r.engine.sessions.set_name(Some("my parser work"));
    assert_eq!(r.engine.name_session().await, Naming::NotNeeded);
    assert!(naming_asks(&r).is_empty(), "no model is asked");
    assert_eq!(r.engine.sessions.name(), Some("my parser work"));
}

#[tokio::test]
async fn a_failed_naming_model_fails_over_and_a_later_turn_tries_again() {
    let mut r = naming_rig(&[Claude, Codex, Gemini], NAMES_IT);
    r.turn("fix the parser", want(TaskType::Feature)).await;
    for p in [Claude, Codex, Gemini] {
        r.script(p, "case \"$FAKE_PROMPT\" in *'You name coding sessions'*) printf 'FAIL:server overloaded\\n';; *) printf 'FIN:done\\n';; esac");
    }
    assert!(matches!(r.engine.name_session().await, Naming::Failed(_)));
    assert!(naming_asks(&r).len() > 1, "the next model was tried");
    assert_eq!((r.engine.sessions.name(), r.engine.sessions.name_source()), (Some("Fix the parser"), Some(NameSource::FirstMessage)), "the provisional name stays");
    assert!(r.engine.wants_session_name(), "still wanted, for a later turn");
    for p in [Claude, Codex, Gemini] {
        r.script(p, NAMES_IT);
    }
    r.engine.runtime = Runtime::for_tests(states_for(&[Claude, Codex, Gemini]).iter().map(|(p, s)| availability(*p, *s)).collect());
    assert_eq!(r.engine.name_session().await, Naming::Named("Parser fix".into()));
}

#[tokio::test]
async fn local_only_privacy_keeps_the_exchange_here_and_the_provisional_name_stays() {
    let mut r = naming_rig(&[Claude, Codex], NAMES_IT);
    r.turn("fix the parser", want(TaskType::Feature)).await;
    r.engine.guards.privacy.set_local_only(true).unwrap();
    assert_eq!(r.engine.name_session().await, Naming::NoModel);
    assert!(naming_asks(&r).is_empty(), "nothing left the machine");
    assert_eq!(r.engine.sessions.name(), Some("Fix the parser"));
}

#[tokio::test]
async fn secrets_are_blanked_before_the_exchange_is_sent_for_a_name() {
    let mut r = naming_rig(&[Claude], NAMES_IT);
    r.turn("set DB_PASSWORD=hunter2hunter2 in the env", want(TaskType::Feature)).await;
    r.engine.name_session().await;
    let asked = naming_asks(&r);
    assert_eq!(asked.len(), 1);
    assert!(!asked[0].prompt.contains("hunter2hunter2"), "{}", asked[0].prompt);
}

