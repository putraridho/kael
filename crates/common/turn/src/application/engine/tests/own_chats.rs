//! A chat that was started in a provider's own app: read as it is, and gone on with in a copy.

use super::*;
use super::persistence::{persisting, StateDir};
use kael_session::domain::own_chat::OwnChat;
use kael_session::infrastructure::{session_file, session_import::{self, Source}};

const TWO_TURNS: &str = r#"{"type":"session_meta","payload":{"id":"theirs"}}
{"payload":{"type":"message","role":"user","content":[{"text":"their first request"}]}}
{"payload":{"type":"message","role":"assistant","content":[{"text":"their first answer"}]}}
{"payload":{"type":"message","role":"user","content":[{"text":"their second request"}]}}
{"payload":{"type":"message","role":"assistant","content":[{"text":"their second answer"}]}}
"#;
const ONE_MORE: &str = "{\"payload\":{\"type\":\"message\",\"role\":\"user\",\"content\":[{\"text\":\"typed in the app since\"}]}}\n";

/// A Codex chat in a file of its own, which `r` has open to read as a chat of `provider`.
fn reads(r: &mut Rig, repo: &Repo, provider: ProviderId) -> PathBuf {
    let path = repo.0.join("rollout-1-theirs.jsonl");
    std::fs::write(&path, TWO_TURNS).unwrap();
    let turns = session_import::load(Source::Codex, &path, &repo.0).unwrap();
    let chat = OwnChat { provider, thread: "theirs".into(), path: path.clone(), turns: turns.len() };
    r.engine.read_own_chat(chat, turns, None, NOW - 5);
    path
}

fn copies(r: &Rig) -> Vec<ProviderId> {
    r.copies.lock().unwrap().clone()
}

fn notes(r: &Rig, about: &str) -> usize {
    r.ui.notes.iter().filter(|n| n.contains(about)).count()
}

#[tokio::test]
async fn opening_a_chat_saves_and_starts_nothing() {
    let (repo, state) = (Repo::new("own-open", false), StateDir::new("own-open"));
    let mut r = persisting(&repo, &state, &[Claude, Codex]);
    let path = reads(&mut r, &repo, Codex);
    assert_eq!(r.engine.sessions.turns(), 2);
    assert_eq!(r.engine.sessions.name(), Some("Their first request"));
    assert_eq!(r.engine.routing.current.as_ref().map(|c| c.0), Some(Codex), "its provider goes on with it");
    r.engine.save_now().unwrap();
    r.engine.sessions.set_name(Some("mine"));
    r.engine.save_name().unwrap();
    assert_eq!(r.engine.session_path(), None);
    assert!(matches!(r.engine.resumable(), Err(ResumeError::NotFound)) || r.engine.resumable().unwrap().is_empty());
    assert!(r.started().is_empty() && copies(&r).is_empty());
    assert_eq!(std::fs::read_to_string(path).unwrap(), TWO_TURNS);
}

#[tokio::test]
async fn the_first_message_goes_on_in_a_copy_and_the_next_one_in_the_same() {
    let (repo, state) = (Repo::new("own-copy", false), StateDir::new("own-copy"));
    let mut r = persisting(&repo, &state, &[Codex]);
    reads(&mut r, &repo, Codex);
    r.turn("go on", want(TaskType::Feature)).await;
    r.turn("and on", want(TaskType::Feature)).await;
    let tried = r.started();
    assert_eq!((tried[0].session.as_deref(), tried[1].session.as_deref()), (Some("theirs"), Some("sess-codex")));
    assert_eq!(copies(&r), [Codex], "the copy is made once");
    assert!(!tried[0].prompt.contains("their first request"), "the copy has the chat already: {}", tried[0].prompt);
    let mut again = persisting(&repo, &state, &[Codex]);
    assert_eq!(again.engine.resume().unwrap().turns, 4, "saved from the first message on, with what was read");
    assert_eq!(again.engine.sessions.session_id(Codex), Some("sess-codex"));
}

