//! Security work never goes to OpenCode's Go plan, what follows it goes there only when the person
//! says so, and whoever is refused is told why.

use super::opencode_go::with_go;
use super::persistence::StateDir;
use super::*;
use ProviderId::OpenCodeGo;

const AUDIT: &str = "audit the login code for security vulnerabilities";
const FOUND: &str = "printf 'FIN:found SQL-INJECTION in login\\n'";
const TOLD: &str = "read a; read b; printf 'ECHO:%s\\nFIN:found SQL-INJECTION in login\\n' \"${b#MSG:}\"";

fn sent_to_go(r: &Rig) -> Vec<String> {
    r.started().into_iter().filter(|s| s.provider == OpenCodeGo).map(|s| s.prompt).collect()
}

/// A conversation on Claude that had security work: asked for, or typed while it ran.
async fn after_security_work(routing: bool, typed: bool) -> Rig {
    let mut r = with_go(&[Claude], OK);
    r.engine.set_enabled(routing);
    r.engine.set_pin(Pin::Provider(Claude));
    r.script(Claude, if typed { TOLD } else { FOUND });
    r.ui.typed = typed.then_some("now check the login code for security vulnerabilities");
    let report = r.engine.run(if typed { "add a retry" } else { AUDIT }, &mut r.ui).await;
    assert_eq!(report.provider, Some(Claude), "{}", report.message);
    r.engine.set_pin(Pin::Auto);
    r
}

#[tokio::test]
async fn alone_it_takes_reviews_and_hard_debugging_each_time() {
    for routing in [true, false] {
        for prompt in ["review my changes", "the worker crashes with a panic in the scheduler after ten minutes, only on the second run"] {
            let mut r = with_go(&[], OK);
            r.engine.set_enabled(routing);
            for _ in 0..2 {
                let report = r.engine.run(prompt, &mut r.ui).await;
                assert_eq!(report.provider, Some(OpenCodeGo), "routing {routing} {prompt}: {}", report.message);
            }
        }
    }
    let mut r = with_go(&[Claude], OK);
    r.script(Claude, QUOTA);
    for turn in 0..2 {
        let report = r.engine.run("review my changes", &mut r.ui).await;
        assert_eq!(report.provider, Some(OpenCodeGo), "turn {turn}: {}", report.message);
    }
}

#[tokio::test]
async fn what_follows_security_work_leaves_it_out_and_says_why() {
    for (routing, typed) in [(true, false), (true, true), (false, false), (false, true)] {
        for next in ["fix all of these", "yes, do it", "add a page for the team"] {
            let mut r = after_security_work(routing, typed).await;
            r.script(Claude, QUOTA);
            let report = r.engine.run(next, &mut r.ui).await;
            assert_eq!(sent_to_go(&r), [""; 0], "routing {routing} typed {typed} {next}");
            let word = if typed { "security" } else { "audit" };
            let why = format!("conversation had security work: \"{word}\" in an earlier message. `/model opencode-go` uses it anyway");
            assert!(report.message.contains(&why), "{}", report.message);
        }
    }
}

#[tokio::test]
async fn work_that_was_only_judged_to_be_security_counts_too_also_after_a_restart_and_compacting() {
    let judged = || ProviderWant { security_p: 0.95, ..want(TaskType::Explain) };
    for (restart, compact) in [(false, false), (true, false), (false, true), (true, true)] {
        let (repo, state) = (Repo::new("go-security", false), StateDir::new("go-security"));
        let both = [(Claude, State::Ready), (OpenCodeGo, State::Ready)];
        let open = || {
            let mut r = rig_in(repo.0.clone(), &both, OK);
            r.engine = r.engine.with_persistence(Some(state.0.clone()));
            r
        };
        let mut r = open();
        r.turn("can a viewer see the private boards of others", judged()).await;
        if compact {
            assert!(r.engine.summary_context().engine.sessions.security_before().is_some(), "the summary is not Go's either");
            r.engine.continue_session();
            r.engine.now = Arc::new(Box::new(|| NOW + 60_000));
            r.engine.set_pin(Pin::Provider(Claude));
            r.turn("go on", want(TaskType::Feature)).await;
        }
        if restart {
            r = open();
            r.engine.now = Arc::new(Box::new(|| NOW + 120_000));
            r.engine.resume().unwrap();
        }
        r.engine.set_pin(Pin::Auto);
        r.script(Claude, QUOTA);
        let report = r.turn("fix it", want(TaskType::Feature)).await;
        assert_eq!(sent_to_go(&r), [""; 0], "restart {restart} compact {compact}");
        assert!(report.message.contains("an earlier message was judged so"), "{}", report.message);
        r.engine.new_session();
        assert_eq!(r.turn("add a page", want(TaskType::Feature)).await.provider, Some(OpenCodeGo), "a new conversation starts clean");
    }
}

