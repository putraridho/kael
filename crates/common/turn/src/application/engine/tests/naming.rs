//! Naming the session: the provisional name at once, then a cheap model's name, saved.

use super::*;
use super::persistence::{persisting, StateDir};
use crate::application::engine::{Landed, Naming, NoName};
use crate::application::privacy_audit::AuditLog;
use crate::domain::privacy::{Policy, Source};
use kael_session::domain::session_name::{NameSource, NewName};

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
async fn secrets_are_blanked_before_the_exchange_is_cut_and_sent_for_a_name() {
    for before in ["set", &"a ".repeat(992)] {
        let mut r = naming_rig(&[Claude], NAMES_IT);
        r.turn(&format!("{before} ghp_{} in the env", "Ab1".repeat(12)), want(TaskType::Feature)).await;
        r.engine.name_session().await;
        let asked = naming_asks(&r);
        assert_eq!(asked.len(), 1);
        assert!(!asked[0].prompt.contains("ghp_"), "{}", asked[0].prompt);
    }
}

/// `/rename` alone: a copy asks, and what came of it.
async fn asks(r: &Rig) -> (Engine, Result<String, NoName>) {
    let mut copy = r.engine.beside();
    let answer = copy.ask_for_a_name(|| {}).await;
    (copy, answer)
}

fn written() -> Result<String, NoName> {
    Ok("Parser fix".into())
}

fn taken(was: &str) -> NewName {
    NewName::Taken { was: Some(was.into()) }
}

#[tokio::test]
async fn an_asked_name_comes_from_the_whole_chat_and_replaces_one_the_person_gave() {
    let mut r = naming_rig(&[Claude, Codex], NAMES_IT);
    assert_eq!(asks(&r).await.1, Err(NoName::NothingAnswered));
    r.turn("write the lexer", want(TaskType::Feature)).await;
    r.turn("now fix the parser", want(TaskType::Feature)).await;
    r.engine.sessions.set_name(Some("my work"));
    let (copy, answer) = asks(&r).await;
    assert_eq!(answer, written());
    let ask = &naming_asks(&r)[0];
    assert!(ask.prompt.contains("write the lexer") && ask.prompt.contains("now fix the parser"), "{}", ask.prompt);
    assert_ne!(catalog::find(ask.provider, &ask.model).unwrap().tier, catalog::Tier::Top, "a name never costs a top model");
    assert_eq!(ask.session, None);
    assert_eq!(r.engine.sessions.name(), Some("my work"), "the copy only asks");
    assert_eq!(r.engine.take_asked_name(&copy, "Parser fix"), Landed::Here(taken("my work")));
    assert_eq!((r.engine.sessions.name(), r.engine.sessions.name_source()), (Some("Parser fix"), Some(NameSource::Generated)));
    assert_eq!(r.engine.take_asked_name(&copy, "Parser fix"), Landed::Here(NewName::Same));
    assert_eq!(r.engine.name_session().await, Naming::NotNeeded, "nothing automatic replaces it");
}

#[tokio::test]
async fn a_name_the_person_gives_meanwhile_wins_over_the_one_they_asked_for() {
    let mut r = naming_rig(&[Claude], NAMES_IT);
    r.turn("fix the parser", want(TaskType::Feature)).await;
    let (copy, _) = asks(&r).await;
    r.engine.sessions.set_name(Some("mine"));
    assert_eq!(r.engine.take_asked_name(&copy, "Parser fix"), Landed::Here(NewName::NamedMeanwhile));
    assert_eq!(r.engine.sessions.name(), Some("mine"));
}

