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
    r.ui.typed = typed.then_some("and does the admin page redirect when the session is over");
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
            let word = if typed { "admin" } else { "audit" };
            let why = format!("conversation had security work (\"{word}\" in an earlier message reads as security work). `/model opencode-go` uses it anyway");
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
            assert!(r.engine.summary_context(None).engine.sessions.security().is_some(), "the summary is not Go's either");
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
        assert!(report.message.contains("an earlier message was judged to be security work"), "{}", report.message);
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
            let said: Vec<_> = r.ui.notes.iter().filter(|n| n.contains("has security work in it (\"audit\" in an earlier message")).collect();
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
    let judged = ProviderWant { security_p: 0.95, ..want(TaskType::Explain) };
    let report = with_go(&[], OK).turn("who can open the private boards", judged).await;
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

/// How a front end sends `words` with what Kael puts in front of them.
async fn say_after(r: &mut Rig, notes: &str, words: &str) -> TurnReport {
    r.engine.judge_by(words);
    r.engine.run(&format!("{notes}{}{words}", kael_session::domain::turn_record::NOTES_END), &mut r.ui).await
}

#[tokio::test]
async fn what_kael_puts_in_front_of_a_message_is_not_judged_and_the_message_is() {
    let notes = "Notes the user keeps for this project (project memory):\n- run cargo xtask audit before a release";
    for routing in [true, false] {
        for pin in [Pin::Auto, Pin::Provider(OpenCodeGo)] {
            let mut r = with_go(&[], OK);
            r.engine.set_enabled(routing);
            r.engine.set_pin(pin.clone());
            let report = say_after(&mut r, notes, "add a page for the team").await;
            assert_eq!(report.provider, Some(OpenCodeGo), "routing {routing} {pin}: {}", report.message);
            let refused = say_after(&mut r, notes, AUDIT).await;
            assert_eq!(refused.status, TurnStatus::NoRoute, "routing {routing} {pin}");
            assert_eq!(r.engine.run("and a test", &mut r.ui).await.provider, Some(OpenCodeGo), "a message that was refused is not in the conversation");
            assert_eq!(r.engine.run(AUDIT, &mut r.ui).await.status, TurnStatus::NoRoute, "the words of the message before do not stand in for this one's");
        }
    }
}

#[tokio::test]
async fn a_conversation_can_be_compacted_on_go_and_goes_on_there() {
    for routing in [true, false] {
        for others in [&[][..], &[Claude]] {
            let mut r = with_go(others, "printf 'FIN:done: I changed the unsafe signature in parse.rs\\n'");
            r.engine.set_enabled(routing);
            if !others.is_empty() {
                r.engine.set_pin(Pin::Provider(OpenCodeGo));
            }
            r.engine.run("add a retry", &mut r.ui).await;
            let prompt = r.engine.compact_prompt(None);
            let report = r.engine.summary_context(None).engine.run(&prompt, &mut r.ui).await;
            assert_eq!(report.provider, Some(OpenCodeGo), "routing {routing} {others:?}: {}", report.message);
            r.engine.continue_session();
            let report = say_after(&mut r, &Engine::compact_note(&report.text), "add a page for the team").await;
            assert_eq!(report.provider, Some(OpenCodeGo), "routing {routing} {others:?}: {}", report.message);
            assert!(r.ui.notes.iter().all(|n| !n.contains("security")), "{:?}", r.ui.notes);
        }
    }
}