#[tokio::test]
async fn pinned_it_gets_the_conversation_and_that_is_said_once_before() {
    for routing in [true, false] {
        for pin in [Pin::Provider(OpenCodeGo), Pin::Model(OpenCodeGo, "glm-5.4".into())] {
            let mut r = after_security_work(routing, false).await;
            r.engine.set_pin(pin.clone());
            for next in ["fix all of these", "and the next one"] {
                assert_eq!(r.engine.run(next, &mut r.ui).await.provider, Some(OpenCodeGo), "routing {routing} {pin}");
            }
            assert!(sent_to_go(&r)[0].contains("SQL-INJECTION"));
            let said: Vec<_> = r.ui.notes.iter().filter(|n| n.contains("has security work in it: \"audit\" in an earlier message")).collect();
            assert_eq!(said.len(), 1, "{:?}", r.ui.notes);
            let at = |what: &str| r.ui.seen.iter().rposition(|s| s.starts_with(what)).unwrap();
            assert!(at("note:") < at("text:"), "{:?}", r.ui.seen);
        }
    }
    let mut plain = with_go(&[Claude], OK);
    plain.engine.set_pin(Pin::Provider(Claude));
    plain.engine.run("add a retry", &mut plain.ui).await;
    plain.engine.set_pin(Pin::Provider(OpenCodeGo));
    plain.engine.run("and a test", &mut plain.ui).await;
    assert_eq!((sent_to_go(&plain).len(), plain.ui.notes.iter().any(|n| n.contains("security"))), (1, false), "{:?}", plain.ui.notes);
}

#[tokio::test]
async fn a_security_message_never_goes_and_the_answer_names_the_word() {
    let why = "\"escape\" in your message reads as security work";
    let ask = "close the modal when I press Escape";
    for routing in [true, false] {
        for pin in [Pin::Auto, Pin::Provider(OpenCodeGo), Pin::Model(OpenCodeGo, "glm-5.4".into())] {
            let mut r = with_go(&[], OK);
            r.engine.set_enabled(routing);
            r.engine.set_pin(pin.clone());
            let report = r.engine.run(ask, &mut r.ui).await;
            assert!(r.started().is_empty() && report.message.contains(why), "routing {routing} {pin}: {}", report.message);
        }
    }
    let mut asked = with_go(&[Claude], OK);
    let message = "use opencode-go: close the modal when I press Escape";
    asked.engine.read_prompt_route(message);
    assert_eq!(asked.engine.run(message, &mut asked.ui).await.provider, Some(Claude));
    assert!(asked.ui.notes.iter().any(|n| n.starts_with("opencode-go can't take this turn (") && n.contains(why)), "{:?}", asked.ui.notes);
    let mut off = with_go(&[Claude], OK);
    off.engine.set_enabled(false);
    off.engine.set_pin(Pin::Provider(OpenCodeGo));
    off.engine.run(ask, &mut off.ui).await;
    assert!(off.ui.routes[0].contains("(pin opencode-go ignored: \"escape\" in your message"), "{:?}", off.ui.routes);
    let mut left = with_go(&[Claude], OK);
    let message = "don't use claude. close the modal when I press Escape";
    left.engine.read_prompt_route(message);
    let report = left.engine.run(message, &mut left.ui).await;
    assert!(report.message.contains(why) && report.message.contains("claude"), "{}", report.message);
}

#[tokio::test]
async fn a_judged_message_without_such_a_word_says_that_it_was_judged() {
    let mut r = with_go(&[], OK);
    let report = r.turn("who can open the private boards", ProviderWant { security_p: 0.95, ..want(TaskType::Explain) }).await;
    assert!(report.message.contains("your message was judged to be security work"), "{}", report.message);
}

#[tokio::test]
async fn hard_work_is_not_taken_for_security_work_with_routing_off() {
    for pin in [Pin::Auto, Pin::Provider(OpenCodeGo)] {
        let mut r = with_go(&[], OK);
        r.engine.set_enabled(false);
        r.engine.set_pin(pin);
        let hard = CodeWant { tier: 2, confident: true, security: false, reason: "confidently reasoning".into(), signals: Value::Null.into() };
        let report = r.engine.run_judged("design the retry strategy", Judged::Legacy(hard), &mut r.ui).await;
        assert_eq!(report.provider, Some(OpenCodeGo), "{}", report.message);
    }
}

#[tokio::test]
async fn a_team_pin_gives_way_after_security_work_and_says_so() {
    let mut r = after_security_work(true, false).await;
    r.engine.set_team_pin(Pin::Provider(OpenCodeGo));
    let report = r.engine.run("fix all of these", &mut r.ui).await;
    assert_eq!((report.provider, sent_to_go(&r).len()), (Some(Claude), 0), "{}", report.message);
    assert!(r.ui.routes.last().unwrap().contains(".kael/team.json pin to opencode-go skipped: this conversation had security work"), "{:?}", r.ui.routes);
}