#[tokio::test]
async fn asking_for_a_name_says_why_none_came() {
    let mut r = naming_rig(&[Claude, Codex], NAMES_IT);
    r.turn("fix the parser", want(TaskType::Feature)).await;
    let mut offline = r.engine.beside();
    offline.runtime = Runtime::for_tests(Vec::new());
    assert_eq!(offline.ask_for_a_name(|| panic!("no model is asked")).await, Err(NoName::NoModel));
    r.engine.guards.privacy.set_local_only(true).unwrap();
    assert!(matches!(asks(&r).await.1, Err(NoName::Private(why)) if why.contains("local-only")));
    r.engine.guards.privacy.set_local_only(false).unwrap();
    assert!(naming_asks(&r).is_empty(), "nothing left the machine");
    for p in [Claude, Codex] {
        r.script(p, "printf 'FAIL:server overloaded\\n'");
    }
    assert!(matches!(asks(&r).await.1, Err(NoName::Failed(why)) if why.contains("overloaded")));
    assert!(naming_asks(&r).len() > 1, "the next model was tried");
    r.engine.start_conversation();
    r.engine.continue_session();
    assert_eq!(asks(&r).await.1, Err(NoName::JustCompacted));
}

#[tokio::test]
async fn a_chat_that_touched_what_the_privacy_rules_cover_is_not_sent_for_a_name() {
    let mut r = naming_rig(&[Claude], NAMES_IT);
    r.turn("fix the parser", want(TaskType::Feature)).await;
    let mut record = r.engine.sessions.records()[0].clone();
    record.tools = vec!["Read secrets/plan.md".into()];
    r.engine.sessions.record(record);
    r.engine.guards.privacy = Policy::parse("block secrets/** from cloud", Source::User).0;
    assert!(matches!(asks(&r).await.1, Err(NoName::Private(_))));
    assert_eq!(r.engine.name_session().await, Naming::NoModel, "nor for its first one");
    assert!(naming_asks(&r).is_empty());
}

#[tokio::test]
async fn a_covered_file_counts_also_when_its_tool_row_was_cut() {
    let mut r = naming_rig(&[Claude], NAMES_IT);
    r.turn("change the plan", want(TaskType::Feature)).await;
    let path = format!("{}secrets/plan.md", "a-long-folder-name/".repeat(6));
    let mut edit = r.engine.sessions.records()[0].clone();
    edit.tools = vec![format!("Edit {}\u{2026}", &path[..90])];
    edit.shown.call();
    edit.shown.edit(None, &path, &["old".into()], &["new".into()]);
    r.engine.sessions.record(edit);
    r.engine.guards.privacy = Policy::parse("block **/secrets/** from all", Source::User).0;
    assert!(matches!(asks(&r).await.1, Err(NoName::Private(_))));
}

#[tokio::test]
async fn an_asked_name_has_its_secrets_blanked_before_a_cut_and_the_audit_log_names_what_was_sent() {
    let mut r = naming_rig(&[Claude], NAMES_IT);
    let audit = std::env::temp_dir().join(format!("jev-naming-audit-{}.jsonl", std::process::id()));
    let _ = std::fs::remove_file(&audit);
    r.engine.guards.audit = Some(AuditLog::new(audit.clone(), Arc::new(crate::infrastructure::privacy_audit::FilePrivacyAudit)));
    r.turn("hello", want(TaskType::Feature)).await;
    let first = r.engine.sessions.records()[0].clone();
    let say = |r: &mut Rig, asked_ms, prompt: String| {
        let mut record = first.clone();
        (record.prompt, record.shown.asked_ms) = (prompt, asked_ms);
        r.engine.sessions.record(record);
    };
    for i in 0..60 {
        say(&mut r, 10 + i, format!("DB_PASSWORD=hunter2hunter2 {}", "x".repeat(400)));
    }
    let token = format!("ghp_{}", "Ab1".repeat(12));
    say(&mut r, 90, format!("{} {token}", "a".repeat(1_476)));
    let redacted = |r: &Rig| r.engine.guards.audit.as_ref().unwrap().tail(1)[0].redacted.clone();
    assert_eq!(asks(&r).await.1, written());
    let sent = naming_asks(&r)[0].prompt.clone();
    assert!(!sent.contains("ghp_") && !sent.contains("hunter2"), "{sent}");
    let blanked = sent.matches("[REDACTED:").count();
    assert!(blanked > 1 && blanked < 60, "{blanked}");
    assert_eq!(redacted(&r).len(), blanked, "not one of a message that was left out");
    assert!(redacted(&r).contains(&"github-token".to_string()));
    let _ = std::fs::remove_file(&audit);
}

