//! OpenCode's Go plan beside other providers: what it is asked, what it never is, and that its
//! limit is its own.

use super::*;
use crate::application::engine::Naming;
use ProviderId::OpenCodeGo;

const LIMIT: &str = "printf 'FAIL:Go usage limit exceeded, usage limit reached · resets in 2h 10m\\n'";

pub(super) fn with_go(others: &[ProviderId], script: &'static str) -> Rig {
    let states: Vec<_> = others.iter().chain([&OpenCodeGo]).map(|p| (*p, State::Ready)).collect();
    rig_with(&states, script)
}

#[tokio::test]
async fn it_takes_everyday_work_and_never_security_or_the_hardest() {
    let mut r = with_go(&[], OK);
    assert_eq!(r.turn("add a retry", want(TaskType::Feature)).await.provider, Some(OpenCodeGo));
    for task in [TaskType::Security, TaskType::Review, TaskType::HardDebug] {
        let mut r = with_go(&[Claude], OK);
        assert_eq!(r.turn("look at this", want(task)).await.provider, Some(Claude), "{task}");
    }
    let mut alone = with_go(&[], OK);
    let refused = alone.turn("check the login code for holes", want(TaskType::Security)).await;
    assert!(alone.started().is_empty() && refused.message.contains("opencode-go"), "{}", refused.message);
}

#[tokio::test]
async fn its_limit_pauses_it_alone_until_the_reset_and_another_provider_goes_on() {
    let mut r = with_go(&[Claude, Codex], OK);
    r.script(OpenCodeGo, LIMIT);
    r.engine.set_pin(Pin::Provider(OpenCodeGo));
    let report = r.turn("add a retry", want(TaskType::Feature)).await;
    assert!(!report.text.is_empty() && report.provider != Some(OpenCodeGo), "{:?}", report.provider);
    let left = |r: &Rig, p| r.engine.runtime.cooldown_left(p, r.clock.load(Ordering::SeqCst));
    assert_eq!(left(&r, OpenCodeGo), Some(130 * 60_000));
    assert!(left(&r, Claude).is_none() && left(&r, Codex).is_none());
    r.engine.set_pin(Pin::Auto);
    r.script(OpenCodeGo, OK);
    let before = r.started().len();
    r.turn("and one more", want(TaskType::Feature)).await;
    assert!(r.started()[before..].iter().all(|s| s.provider != OpenCodeGo), "not asked again before the reset");
}

#[tokio::test]
async fn it_names_only_a_conversation_it_took_part_in() {
    let mut r = with_go(&[Claude], OK);
    r.engine.set_pin(Pin::Provider(Claude));
    r.turn("check the login code for holes", want(TaskType::Security)).await;
    assert!(!matches!(r.engine.name_session().await, Naming::NoModel));
    assert!(r.started().iter().all(|s| s.provider == Claude), "{:?}", r.started());
    let mut own = with_go(&[], OK);
    own.turn("add a retry", want(TaskType::Feature)).await;
    assert!(!matches!(own.engine.name_session().await, Naming::NoModel));
    for (reply, names) in [("done", true), ("I found a leaked password", false)] {
        let mut own = with_go(&[], if names { OK } else { "printf 'FIN:I found a leaked password\\n'" });
        own.turn("look at the importer", want(TaskType::Feature)).await;
        assert_eq!(!matches!(own.engine.name_session().await, Naming::NoModel), names, "{reply}");
    }
}

#[tokio::test]
async fn it_does_not_count_among_the_plans_that_are_nearly_used_up() {
    use kael_backend::{PlanUsage, PlanWindow};
    use kael_judgment::domain::orchestration::Orchestration;
    use kael_providers::domain::funding::{Funding, Fundings};
    let mut r = super::orchestration::orchestrating(with_go(&[Claude], OK));
    r.engine.runtime.fundings = Fundings::default().with(Claude, Funding::Login);
    let later = 4_000_000_000;
    let week = PlanWindow { window: "week".into(), utilization: 0.85, resets_at: Some(later) };
    r.engine.runtime.note_plan(Claude, PlanUsage { other: Some(week), ..PlanUsage::single("5h", 0.1, Some(later)) });
    let swarm = Orchestration { swarm_p: Some(0.97), ..Orchestration::new(0.9, 0.1) };
    r.turn("port every handler", ProviderWant { orchestration: swarm, ..new_task(TaskType::Review) }).await;
    assert!(r.ui.notes.iter().any(|n| n.contains("plans are nearly used up")), "{:?} {:?}", r.ui.notes, r.ui.routes);
}