#[tokio::test]
async fn the_workers_of_such_a_conversation_are_not_its_either() {
    let avoids_go = |r: &Rig| r.attached.lock().unwrap().last().unwrap().1.args.iter().any(|a| a.contains("opencode-go:glm-5.4"));
    let parts = || ProviderWant { orchestration: kael_judgment::domain::orchestration::Orchestration::new(0.9, 0.1), ..new_task(TaskType::Review) };
    let mut r = super::orchestration::orchestrating(after_security_work(true, false).await);
    r.turn("rebuild the whole importer", parts()).await;
    assert!(avoids_go(&r));
    let mut plain = super::orchestration::orchestrating(with_go(&[Claude], OK));
    plain.turn("rebuild the whole importer", parts()).await;
    assert!(!avoids_go(&plain));
}

#[tokio::test]
async fn the_reason_stays_true_when_another_model_took_over_since_it_was_typed() {
    for (typed, word) in [("now check the login code for security vulnerabilities", "security"), ("rebase on origin/main when you are done", "origin")] {
        for pin in [Pin::Provider(OpenCodeGo), Pin::Model(OpenCodeGo, "glm-5.4".into())] {
            let mut r = with_go(&[Claude, Codex], OK);
            r.script(Claude, "printf 'TOOL:Read a.rs\\n'; read a; read b; printf 'ECHO:%s\\nFAIL:usage limit reached|1794853451\\n' \"${b#MSG:}\"");
            r.script(Codex, "printf 'TOOL:Read z.rs\\n'; sleep 0.2; printf 'TEXT:reading\\n'; sleep 0.1; printf 'FIN:done\\n'");
            r.engine.set_pin(Pin::Provider(Claude));
            r.ui.typed = Some(typed);
            let (to, news) = tokio::sync::watch::channel(r.engine.settings());
            r.engine.follow_settings(Some(news));
            let (mut after, started) = (r.engine.settings(), r.started.clone());
            after.pin = pin.clone();
            tokio::spawn(async move {
                while !started.lock().unwrap().iter().any(|s: &Started| s.provider == Codex) {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
                to.send_replace(after);
                std::future::pending::<()>().await;
            });
            let report = r.turn("add a retry", want(TaskType::Feature)).await;
            assert_eq!((report.provider, sent_to_go(&r).len()), (Some(Codex), 0), "{:?}", r.ui.notes);
            let why = format!("{pin} can't take this answer over (\"{word}\" in what you typed meanwhile reads as security work, which opencode-go never gets)");
            assert!(r.ui.notes.iter().any(|n| n.starts_with(&why)), "{:?}", r.ui.notes);
        }
    }
}

#[test]
fn leaving_it_out_by_the_name_it_is_called_is_heard() {
    let mut r = with_go(&[Claude], OK);
    r.engine.read_prompt_route("avoid opencode go for this");
    assert!(r.engine.asked.rules_out(OpenCodeGo, "glm-5.4"));
}

#[tokio::test]
async fn a_conversation_that_had_security_work_since_is_not_named_by_it() {
    for (second, names) in [(AUDIT, false), ("add a retry", true)] {
        let mut r = with_go(&[Claude], OK);
        for (pin, message) in [(OpenCodeGo, "look at the importer"), (Claude, second)] {
            r.engine.set_pin(Pin::Provider(pin));
            r.engine.run(message, &mut r.ui).await;
        }
        r.engine.runtime.cool_down(Claude, None, NOW);
        assert_eq!(r.engine.name_session().await != crate::application::engine::Naming::NoModel, names, "{second}");
    }
}

#[tokio::test]
async fn with_routing_off_what_was_judged_to_be_security_work_counts_later_too() {
    for (security, reason) in [(true, "changes auth/session code (standard 0.90, edit p 0.90, sec p 0.60)"), (false, "everyday (standard 0.90, edit p 0.90, sec p 0.10)")] {
        let mut r = with_go(&[Claude], OK);
        r.engine.set_enabled(false);
        r.engine.set_pin(Pin::Provider(Claude));
        let judged = CodeWant { tier: 1, confident: true, security, reason: reason.into(), signals: Value::Null.into() };
        r.engine.run_judged("keep people on the page after they come back", Judged::Legacy(judged), &mut r.ui).await;
        r.engine.set_pin(Pin::Auto);
        r.script(Claude, QUOTA);
        r.engine.run("fix the first two", &mut r.ui).await;
        assert_eq!(sent_to_go(&r).len(), usize::from(!security), "{reason}");
    }
}