const RETRY: &str = "printf 'FIN:Retry on timeout\\n'";

fn saved_name(file: &std::path::Path) -> Option<String> {
    kael_session::infrastructure::session_file::load_moved(file).unwrap().sessions.name().map(String::from)
}

/// Another Kael names the chat it left, which is open here too.
fn name_elsewhere(file: &std::path::Path) {
    use kael_session::infrastructure::{session_db::state_of_key, session_file::name_in};
    assert!(name_in(&state_of_key(file).unwrap(), file, |s| s.set_name(Some("Elsewhere"))).unwrap());
}

/// A saved session called "mine" with one answer, and where it is saved.
async fn saved_rig(name: &str) -> (Repo, StateDir, Rig, PathBuf) {
    let (repo, state) = (Repo::new(name, true), StateDir::new(name));
    let mut r = persisting(&repo, &state, &[Claude]);
    r.script(Claude, RETRY);
    r.turn("add a retry", want(TaskType::Feature)).await;
    r.engine.sessions.set_name(Some("mine"));
    r.engine.save_now().unwrap();
    let file = r.engine.session_path().unwrap().to_path_buf();
    (repo, state, r, file)
}

#[tokio::test]
async fn an_asked_name_goes_to_its_conversation_and_no_turn_another_kael_saves_there_is_lost() {
    let (repo, state, mut r, left) = saved_rig("asked-name").await;
    let (copy, answer) = asks(&r).await;
    assert_eq!(answer, Ok("Retry on timeout".into()));
    r.engine.new_session();
    let mut other = persisting(&repo, &state, &[Claude]);
    other.engine.resume_from(&left).unwrap();
    other.turn("go on", want(TaskType::Feature)).await;
    assert_eq!(r.engine.take_asked_name(&copy, "Retry on timeout"), Landed::Left(Some(taken("mine"))));
    assert_eq!(r.engine.sessions.name(), None);
    r.engine.resume_from(&left).unwrap();
    assert_eq!((r.engine.sessions.name(), r.engine.sessions.turns()), (Some("Retry on timeout"), 2));
    other.turn("and on", want(TaskType::Feature)).await;
    assert_eq!(other.engine.session_path(), Some(left.as_path()), "one chat, not two in /resume");
    assert_eq!(saved_name(&left).as_deref(), Some("Retry on timeout"), "the other Kael has not heard of it");
    other.engine.sessions.set_name(Some("theirs"));
    other.engine.save_now().unwrap();
    other.turn("and on", want(TaskType::Feature)).await;
    assert_eq!(saved_name(&left).as_deref(), Some("theirs"), "one they give there counts");
    name_elsewhere(&left);
    other.turn("and on", want(TaskType::Feature)).await;
    assert_eq!(saved_name(&left).as_deref(), Some("Elsewhere"), "until the chat is named again");
    assert_eq!(r.engine.take_asked_name(&copy, "Retry on timeout"), Landed::Here(NewName::Same), "it is open again");
}

#[tokio::test]
async fn a_fork_keeps_the_name_that_another_kael_gives_it() {
    let (_repo, _state, mut r, first) = saved_rig("asked-fork").await;
    r.engine.fork(None, Some("mine (fork)")).unwrap();
    let fork = r.engine.session_path().unwrap().to_path_buf();
    assert_ne!(fork, first);
    name_elsewhere(&fork);
    r.turn("go on", want(TaskType::Feature)).await;
    assert_eq!(saved_name(&fork).as_deref(), Some("Elsewhere"));
}