#[tokio::test]
async fn security_work_stays_away_from_it_with_routing_off_too() {
    let strong = || CodeWant { tier: 2, confident: true, security: true, reason: "security-sensitive".into(), signals: Value::Null.into() };
    for (others, pin) in [(&[Claude][..], Pin::Auto), (&[], Pin::Auto), (&[Claude], Pin::Provider(OpenCodeGo)), (&[Claude], Pin::Model(OpenCodeGo, "glm-5.4".into()))] {
        let mut r = with_go(others, OK);
        r.script(Claude, QUOTA);
        r.engine.set_enabled(false);
        r.engine.set_pin(pin.clone());
        r.engine.run_judged("check the login code for holes", Judged::Legacy(strong()), &mut r.ui).await;
        assert!(r.started().iter().all(|s| s.provider != OpenCodeGo), "{others:?} {pin}: {:?}", r.started());
    }
    let mut unasked = with_go(&[Claude], OK);
    unasked.engine.set_enabled(false);
    unasked.engine.set_pin(Pin::Provider(OpenCodeGo));
    for prompt in ["check the login code for security vulnerabilities", "change the login code so that session tokens and cookies are checked before the admin redirect"] {
        let report = unasked.engine.run_judged(prompt, Judged::Legacy(CodeWant::unasked(1, "jev not asked (privacy policy)", prompt)), &mut unasked.ui).await;
        assert_eq!(report.provider, Some(Claude), "{}", report.message);
    }
    let mut r = with_go(&[], OK);
    r.engine.set_enabled(false);
    let plain = CodeWant { tier: 1, confident: true, security: false, reason: "everyday".into(), signals: Value::Null.into() };
    let report = r.engine.run_judged("add a retry", Judged::Legacy(plain), &mut r.ui).await;
    assert_eq!(report.provider, Some(OpenCodeGo), "{}", report.message);
}

#[test]
fn a_message_typed_during_its_turn_waits_when_it_may_be_security_work() {
    let r = with_go(&[Claude], OK);
    let taken = |text: &str, p| r.engine.guards.steer_text(Path::new("/tmp"), text, p, "m", 0).is_some();
    assert!(taken("also add a test", OpenCodeGo));
    assert!(!taken("now check the login code for security vulnerabilities", OpenCodeGo));
    assert!(taken("now check the login code for security vulnerabilities", Claude));
}

#[tokio::test]
async fn it_does_not_take_over_a_turn_that_was_told_about_security_work() {
    for (typed, takes_over) in [("now check the login code for security vulnerabilities", false), ("and add a test", true)] {
        for pin in [Pin::Auto, Pin::Provider(Claude)] {
            let mut r = with_go(&[Claude], OK);
            r.script(Claude, "printf 'TOOL:Read a.rs\\n'; read a; read b; printf 'ECHO:%s\\nFAIL:usage limit reached|1794853451\\n' \"${b#MSG:}\"");
            r.ui.typed = Some(typed);
            r.engine.set_pin(pin.clone());
            r.turn("add a retry", want(TaskType::Feature)).await;
            assert_eq!(r.started().iter().any(|s| s.provider == OpenCodeGo), takes_over, "{pin} {typed}: {:?}", r.started());
        }
    }
}

#[tokio::test]
async fn picking_it_does_not_stop_an_answer_that_was_told_about_security_work() {
    let mut r = with_go(&[Claude], OK);
    r.script(Claude, "read a; read b; printf 'ECHO:%s\\nTOOL:Read a.rs\\n' \"${b#MSG:}\"; sleep 0.1; printf 'TEXT:reading\\n'; sleep 0.1; printf 'FIN:looked at both\\n'");
    let (to, news) = tokio::sync::watch::channel(r.engine.settings());
    r.engine.follow_settings(Some(news));
    let mut after = r.engine.settings();
    after.pin = Pin::Provider(OpenCodeGo);
    r.ui.typed = Some("now check the login code for security vulnerabilities");
    r.ui.set_on_tool = Some((to, after));
    let report = r.turn("add a retry", want(TaskType::Feature)).await;
    assert_eq!((report.status, report.provider, r.started().len()), (TurnStatus::Answered, Some(Claude), 1), "{:?}", r.ui.notes);
    assert!(r.ui.notes.iter().any(|n| n.contains("(\"security\" in what you typed meanwhile reads as security work, which opencode-go never gets)")), "{:?}", r.ui.notes);
}