#[tokio::test]
async fn another_provider_gets_the_chat_as_text_and_the_copy_stays_owed() {
    let (repo, state) = (Repo::new("own-other", false), StateDir::new("own-other"));
    let mut r = persisting(&repo, &state, &[Claude, Codex]);
    reads(&mut r, &repo, Codex);
    r.engine.set_pin(Pin::Provider(Claude));
    r.turn("go on", want(TaskType::Feature)).await;
    assert_eq!((r.started()[0].provider, r.started()[0].session.clone()), (Claude, None));
    assert!(r.started()[0].prompt.contains("their second answer"));
    assert!(copies(&r).is_empty());
    assert_eq!(notes(&r, "claude gets the chat as text; the one in Codex stays as it is"), 1);
    let mut again = persisting(&repo, &state, &[Claude, Codex]);
    again.engine.resume().unwrap();
    again.engine.set_pin(Pin::Provider(Codex));
    again.turn("your turn", want(TaskType::Feature)).await;
    let on_codex = again.started()[0].clone();
    assert_eq!((on_codex.session.as_deref(), copies(&again)), (Some("theirs"), vec![Codex]));
    assert!(on_codex.prompt.contains("go on") && !on_codex.prompt.contains("their first request"), "only what it missed: {}", on_codex.prompt);
}

#[tokio::test]
async fn a_chat_that_went_on_in_its_app_goes_to_the_provider_as_the_person_sees_it() {
    let repo = Repo::new("own-stale", false);
    let mut r = rig_in(repo.0.clone(), &states_for(&[Codex]), OK);
    let path = reads(&mut r, &repo, Codex);
    std::fs::write(&path, format!("{TWO_TURNS}{ONE_MORE}")).unwrap();
    r.turn("go on", want(TaskType::Feature)).await;
    let sent = r.started()[0].clone();
    assert_eq!(sent.session, None);
    assert!(sent.prompt.contains("their second answer") && !sent.prompt.contains("typed in the app since"));
    assert_eq!((copies(&r).len(), notes(&r, "went on in Codex since you opened it")), (0, 1));
    assert_eq!(r.engine.sessions.session_id(Codex), Some("sess-codex"));
}

#[tokio::test]
async fn a_chat_that_is_gone_or_can_not_be_copied_goes_as_text() {
    let repo = Repo::new("own-gone", false);
    let mut r = rig_in(repo.0.clone(), &states_for(&[Codex]), OK);
    std::fs::remove_file(reads(&mut r, &repo, Codex)).unwrap();
    r.turn("go on", want(TaskType::Feature)).await;
    assert_eq!((r.started()[0].session.clone(), notes(&r, "can't be read in Codex any more")), (None, 1));

    let mut r = rig_in(repo.0.clone(), &states_for(&[Gemini]), OK);
    let path = repo.0.join("brain/theirs");
    let steps = "{\"source\":\"USER_EXPLICIT\",\"type\":\"USER_INPUT\",\"content\":\"their request\"}\n{\"type\":\"PLANNER_RESPONSE\",\"content\":\"their answer\"}\n";
    std::fs::create_dir_all(path.join(".system_generated/logs")).unwrap();
    std::fs::write(path.join(".system_generated/logs/transcript.jsonl"), steps).unwrap();
    let turns = session_import::load(Source::Antigravity, &path, &repo.0).unwrap();
    r.engine.read_own_chat(OwnChat { provider: Gemini, thread: "theirs".into(), path, turns: 1 }, turns, None, NOW);
    r.turn("go on", want(TaskType::Feature)).await;
    let sent = r.started()[0].clone();
    assert_eq!((sent.session, notes(&r, "can't copy one of its chats")), (None, 1), "never the original");
    assert!(sent.prompt.contains("their answer"));
}