#[tokio::test]
async fn an_asked_name_for_a_chat_that_is_gone_says_so() {
    let (_repo, _state, mut r, left) = saved_rig("asked-gone").await;
    let (copy, _) = asks(&r).await;
    r.engine.new_session();
    assert!(kael_session::infrastructure::session_file::delete(r.engine.state_dir().unwrap(), &left));
    assert_eq!(r.engine.take_asked_name(&copy, "Retry on timeout"), Landed::Left(None));
}

#[tokio::test]
async fn an_asked_name_that_comes_after_a_compaction_is_saved_before_the_next_message() {
    let (_repo, _state, mut r, before) = saved_rig("asked-compact").await;
    let (copy, _) = asks(&r).await;
    r.engine.continue_session();
    assert_eq!(r.engine.take_asked_name(&copy, "Retry on timeout"), Landed::Here(taken("mine")));
    r.engine.save_name().unwrap();
    assert_eq!(r.engine.sessions.name(), Some("Retry on timeout"));
    r.engine.resume_from(&before).unwrap();
    assert_eq!((r.engine.sessions.name(), r.engine.sessions.turns()), (Some("Retry on timeout"), 1));
}

#[tokio::test]
async fn an_asked_name_stays_with_the_compacted_chat_when_the_one_before_it_is_opened() {
    let (_repo, _state, mut r, before) = saved_rig("asked-carried").await;
    r.engine.continue_session();
    r.turn("now the docs", want(TaskType::Feature)).await;
    let compacted = r.engine.session_path().unwrap().to_path_buf();
    assert_ne!(before, compacted);
    let (copy, _) = asks(&r).await;
    r.engine.resume_from(&before).unwrap();
    assert!(matches!(r.engine.take_asked_name(&copy, "Retry on timeout"), Landed::Left(Some(NewName::Taken { .. }))));
    assert_eq!(r.engine.sessions.name(), Some("mine"));
    r.engine.resume_from(&compacted).unwrap();
    assert_eq!(r.engine.sessions.name(), Some("Retry on timeout"));
}

#[tokio::test]
async fn an_asked_name_finds_its_chat_also_when_that_was_saved_apart_from_another_kaels() {
    let (repo, state, mut r, first) = saved_rig("asked-apart").await;
    let (copy, _) = asks(&r).await;
    let mut other = persisting(&repo, &state, &[Claude]);
    other.engine.resume_from(&first).unwrap();
    other.turn("go on", want(TaskType::Feature)).await;
    r.turn("go on here", want(TaskType::Feature)).await;
    let mine = r.engine.session_path().unwrap().to_path_buf();
    assert_ne!(mine, first);
    assert_eq!(r.engine.beside().take_asked_name(&copy, "Retry on timeout"), Landed::Here(taken("mine")));
    r.engine.resume_from(&first).unwrap();
    assert_eq!(r.engine.take_asked_name(&copy, "Retry on timeout"), Landed::Left(Some(taken("mine"))));
    assert_eq!((saved_name(&mine).as_deref(), saved_name(&first).as_deref()), (Some("Retry on timeout"), Some("mine")));
    r.engine.resume_from(&mine).unwrap();
    assert_eq!(r.engine.take_asked_name(&copy, "Retry on timeout"), Landed::Here(NewName::Same));
}

#[tokio::test]
async fn an_asked_name_reaches_the_compacted_chat_that_was_left_and_not_the_one_before_it() {
    let (_repo, _state, mut r, before) = saved_rig("asked-compact-left").await;
    let (copy, _) = asks(&r).await;
    r.engine.continue_session();
    r.turn("now the docs", want(TaskType::Feature)).await;
    let compacted = r.engine.session_path().unwrap().to_path_buf();
    r.engine.new_session();
    assert!(matches!(r.engine.take_asked_name(&copy, "Retry on timeout"), Landed::Left(Some(_))));
    assert_eq!((saved_name(&compacted).as_deref(), saved_name(&before).as_deref()), (Some("Retry on timeout"), Some("mine")));
}

