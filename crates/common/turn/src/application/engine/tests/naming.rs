//! Naming the session: the provisional name at once, then a cheap model's name, saved.

use super::*;
use crate::application::engine::{AskedName, Naming, NewName, NoName};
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


/// `/rename` alone: a copy asks, and what came of it.
async fn asks(r: &Rig) -> (Engine, AskedName) {
    let mut copy = r.engine.beside();
    let asked = copy.ask_for_a_name(|| {}).await;
    (copy, asked)
}

fn written() -> AskedName {
    AskedName::Written("Parser fix".into())
}

#[tokio::test]
async fn an_asked_name_comes_from_the_whole_chat_and_replaces_one_the_person_gave() {
    let mut r = naming_rig(&[Claude, Codex], NAMES_IT);
    let (_, none) = asks(&r).await;
    assert_eq!(none, AskedName::None(NoName::NothingAnswered));
    r.turn("write the lexer", want(TaskType::Feature)).await;
    r.turn("now fix the parser", want(TaskType::Feature)).await;
    r.engine.sessions.set_name(Some("my work"));
    let (copy, asked) = asks(&r).await;
    assert_eq!(asked, written());
    let ask = &naming_asks(&r)[0];
    assert!(ask.prompt.contains("write the lexer") && ask.prompt.contains("now fix the parser"), "{}", ask.prompt);
    assert_ne!(catalog::find(ask.provider, &ask.model).unwrap().tier, catalog::Tier::Top, "a name never costs a top model");
    assert_eq!(ask.session, None);
    assert_eq!(r.engine.sessions.name(), Some("my work"), "the copy only asks");
    assert_eq!(r.engine.take_asked_name(&copy, "Parser fix"), NewName::Taken { was: Some("my work".into()) });
    assert_eq!((r.engine.sessions.name(), r.engine.sessions.name_source()), (Some("Parser fix"), Some(NameSource::Generated)));
    assert_eq!(r.engine.take_asked_name(&copy, "Parser fix"), NewName::Same);
    assert_eq!(r.engine.name_session().await, Naming::NotNeeded, "nothing automatic replaces it");
}

#[tokio::test]
async fn a_name_the_person_gives_meanwhile_wins_over_the_one_they_asked_for() {
    let mut r = naming_rig(&[Claude], NAMES_IT);
    r.turn("fix the parser", want(TaskType::Feature)).await;
    let (copy, asked) = asks(&r).await;
    assert_eq!(asked, written());
    r.engine.sessions.set_name(Some("mine"));
    assert_eq!(r.engine.take_asked_name(&copy, "Parser fix"), NewName::NamedMeanwhile);
    assert_eq!(r.engine.sessions.name(), Some("mine"));
}

#[tokio::test]
async fn asking_for_a_name_says_why_none_came() {
    let mut r = naming_rig(&[Claude, Codex], NAMES_IT);
    r.turn("fix the parser", want(TaskType::Feature)).await;
    let mut offline = r.engine.beside();
    offline.runtime = Runtime::for_tests(Vec::new());
    assert_eq!(offline.ask_for_a_name(|| panic!("no model is asked")).await, AskedName::None(NoName::NoModel));
    r.engine.guards.privacy.set_local_only(true).unwrap();
    assert!(matches!(asks(&r).await.1, AskedName::None(NoName::Private(why)) if why.contains("local-only")));
    r.engine.guards.privacy.set_local_only(false).unwrap();
    assert!(naming_asks(&r).is_empty(), "nothing left the machine");
    for p in [Claude, Codex] {
        r.script(p, "printf 'FAIL:server overloaded\\n'");
    }
    assert!(matches!(asks(&r).await.1, AskedName::None(NoName::Failed(why)) if why.contains("overloaded")));
    assert!(naming_asks(&r).len() > 1, "the next model was tried");
}

#[tokio::test]
async fn a_chat_that_touched_what_the_privacy_rules_cover_is_not_sent_for_a_name() {
    let mut r = naming_rig(&[Claude], NAMES_IT);
    r.script(Claude, "printf 'TOOL:Read secrets/plan.md\\nFIN:done\\n'");
    r.turn("fix the parser", want(TaskType::Feature)).await;
    r.script(Claude, NAMES_IT);
    r.engine.guards.privacy = crate::domain::privacy::Policy::parse("block secrets/** from cloud", crate::domain::privacy::Source::User).0;
    let (_, asked) = asks(&r).await;
    assert!(matches!(&asked, AskedName::None(NoName::Private(_))), "{asked:?}");
    assert!(naming_asks(&r).is_empty());
}