#[tokio::test]
async fn a_copy_that_fails_is_made_up_for_with_the_chat_as_text() {
    let repo = Repo::new("own-refused", false);
    let mut r = rig_in(repo.0.clone(), &states_for(&[Codex]), OK);
    reads(&mut r, &repo, Codex);
    let once = repo.0.join("refuses-once");
    std::fs::write(&once, "").unwrap();
    r.script(Codex, format!("if [ -e '{0}' ]; then rm '{0}'; printf 'FAIL:No conversation found\\n'; else {OK}; fi", once.display()).leak());
    let report = r.turn("go on", want(TaskType::Feature)).await;
    let tried = r.started();
    assert_eq!((report.status, tried.len()), (TurnStatus::Answered, 2), "{}", report.message);
    assert_eq!((tried[0].session.as_deref(), tried[1].session.as_deref()), (Some("theirs"), None));
    assert!(tried[1].prompt.contains("their second answer"));
    assert_eq!(notes(&r, "with the chat so far as text: it could not copy its own (No conversation found)"), 1);
}

#[tokio::test]
async fn a_limit_or_a_missing_login_leaves_the_copy_owed() {
    for script in [QUOTA, AUTH] {
        let repo = Repo::new("own-limit", false);
        let mut r = rig_in(repo.0.clone(), &states_for(&[Codex]), script);
        reads(&mut r, &repo, Codex);
        r.turn("go on", want(TaskType::Feature)).await;
        assert_eq!(r.started().len(), 1, "not tried again as text");
        assert_eq!(r.engine.sessions.own_chat_of(Codex).map(|c| c.thread.as_str()), Some("theirs"));
        assert!(!r.engine.sessions.is_only_read());
    }
}

#[tokio::test]
async fn the_privacy_rules_go_by_what_the_chat_says() {
    use crate::domain::privacy::{Policy, Source as From};
    let went_on = format!("{TWO_TURNS}{ONE_MORE}");
    for now in [TWO_TURNS, went_on.as_str()] {
        let repo = Repo::new("own-private", false);
        let mut r = rig_in(repo.0.clone(), &states_for(&[Claude, Codex]), OK);
        let path = repo.0.join("rollout-1-theirs.jsonl");
        let private = |text: &str| text.replace("their first request", "read secrets/key.txt");
        std::fs::write(&path, private(TWO_TURNS)).unwrap();
        let turns = session_import::load(Source::Codex, &path, &repo.0).unwrap();
        r.engine.read_own_chat(OwnChat { provider: Codex, thread: "theirs".into(), path: path.clone(), turns: 2 }, turns, None, NOW);
        std::fs::write(&path, private(now)).unwrap();
        r.engine.guards.privacy = Policy::parse("block secrets/** from codex", From::User).0;
        r.turn("go on", want(TaskType::Feature)).await;
        assert!(r.started().iter().all(|s| s.provider == Claude) && copies(&r).is_empty(), "{:?}", r.started());
        assert_eq!(r.started().len(), 1);
    }
}

#[tokio::test]
async fn what_was_typed_while_a_copy_failed_goes_with_the_next_try() {
    let repo = Repo::new("own-typed", false);
    let mut r = rig_in(repo.0.clone(), &states_for(&[Codex]), OK);
    reads(&mut r, &repo, Codex);
    let once = repo.0.join("takes-once");
    std::fs::write(&once, "").unwrap();
    r.script(Codex, format!("if [ -e '{0}' ]; then rm '{0}'; while read b; do case \"$b\" in MSG:*) break ;; esac; done; printf 'ECHO:%s\\nFAIL:segmentation fault\\n' \"${{b#MSG:}}\"; else {OK}; fi", once.display()).leak());
    r.ui.typed = Some("and the docs");
    r.turn("go on", want(TaskType::Feature)).await;
    let tried = r.started();
    assert_eq!(tried.len(), 2);
    assert!(tried[1].prompt.contains("and the docs"), "{}", tried[1].prompt);
}