#[tokio::test]
async fn a_first_name_that_comes_after_a_compaction_is_saved_before_the_next_message() {
    let (_repo, _state, mut r, before) = saved_rig("first-compact").await;
    r.engine.sessions.set_name(None);
    r.engine.name_from_first_message("add a retry");
    r.engine.save_name().unwrap();
    let mut copy = r.engine.beside();
    assert_eq!(copy.name_session().await, Naming::Named("Retry on timeout".into()));
    r.engine.continue_session();
    assert_eq!(r.engine.take_name(&copy), Some("Retry on timeout"));
    assert_eq!(saved_name(&before).as_deref(), Some("Retry on timeout"));
}

#[tokio::test]
async fn whoever_quits_can_stop_the_privacy_check_before_a_model_is_asked() {
    let mut r = naming_rig(&[Claude], NAMES_IT);
    r.turn("fix the parser", want(TaskType::Feature)).await;
    let mut copy = r.engine.beside();
    tokio::select! {
        biased;
        _ = copy.ask_for_a_name(|| panic!("a model is asked")) => panic!("it ended"),
        () = std::future::ready(()) => {}
    }
}

#[tokio::test]
async fn a_name_a_copy_took_during_a_turn_reaches_the_session_with_its_source() {
    let mut r = naming_rig(&[Claude], NAMES_IT);
    r.turn("fix the parser", want(TaskType::Feature)).await;
    let before = r.engine.settings();
    let mut stand_in = r.engine.beside();
    let (copy, _) = asks(&r).await;
    assert!(matches!(stand_in.take_asked_name(&copy, "Parser fix"), Landed::Here(NewName::Taken { .. })));
    r.engine.take_settings(&before, stand_in.settings());
    assert_eq!((r.engine.sessions.name(), r.engine.sessions.name_source()), (Some("Parser fix"), Some(NameSource::Generated)));
    let spent = |e: &Engine| format!("{:?}", e.guards.meter);
    let was = spent(&r.engine);
    r.engine.take_naming_spend(&copy);
    assert_ne!(spent(&r.engine), was, "what it used is counted");
}

#[tokio::test]
async fn a_chat_that_ran_uncensored_is_sent_to_no_other_model_for_a_name_also_once_compacted() {
    let mut r = naming_rig(&[Claude, Codex], NAMES_IT);
    r.turn("fix the parser", want(TaskType::Feature)).await;
    let mut uncensored = r.engine.sessions.records()[0].clone();
    uncensored.provider = ProviderId::NanoGpt;
    r.engine.sessions.record(uncensored);
    assert_eq!(asks(&r).await.1, Err(NoName::Uncensored));
    r.engine.continue_session();
    r.turn("go on", want(TaskType::Feature)).await;
    assert_eq!(asks(&r).await.1, Err(NoName::Uncensored));
    assert_eq!(r.engine.name_session().await, Naming::NoModel);
    assert!(naming_asks(&r).is_empty());
}

#[tokio::test]
async fn a_name_given_to_the_open_chat_leaves_another_kael_in_the_same_one() {
    for asked in [true, false] {
        let (repo, state, mut r, file) = saved_rig("both-open").await;
        let mut other = persisting(&repo, &state, &[Claude]);
        other.engine.resume_from(&file).unwrap();
        if asked {
            let (copy, _) = asks(&r).await;
            assert_eq!(r.engine.take_asked_name(&copy, "Retry on timeout"), Landed::Here(taken("mine")));
        } else {
            r.engine.sessions.set_name(Some("Retry on timeout"));
        }
        r.engine.save_name().unwrap();
        other.turn("go on", want(TaskType::Feature)).await;
        assert_eq!(other.engine.session_path(), Some(file.as_path()), "one chat, not two in /resume");
        assert_eq!(saved_name(&file).as_deref(), Some("Retry on timeout"));
    }
}