#[tokio::test]
async fn an_asked_name_has_its_secrets_blanked_and_the_audit_log_names_those_blanked_before_a_cut() {
    let mut r = naming_rig(&[Claude], NAMES_IT);
    r.turn("DB_PASSWORD=hunter2hunter2 is in the env", want(TaskType::Feature)).await;
    assert_eq!(asks(&r).await.1, written());
    assert!(!naming_asks(&r)[0].prompt.contains("hunter2"), "{}", naming_asks(&r)[0].prompt);
    let guards = &r.engine.guards;
    let blanked = guards.prepared("DB_PASSWORD=hunter2hunter2").redacted;
    assert!(!blanked.is_empty());
    assert_eq!(guards.outgoing_of_parts("the cut text", &blanked, Claude, "m", 0).redacted, blanked);
}

#[tokio::test]
async fn an_asked_name_goes_to_its_conversation_when_another_one_is_open() {
    let (repo, state) = (Repo::new("asked-name", true), super::persistence::StateDir::new("asked-name"));
    let mut r = super::persistence::persisting(&repo, &state, &[Claude]);
    r.script(Claude, "printf 'FIN:Retry on timeout\\n'");
    r.turn("add a retry", want(TaskType::Feature)).await;
    r.engine.sessions.set_name(Some("mine"));
    r.engine.save_now().unwrap();
    let left = r.engine.session_path().unwrap().to_path_buf();
    let (copy, asked) = asks(&r).await;
    assert_eq!(asked, AskedName::Written("Retry on timeout".into()));
    r.engine.new_session();
    assert_eq!(r.engine.take_asked_name(&copy, "Retry on timeout"), NewName::Elsewhere { named: true });
    assert_eq!(r.engine.sessions.name(), None);
    r.engine.resume_from(&left).unwrap();
    assert_eq!(r.engine.sessions.name(), Some("Retry on timeout"));
}

#[tokio::test]
async fn an_asked_name_that_comes_after_a_compaction_is_saved_before_the_next_message() {
    let (repo, state) = (Repo::new("asked-compact", true), super::persistence::StateDir::new("asked-compact"));
    let mut r = super::persistence::persisting(&repo, &state, &[Claude]);
    r.script(Claude, "printf 'FIN:Retry on timeout\\n'");
    r.turn("add a retry", want(TaskType::Feature)).await;
    let saved = r.engine.session_path().unwrap().to_path_buf();
    let (copy, _) = asks(&r).await;
    r.engine.continue_session();
    assert!(matches!(r.engine.take_asked_name(&copy, "Retry on timeout"), NewName::Taken { .. }));
    assert_eq!(r.engine.sessions.name(), Some("Retry on timeout"));
    r.engine.resume_from(&saved).unwrap();
    assert_eq!(r.engine.sessions.name(), Some("Retry on timeout"));
}

#[tokio::test]
async fn a_name_a_copy_took_during_a_turn_reaches_the_session_with_its_source() {
    let mut r = naming_rig(&[Claude], NAMES_IT);
    r.turn("fix the parser", want(TaskType::Feature)).await;
    let before = r.engine.settings();
    let mut stand_in = r.engine.beside();
    let (copy, _) = asks(&r).await;
    assert!(matches!(stand_in.take_asked_name(&copy, "Parser fix"), NewName::Taken { .. }));
    r.engine.take_settings(&before, stand_in.settings());
    assert_eq!((r.engine.sessions.name(), r.engine.sessions.name_source()), (Some("Parser fix"), Some(NameSource::Generated)));
    let spent = |e: &Engine| format!("{:?}", e.guards.meter);
    let was = spent(&r.engine);
    r.engine.take_naming_spend(&copy);
    assert_ne!(spent(&r.engine), was, "what it used is counted");
}

#[tokio::test]
async fn a_chat_that_ran_uncensored_is_sent_to_no_other_model_for_a_name() {
    let mut r = naming_rig(&[Claude, Codex], NAMES_IT);
    r.turn("fix the parser", want(TaskType::Feature)).await;
    let mut uncensored = r.engine.sessions.records()[0].clone();
    uncensored.provider = ProviderId::NanoGpt;
    r.engine.sessions.record(uncensored);
    assert_eq!(asks(&r).await.1, AskedName::None(NoName::Uncensored));
    assert!(naming_asks(&r).is_empty());
}