#[tokio::test]
async fn after_security_work_a_pin_compacts_and_goes_on_with_one_note() {
    for routing in [true, false] {
        let mut r = after_security_work(routing, false).await;
        r.script(Claude, QUOTA);
        let prompt = r.engine.compact_prompt(None);
        let report = r.engine.summary_context(None).engine.run(&prompt, &mut r.ui).await;
        assert_eq!((report.status, sent_to_go(&r).len()), (TurnStatus::NoRoute, 0), "by itself Kael does not pick it");
        r.engine.set_pin(Pin::Provider(OpenCodeGo));
        let report = r.engine.summary_context(None).engine.run(&prompt, &mut r.ui).await;
        assert_eq!(report.provider, Some(OpenCodeGo), "{}", report.message);
        r.engine.continue_session();
        let report = say_after(&mut r, "Summary: two security vulnerabilities were found.", "add a page for the team").await;
        assert_eq!(report.provider, Some(OpenCodeGo), "routing {routing}: {}", report.message);
        assert_eq!(r.ui.notes.iter().filter(|n| n.starts_with("[opencode-go]")).count(), 1, "{:?}", r.ui.notes);
        r.engine.set_pin(Pin::Provider(Claude));
        r.engine.runtime.clear_cooldown(Claude);
        r.script(Claude, FOUND);
        r.engine.run(AUDIT, &mut r.ui).await;
        r.engine.set_pin(Pin::Provider(OpenCodeGo));
        r.engine.run("and the next one", &mut r.ui).await;
        assert_eq!(r.ui.notes.iter().filter(|n| n.starts_with("[opencode-go]")).count(), 2, "new security work is said anew: {:?}", r.ui.notes);
    }
}

#[tokio::test]
async fn a_security_turn_that_was_stopped_counts() {
    let mut r = with_go(&[Claude], HANGS);
    r.engine.set_pin(Pin::Provider(Claude));
    let cancel = Cancel::new();
    r.ui.cancel_on_tool = Some(cancel.clone());
    let judged = Judged::Providers(Some(ProviderWant { security_p: 0.95, ..want(TaskType::Explain) }));
    assert_eq!(r.engine.run_judged_cancellable("who can open the private boards", judged, &mut r.ui, &cancel).await.status, TurnStatus::Cancelled);
    assert_eq!(r.engine.sessions.security(), Some("an earlier message was judged to be security work"));
}

#[tokio::test]
async fn workers_avoid_go_after_security_work_also_while_it_rests_and_without_a_key_nobody_names_it() {
    let named = |r: &Rig| r.attached.lock().unwrap().last().unwrap().1.args.iter().any(|a| a.contains("opencode-go"));
    let parts = || ProviderWant { orchestration: kael_judgment::domain::orchestration::Orchestration::new(0.9, 0.1), ..new_task(TaskType::Review) };
    let mut resting = super::orchestration::orchestrating(after_security_work(true, false).await);
    resting.engine.runtime.cool_down(OpenCodeGo, None, NOW);
    resting.turn("rebuild the whole importer", parts()).await;
    assert!(named(&resting));
    let mut plain = super::orchestration::orchestrating(with_go(&[Claude], OK));
    plain.turn("rebuild the whole importer", parts()).await;
    assert!(!named(&plain));
    let mut without = super::orchestration::orchestrating(rig_with(&[(Claude, State::Ready), (OpenCodeGo, State::NoKey)], OK));
    without.engine.run(AUDIT, &mut without.ui).await;
    without.turn("rebuild the whole importer", parts()).await;
    assert!(!named(&without));
    let mut barred = rig_with(&[(DeepSeek, State::Ready), (OpenCodeGo, State::NoKey)], OK);
    let refused = barred.engine.run(AUDIT, &mut barred.ui).await.message;
    assert!(refused.contains("Security work never goes to deepseek or grok: \"audit\" in your message") && !refused.contains("opencode"), "{refused}");
}