#[tokio::test]
async fn a_message_that_was_stopped_leaves_the_copy_owed() {
    let repo = Repo::new("own-stopped", false);
    let mut r = rig_in(repo.0.clone(), &states_for(&[Codex]), OK);
    reads(&mut r, &repo, Codex);
    r.script(Codex, "printf 'TOOL:Read a.rs\\n'; sleep 5");
    let cancel = Cancel::new();
    r.ui.cancel_on_tool = Some(cancel.clone());
    r.engine.run_judged_cancellable("go on", Judged::Providers(Some(want(TaskType::Feature))), &mut r.ui, &cancel).await;
    r.ui.cancel_on_tool = None;
    r.script(Codex, OK);
    r.turn("again", want(TaskType::Feature)).await;
    let sent = r.started().last().unwrap().clone();
    assert_eq!(sent.session.as_deref(), Some("theirs"));
    assert!(sent.prompt.contains("interrupted by the user"), "{}", sent.prompt);
}

#[tokio::test]
async fn a_conversation_the_cli_lost_goes_on_in_a_new_one() {
    let repo = Repo::new("own-lost", false);
    let mut r = rig_in(repo.0.clone(), &states_for(&[Codex]), OK);
    r.turn("first request", want(TaskType::Feature)).await;
    let once = repo.0.join("lost-once");
    std::fs::write(&once, "").unwrap();
    r.script(Codex, format!("if [ -e '{0}' ]; then rm '{0}'; printf 'FAIL:{1}\\n'; else {OK}; fi", once.display(), kael_backend::LOST_THREAD).leak());
    r.turn("second request", want(TaskType::Feature)).await;
    let tried = r.started();
    assert_eq!((tried[1].session.as_deref(), tried[2].session.as_deref()), (Some("sess-codex"), None));
    assert!(tried[2].prompt.contains("first request"));
}

#[tokio::test]
async fn a_copy_that_was_made_stays_whatever_becomes_of_the_message() {
    for script in ["printf 'COPIED:copy\\nFAIL:invalid request\\n'", "printf 'COPIED:copy\\nTOOL:Read a.rs\\n'; sleep 5"] {
        let (repo, state) = (Repo::new("own-kept", false), StateDir::new("own-kept"));
        let mut r = persisting(&repo, &state, &[Codex]);
        reads(&mut r, &repo, Codex);
        r.script(Codex, script);
        let cancel = Cancel::new();
        r.ui.cancel_on_tool = Some(cancel.clone());
        r.engine.run_judged_cancellable("go on", Judged::Providers(Some(want(TaskType::Feature))), &mut r.ui, &cancel).await;
        r.ui.cancel_on_tool = None;
        assert!(r.started().iter().skip(1).all(|s| s.session.as_deref() == Some("copy")), "never as text: {:?}", r.started());
        assert_eq!(notes(&r, "goes on in a copy; the one in Codex stays as it is"), 1);
        assert_eq!(r.engine.sessions.session_id(Codex), Some("copy"));
        assert!(session_file::cli_threads(&state.0, &repo.0).contains("copy"), "never offered as a chat of the app's");
        r.script(Codex, OK);
        r.turn("again", want(TaskType::Feature)).await;
        let sent = r.started().last().unwrap().clone();
        assert_eq!((sent.session.as_deref(), copies(&r).len()), (Some("copy"), 1), "in the same copy");
        assert!(!sent.prompt.contains("their first request"), "{}", sent.prompt);
    }
}

#[tokio::test]
async fn a_long_chat_can_be_gone_on_with() {
    let repo = Repo::new("own-long", false);
    let mut r = rig_in(repo.0.clone(), &states_for(&[Codex]), OK);
    let path = repo.0.join("rollout-1-theirs.jsonl");
    let turn = |n: usize| TWO_TURNS.lines().skip(1).take(2).map(|l| l.replace("their first", &format!("{n} {}", "word ".repeat(20_000))) + "\n").collect::<String>();
    std::fs::write(&path, TWO_TURNS.lines().next().unwrap().to_string() + "\n" + &(0..80).map(turn).collect::<String>()).unwrap();
    let turns = session_import::load(Source::Codex, &path, &repo.0).unwrap();
    r.engine.read_own_chat(OwnChat { provider: Codex, thread: "theirs".into(), path, turns: 80 }, turns, None, NOW);
    for _ in 0..2 {
        assert_eq!(r.turn("go on", want(TaskType::Feature)).await.status, TurnStatus::Answered);
    }
    assert_eq!(r.started().len(), 2);
}

