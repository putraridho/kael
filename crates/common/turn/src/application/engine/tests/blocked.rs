//! An answer that says its own environment stopped the model moves the turn to another
//! provider, and is kept when nothing else can take it.

use super::*;

const BLOCKED: &str = "printf 'TOOL:Bash cargo test\\nFAILED:error: could not resolve host: crates.io\\nFIN:I could not run the tests because my sandbox has no network access.\\n'";
const ABOUT_PERMISSIONS: &str = "printf 'TOOL:Edit deploy.sh\\nFIN:Fixed the permission denied error: the deploy script now runs chmod +x first.\\n'";

#[tokio::test]
async fn a_blocked_answer_moves_the_turn_to_another_provider_without_showing_it() {
    let ready = [Claude, Codex];
    let mut r = rig(&ready);
    let a = first_choice(TaskType::Feature, &ready);
    let b = if a == Claude { Codex } else { Claude };
    r.script(a, BLOCKED);

    let report = r.turn("run the tests and fix what fails", want(TaskType::Feature)).await;
    assert_eq!(report.status, TurnStatus::Answered, "{}", report.message);
    assert_eq!(report.provider, Some(b));
    assert_eq!(report.text, "the answer");
    assert_eq!(report.attempts, 2);
    assert!(r.ui.texts.iter().all(|t| t == "the answer"), "the blocked answer is never shown: {:?}", r.ui.texts);
    assert!(r.ui.notes.iter().any(|n| n.contains(&format!("{a} couldn't do it (no network): trying another provider"))), "{:?}", r.ui.notes);
    let started = r.started();
    assert_eq!(started.iter().map(|s| s.provider).collect::<Vec<_>>(), vec![a, b]);
    assert!(started[1].prompt.contains("FAILED") && started[1].prompt.contains("no network access"), "the next model knows what was tried: {}", started[1].prompt);
    assert!(started[1].prompt.contains("cargo test"), "and which commands already ran");
}

#[tokio::test]
async fn with_nothing_else_to_try_the_blocked_answer_is_kept() {
    let mut r = rig_with(&[(Codex, State::Ready)], BLOCKED);
    let report = r.turn("run the tests and fix what fails", want(TaskType::Feature)).await;
    assert_eq!(report.status, TurnStatus::Answered, "{}", report.message);
    assert_eq!(report.provider, Some(Codex));
    assert_eq!(report.attempts, 1);
    assert_eq!(r.ui.texts, vec!["I could not run the tests because my sandbox has no network access.".to_string()]);
    assert!(!r.ui.notes.iter().any(|n| n.contains("trying another provider")), "{:?}", r.ui.notes);
}

#[tokio::test]
async fn the_failover_cap_keeps_the_blocked_answer() {
    let ready = [Claude, Codex];
    let mut r = rig(&ready);
    r.engine.guards.failover = crate::domain::failover_policy::FailoverPolicy { max_attempts: Some(1), paid_fallback: true };
    let a = first_choice(TaskType::Feature, &ready);
    r.script(a, BLOCKED);
    let report = r.turn("run the tests and fix what fails", want(TaskType::Feature)).await;
    assert_eq!((report.status, report.provider, report.attempts), (TurnStatus::Answered, Some(a), 1));
    assert!(report.text.contains("no network access"));
}

#[tokio::test]
async fn an_answer_about_permissions_in_the_code_is_not_blocked() {
    let ready = [Claude, Codex];
    let mut r = rig(&ready);
    let a = first_choice(TaskType::Feature, &ready);
    r.script(a, ABOUT_PERMISSIONS);
    let report = r.turn("the deploy script says permission denied", want(TaskType::Feature)).await;
    assert_eq!((report.provider, report.attempts), (Some(a), 1));
    assert!(report.text.starts_with("Fixed the permission denied error"));
}

#[tokio::test]
async fn when_the_next_provider_fails_too_the_blocked_answer_comes_back() {
    let ready = [Claude, Codex];
    let mut r = rig(&ready);
    let a = first_choice(TaskType::Feature, &ready);
    let b = if a == Claude { Codex } else { Claude };
    r.script(a, BLOCKED);
    r.script(b, AUTH);
    let report = r.turn("run the tests and fix what fails", want(TaskType::Feature)).await;
    assert_eq!(report.status, TurnStatus::Answered, "{}", report.message);
    assert_eq!(report.provider, Some(a));
    assert_eq!(report.attempts, 2);
    assert_eq!(r.ui.texts, vec!["I could not run the tests because my sandbox has no network access.".to_string()]);
    assert!(r.ui.notes.iter().any(|n| n.contains(&format!("no other model could take this turn, so this is {a}'s answer"))), "{:?}", r.ui.notes);
}