#[tokio::test]
async fn a_summary_of_security_work_goes_to_none_that_gets_no_such_work() {
    for other in [Grok, DeepSeek, OpenCodeGo] {
        let mut r = rig_with(&[(Claude, State::Ready), (other, State::Ready)], OK);
        r.engine.set_pin(Pin::Provider(Claude));
        r.script(Claude, FOUND);
        r.engine.run(AUDIT, &mut r.ui).await;
        r.engine.set_pin(Pin::Auto);
        r.script(Claude, QUOTA);
        let prompt = r.engine.compact_prompt(None);
        let report = r.engine.summary_context(None).engine.run(&prompt, &mut r.ui).await;
        assert_eq!(report.status, TurnStatus::NoRoute, "{other}: {}", report.message);
        assert!(r.started().iter().all(|s| s.provider == Claude), "{other}");
        let why = if other == OpenCodeGo { "conversation had security work" } else { "never goes to deepseek or grok, and this conversation had some" };
        assert!(report.message.contains(&format!("{why} (\"audit\" in an earlier message")), "{}", report.message);
    }
}

#[tokio::test]
async fn what_the_person_asks_a_summary_to_keep_is_theirs() {
    let mut r = with_go(&[], OK);
    r.engine.run("add a retry", &mut r.ui).await;
    let focus = Some("the SQL injection and the leaked password in login.rs");
    let prompt = r.engine.compact_prompt(focus);
    assert_eq!(r.engine.summary_context(focus).engine.run(&prompt, &mut r.ui).await.status, TurnStatus::NoRoute);
}

#[tokio::test]
async fn what_kael_writes_still_counts_for_the_model_and_only_the_last_resort_goes_by_the_persons_words() {
    let review = "Review the uncommitted changes. Look for security vulnerabilities, too.";
    for (ready, takes) in [(&[Claude, Grok, OpenCodeGo][..], Claude), (&[Codex, Grok, OpenCodeGo], Codex), (&[Grok], Grok), (&[DeepSeek], DeepSeek), (&[OpenCodeGo], OpenCodeGo)] {
        let ready: Vec<_> = ready.iter().map(|p| (*p, State::Ready)).collect();
        let mut r = rig_with(&ready, OK);
        r.engine.judge_by("Review the uncommitted changes.");
        let report = r.engine.run(review, &mut r.ui).await;
        assert_eq!(report.provider, Some(takes), "{}", report.message);
        assert_eq!(r.engine.sessions.security(), None, "the person asked for no security work");
        let whole = rig_with(&ready, OK).engine.run(review, &mut r.ui).await;
        assert_eq!((whole.provider, whole.model), if ready.len() > 1 { (report.provider, report.model) } else { (None, None) }, "as if Kael had written none of it");
    }
}

#[tokio::test]
async fn go_that_is_asked_for_takes_a_message_that_only_kaels_notes_make_security_work() {
    let mut r = with_go(&[Claude], OK);
    r.engine.read_prompt_route("use opencode-go: add a page for the team");
    assert_eq!(say_after(&mut r, "- run cargo xtask audit before a release", "use opencode-go: add a page for the team").await.provider, Some(OpenCodeGo));
}

#[tokio::test]
async fn a_reopened_conversation_still_knows_that_kaels_words_were_not_the_persons() {
    for reopened in [false, true] {
        let (repo, state) = (Repo::new("go-reopened", false), StateDir::new("go-reopened"));
        let open = || {
            let mut r = rig_in(repo.0.clone(), &[(Claude, State::Ready), (OpenCodeGo, State::Ready)], OK);
            r.engine = r.engine.with_persistence(Some(state.0.clone()));
            r
        };
        let mut r = open();
        r.engine.judge_by("Review the uncommitted changes in this repository.");
        let report = r.engine.run("Review the uncommitted changes. Look for security holes and hardcoded secrets.", &mut r.ui).await;
        assert_eq!(report.provider, Some(Claude));
        if reopened {
            r = open();
            r.engine.now = Arc::new(Box::new(|| NOW + 120_000));
            r.engine.resume().unwrap();
            assert_eq!(r.engine.sessions.turns(), 1);
        }
        r.script(Claude, QUOTA);
        let report = r.engine.run("add a page for the team", &mut r.ui).await;
        assert_eq!(report.provider, Some(OpenCodeGo), "reopened {reopened}: {}", report.message);
    }
}
