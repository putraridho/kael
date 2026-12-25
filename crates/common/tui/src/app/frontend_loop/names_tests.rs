use super::*;
use crate::app::frontend_loop::beside::Beside;
use crate::input::history::History;
use crate::repl::session::tests::{rig, run, Rig};

const NAMES_IT: &str = "case \"$FAKE_PROMPT\" in *'You name coding sessions'*) printf 'FIN:Parser fix\\n';; *) printf 'FIN:done\\n';; esac";
const FAILS: &str = "case \"$FAKE_PROMPT\" in *'You name coding sessions'*) printf 'FAIL:server overloaded\\n';; *) printf 'FIN:done\\n';; esac";

/// A saved session called "my work", with one answer.
async fn session(name: &str, script: &str) -> (Rig, App) {
    let mut r = rig(name, script);
    r.repl.engine.set_state_dir(Some(r.dir.join("state")));
    run(&mut r, "fix the parser").await;
    run(&mut r, "/rename my work").await;
    r.out.clear();
    let app = App::new(r.dir.clone(), History::default(), r.repl.engine.mode(), "auto".into(), Vec::new());
    (r, app)
}

/// What a name asked for now comes to; nobody has taken it yet.
async fn asked(names: &mut Names, repl: &Repl) {
    names.rename(repl);
    let ended = names.ended().await;
    names.take(ended);
}

#[tokio::test]
async fn the_name_asked_for_reaches_the_session_and_its_use_is_counted() {
    let (mut r, mut app) = session("names-taken", NAMES_IT).await;
    let mut names = Names::default();
    let spent = format!("{:?}", r.repl.engine.guards.meter);
    asked(&mut names, &r.repl).await;
    names.settle(&mut app, &mut r.repl);
    assert_eq!((r.repl.engine.sessions.name(), app.session_name.as_deref()), (Some("Parser fix"), Some("Parser fix")));
    assert_ne!(format!("{:?}", r.repl.engine.guards.meter), spent);
}

#[tokio::test]
async fn asking_twice_asks_one_model_once() {
    let (mut r, mut app) = session("names-twice", NAMES_IT).await;
    let mut names = Names::default();
    names.rename(&r.repl);
    names.rename(&r.repl);
    names.name(&r.repl);
    assert_eq!(names.asking.len(), 1);
    let ended = names.ended().await;
    names.take(ended);
    names.settle(&mut app, &mut r.repl);
    assert_eq!(r.out.text().matches("is now called").count(), 1, "{}", r.out.text());
}

#[tokio::test]
async fn a_name_the_person_gives_meanwhile_wins_also_when_it_is_the_one_they_had() {
    for (script, come) in [(NAMES_IT, false), (NAMES_IT, true), (FAILS, false), (FAILS, true)] {
        let (mut r, mut app) = session("names-given", script).await;
        let mut names = Names::default();
        names.rename(&r.repl);
        if come {
            let ended = names.ended().await;
            names.take(ended);
        }
        names.given(&r.repl);
        run(&mut r, "/rename my work").await;
        if !come {
            let ended = names.ended().await;
            names.take(ended);
        }
        r.out.clear();
        names.settle(&mut app, &mut r.repl);
        assert_eq!(r.repl.engine.sessions.name(), Some("my work"));
        assert_eq!(r.out.text(), "", "nothing to say about the name they no longer want");
        assert!(names.awaited.is_empty() && names.answered.is_empty());
    }
}

#[tokio::test]
async fn a_name_that_comes_while_the_session_may_leave_is_for_the_chat_it_was_asked_in() {
    let (mut r, mut app) = session("names-leaving", NAMES_IT).await;
    let asked_in = r.repl.engine.session_path().unwrap().to_path_buf();
    let mut beside = Beside::default();
    beside.names.rename(&r.repl);
    beside.open(&mut r.repl, true);
    let ended = beside.ended().await;
    beside.take(ended, &mut app, None);
    assert!(!r.out.text().contains("Parser fix"), "{}", r.out.text());
    r.repl.fresh_session();
    run(&mut r, "another topic").await;
    run(&mut r, "/rename other").await;
    assert!(beside.close(&mut r.repl));
    beside.take_names(&mut app, &mut r.repl);
    assert_eq!(r.repl.engine.sessions.name(), Some("other"));
    assert!(r.out.text().contains("the chat you left is now called \u{201c}Parser fix\u{201d}"), "{}", r.out.text());
    r.repl.engine.resume_from(&asked_in).unwrap();
    assert_eq!(r.repl.engine.sessions.name(), Some("Parser fix"));
}

#[tokio::test]
async fn a_name_that_comes_during_a_turn_is_shown_at_once_and_kept_after_it() {
    let (mut r, mut app) = session("names-turn", NAMES_IT).await;
    let mut beside = Beside::default();
    beside.open(&mut r.repl, false);
    beside.run(crate::command::parse("/rename"));
    let ended = beside.ended().await;
    beside.take(ended, &mut app, None);
    assert!(r.out.text().contains("now called \u{201c}Parser fix\u{201d} (it was \u{201c}my work\u{201d})"), "{}", r.out.text());
    assert_eq!(r.repl.engine.sessions.name(), Some("my work"), "the turn has the session");
    assert!(beside.close(&mut r.repl));
    let path = r.repl.engine.session_path().unwrap().to_path_buf();
    r.repl.engine.new_session();
    r.repl.engine.resume_from(&path).unwrap();
    assert_eq!(r.repl.engine.sessions.name(), Some("Parser fix"), "saved");
}

#[tokio::test]
async fn local_only_stops_the_asking_and_says_what_the_session_is_called_now() {
    let (mut r, _) = session("names-private", NAMES_IT).await;
    let mut names = Names::default();
    names.rename(&r.repl);
    r.out.clear();
    names.keep_private(&r.repl);
    names.keep_private(&r.repl);
    let ended = names.ended().await;
    names.take(ended);
    assert!(names.answered.is_empty());
    let o = r.out.text();
    assert!(o.lines().count() == 1 && o.contains("The name stays \u{201c}my work\u{201d}") && o.contains("local-only"), "{o}");
    names.rename(&r.repl);
    r.repl.fresh_session();
    r.out.clear();
    names.keep_private(&r.repl);
    assert_eq!(r.out.text(), "", "the open chat did not ask");
}