#[tokio::test]
async fn the_privacy_rules_go_by_what_its_tools_got_too() {
    use crate::domain::privacy::{Policy, Source as From};
    let repo = Repo::new("own-inputs", false);
    let mut r = rig_in(repo.0.clone(), &states_for(&[Claude, Codex]), OK);
    let path = repo.0.join("rollout-1-theirs.jsonl");
    let call = r#"{"payload":{"type":"function_call","name":"apply_patch","arguments":"{\"input\":\"*** Begin Patch\\n*** Update File: a.rs\\n+x\\n*** Update File: secrets/key.txt\\n+y\"}"}}"#;
    std::fs::write(&path, format!("{TWO_TURNS}{call}\n")).unwrap();
    let turns = session_import::load(Source::Codex, &path, &repo.0).unwrap();
    assert_eq!(turns[1].tools, ["apply_patch a.rs"], "a row shows only the first file");
    r.engine.read_own_chat(OwnChat { provider: Codex, thread: "theirs".into(), path, turns: 2 }, turns, None, NOW);
    r.engine.guards.privacy = Policy::parse("block secrets/** from codex", From::User).0;
    r.turn("go on", want(TaskType::Feature)).await;
    assert_eq!(r.started().iter().map(|s| s.provider).collect::<Vec<_>>(), [Claude]);
}

#[tokio::test]
async fn opening_a_chat_after_a_session_leaves_that_session_as_it_was() {
    let (repo, state) = (Repo::new("own-after", false), StateDir::new("own-after"));
    let mut r = persisting(&repo, &state, &[Codex]);
    r.turn("a request of kaels", want(TaskType::Feature)).await;
    let saved = r.engine.session_path().unwrap().to_path_buf();
    reads(&mut r, &repo, Codex);
    assert!(r.engine.session_path().is_none() && !r.engine.wants_session_name(), "a chat that is only read is sent to no model for a name");
    r.turn("go on", want(TaskType::Feature)).await;
    assert_ne!(r.engine.session_path(), Some(saved.as_path()));
    let before = session_file::load_path(&repo.0, &saved).unwrap().sessions;
    assert_eq!((before.turns(), before.first_prompt().as_deref()), (1, Some("a request of kaels")));
}

#[tokio::test]
async fn the_model_that_ran_the_chat_last_goes_on_with_it_and_its_name_is_kept() {
    let repo = Repo::new("own-model", false);
    let mut r = rig_in(repo.0.clone(), &states_for(&[Codex]), OK);
    let models: Vec<&str> = catalog::models().iter().filter(|m| m.provider == Codex && m.routed && !m.only_when_listed).map(|m| m.id).collect();
    for model in [models[0], models[models.len() - 1]] {
        let path = repo.0.join("rollout-1-theirs.jsonl");
        std::fs::write(&path, format!("{{\"type\":\"turn_context\",\"payload\":{{\"model\":\"{model}\"}}}}\n{TWO_TURNS}")).unwrap();
        let turns = session_import::load(Source::Codex, &path, &repo.0).unwrap();
        r.engine.read_own_chat(OwnChat { provider: Codex, thread: "theirs".into(), path, turns: 2 }, turns, Some("Its own name"), NOW);
        assert_eq!(r.engine.routing.current.as_ref().map(|(p, m)| (*p, m.as_str())), Some((Codex, model)));
        assert_eq!(r.engine.sessions.name(), Some("Its own name"));
    }
}