#[tokio::test]
async fn bringing_rewound_turns_back_keeps_the_name_given_meanwhile() {
    let (_repo, _state, mut r, file) = saved_rig("rewind-name").await;
    r.turn("go on", want(TaskType::Feature)).await;
    r.engine.rewind(1).unwrap();
    r.engine.sessions.set_name(Some("new name"));
    r.engine.save_name().unwrap();
    r.engine.restore_rewound().unwrap();
    assert_eq!((r.engine.sessions.name(), saved_name(&file).as_deref()), (Some("new name"), Some("new name")));
}

#[tokio::test]
async fn a_first_name_after_a_compaction_leaves_the_name_the_person_typed() {
    let (_repo, _state, mut r, before) = saved_rig("a-first-name-after-a-com").await;
    r.engine.sessions.set_name(None);
    r.engine.name_from_first_message("add a retry");
    r.engine.save_name().unwrap();
    let mut copy = r.engine.beside();
    assert_eq!(copy.name_session().await, Naming::Named("Retry on timeout".into()));
    r.engine.sessions.set_name(Some("typed by me"));
    r.engine.save_name().unwrap();
    assert_eq!(saved_name(&before).as_deref(), Some("typed by me"));
    r.engine.continue_session();
    r.engine.take_name(&copy);
    assert_eq!(saved_name(&before).as_deref(), Some("typed by me"));
}

#[tokio::test]
async fn restoring_a_rewind_keeps_a_name_from_another_kael() {
    let (_repo, _state, mut r, file) = saved_rig("restoring-a-rewind-keeps").await;
    r.turn("go on", want(TaskType::Feature)).await;
    r.engine.rewind(1).unwrap();
    name_elsewhere(&file);
    r.engine.restore_rewound().unwrap();
    assert_eq!(saved_name(&file).as_deref(), Some("Elsewhere"));
}

#[tokio::test]
async fn a_name_that_comes_after_a_rewind_to_the_start_is_saved() {
    let (_repo, _state, mut r, file) = saved_rig("a-name-that-comes-after-").await;
    let (copy, _) = asks(&r).await;
    r.engine.rewind(0).unwrap();
    assert_eq!(r.engine.take_asked_name(&copy, "Retry on timeout"), Landed::Here(taken("mine")));
    r.engine.save_name().unwrap();
    r.engine.save_now().unwrap();
    assert_eq!(saved_name(&file).as_deref(), Some("Retry on timeout"));
}

#[tokio::test]
async fn a_first_name_leaves_the_name_typed_in_another_kael() {
    let (repo, state, mut r, file) = saved_rig("a-first-name-leaves-the-").await;
    r.engine.sessions.set_name(None);
    r.engine.name_from_first_message("add a retry");
    r.engine.save_name().unwrap();
    let mut other = persisting(&repo, &state, &[Claude]);
    other.engine.resume_from(&file).unwrap();
    other.engine.sessions.set_name(Some("typed there"));
    other.engine.save_name().unwrap();
    r.turn("go on", want(TaskType::Feature)).await;
    assert_eq!(saved_name(&file).as_deref(), Some("typed there"));
    let mut copy = r.engine.beside();
    copy.name_session().await;
    r.engine.take_name(&copy);
    assert_eq!(saved_name(&file).as_deref(), Some("typed there"));
}

#[tokio::test]
async fn a_first_name_leaves_the_name_typed_in_a_chat_that_was_left() {
    let (_repo, _state, mut r, left) = saved_rig("first-left").await;
    let mut copy = r.engine.beside();
    copy.sessions.set_name(None);
    assert_eq!(copy.name_session().await, Naming::Named("Retry on timeout".into()));
    r.engine.new_session();
    assert_eq!(r.engine.take_name(&copy), None);
    assert_eq!(saved_name(&left).as_deref(), Some("mine"));
}
