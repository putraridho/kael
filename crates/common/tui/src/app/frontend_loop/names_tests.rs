use super::*;
use crate::app::frontend_loop::actions::carry_out;
use crate::app::frontend_loop::beside::Beside;
use crate::app::frontend_loop::turn::{start, Stops};
use crate::app::screen_state::Action;
use crate::command::parse;
use crate::input::history::History;
use crate::render::Style;
use crate::repl::session::tests::{rig, run, Rig};
use crate::tty::frontend_screen::Screen;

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
    assert_eq!(names.tasks.len(), 1);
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
        assert!(names.asking.is_empty() && names.answered.is_empty());
    }
}

#[tokio::test]
async fn an_answer_that_was_there_before_the_person_gave_a_name_is_not_taken() {
    let (mut r, mut app) = session("names-too-late", NAMES_IT).await;
    let mut names = Names::default();
    names.rename(&r.repl);
    while !names.asking[0].task.is_finished() {
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    names.given(&r.repl);
    let ended = names.ended().await;
    names.take(ended);
    names.settle(&mut app, &mut r.repl);
    assert_eq!(r.repl.engine.sessions.name(), Some("my work"));
}

#[tokio::test]
async fn a_name_that_cannot_be_saved_is_said() {
    let (mut r, mut app) = session("names-unsaved", NAMES_IT).await;
    let mut names = Names::default();
    asked(&mut names, &r.repl).await;
    kael_session::infrastructure::session_file::refuse_new_sessions(r.repl.engine.state_dir().unwrap());
    names.settle(&mut app, &mut r.repl);
    assert!(r.err.text().contains("could not keep the name for the next session"), "{}", r.out.text());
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
    assert!(r.out.text().contains("the chat you left is now called \u{201c}Parser fix\u{201d} (it was \u{201c}my work\u{201d})"), "{}", r.out.text());
    r.repl.engine.resume_from(&asked_in).unwrap();
    assert_eq!(r.repl.engine.sessions.name(), Some("Parser fix"));
}

#[tokio::test]
async fn a_name_that_comes_during_a_turn_is_shown_at_once_and_kept_after_it() {
    let (mut r, mut app) = session("names-turn", NAMES_IT).await;
    let mut beside = Beside::default();
    beside.open(&mut r.repl, false);
    beside.run(parse("/rename"));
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

/// Take in the next `count` commands and models that end beside the session's work.
async fn take_ended(beside: &mut Beside, app: &mut App, count: usize) {
    for _ in 0..count {
        let ended = beside.ended().await;
        beside.take(ended, app, None);
    }
}

#[tokio::test]
async fn a_name_that_comes_while_the_session_is_compacted_is_saved_at_once() {
    for (line, name) in [("/rename", "Parser fix"), ("/rename typed name", "typed name")] {
        let (mut r, mut app) = session("names-compacting", NAMES_IT).await;
        let before = r.repl.engine.session_path().unwrap().to_path_buf();
        let mut beside = Beside::default();
        beside.open(&mut r.repl, false);
        beside.run(parse(line));
        take_ended(&mut beside, &mut app, 1).await;
        assert!(r.out.text().contains(&format!("now called \u{201c}{name}\u{201d}")), "{}", r.out.text());
        r.repl.engine.continue_session();
        assert!(beside.close(&mut r.repl));
        assert_eq!(r.repl.engine.sessions.name(), Some(name));
        r.repl.engine.resume_from(&before).unwrap();
        assert_eq!(r.repl.engine.sessions.name(), Some(name), "Kael may quit before the next message");
    }
}

#[tokio::test]
async fn a_name_asked_for_after_a_compaction_is_not_for_the_chat_before_it() {
    let (mut r, mut app) = session("names-compacted", NAMES_IT).await;
    let before = r.repl.engine.session_path().unwrap().to_path_buf();
    r.repl.engine.continue_session();
    run(&mut r, "another topic").await;
    run(&mut r, "/rename topic two").await;
    let mut names = Names::default();
    names.rename(&r.repl);
    r.repl.engine.resume_from(&before).unwrap();
    names.given(&r.repl);
    let ended = names.ended().await;
    names.take(ended);
    r.out.clear();
    names.settle(&mut app, &mut r.repl);
    assert_eq!(r.repl.engine.sessions.name(), Some("my work"));
    assert!(r.out.text().contains("the chat you left is now called \u{201c}Parser fix\u{201d} (it was \u{201c}topic two\u{201d})"), "{}", r.out.text());
}

#[tokio::test]
async fn local_only_stops_the_asking_and_says_so_for_each_chat_that_waits() {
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
    let o = r.out.text();
    assert!(o.lines().count() == 1 && o.contains("The chat you left keeps its name") && o.contains("local-only"), "{o}");
}

#[tokio::test]
async fn local_only_set_between_turns_stops_the_asking() {
    let (mut r, mut app) = session("names-private-idle", NAMES_IT).await;
    let mut beside = Beside::default();
    beside.names.rename(&r.repl);
    run(&mut r, "/privacy local-only on").await;
    beside.take_names(&mut app, &mut r.repl);
    assert!(beside.names.asking.is_empty() && r.out.text().contains("The name stays \u{201c}my work\u{201d}"), "{}", r.out.text());
}

#[tokio::test]
async fn local_only_set_during_a_turn_stops_the_asking() {
    let (mut r, mut app) = session("names-private-turn", &NAMES_IT.replace("printf 'FIN:Parser", "sleep 5; printf 'FIN:Parser")).await;
    let mut beside = Beside::default();
    beside.open(&mut r.repl, false);
    beside.run(parse("/rename"));
    beside.run(parse("/privacy local-only on"));
    take_ended(&mut beside, &mut app, 1).await;
    let o = r.out.text();
    assert!(o.contains("The name stays \u{201c}my work\u{201d}") && !o.contains("Parser fix"), "{o}");
    assert!(beside.names.asking.is_empty());
}

#[tokio::test]
async fn a_name_typed_during_a_turn_wins_also_when_it_is_the_one_they_had() {
    let (mut r, mut app) = session("names-given-turn", NAMES_IT).await;
    let mut beside = Beside::default();
    beside.open(&mut r.repl, false);
    beside.run(parse("/rename"));
    beside.run(parse("/rename my work"));
    take_ended(&mut beside, &mut app, 2).await;
    assert!(!r.out.text().contains("Parser fix"), "{}", r.out.text());
}

/// The screen as the loop has it, with nothing written to the terminal.
fn screen(app: &mut App) -> Screen<std::io::Stdout> {
    app.fullscreen = true;
    Screen::new(std::io::stdout(), false)
}

#[tokio::test]
async fn a_name_typed_between_turns_wins_also_when_it_is_the_one_they_had() {
    let (r, mut app) = session("names-given-idle", NAMES_IT).await;
    let (_, stops) = tokio::sync::mpsc::unbounded_channel();
    let (mut beside, mut screen) = (Beside::default(), screen(&mut app));
    beside.names.rename(&r.repl);
    let mut idle = Some((r.repl, Stops(stops)));
    let line = start(&mut idle, &mut beside, "/rename my work", false, Style::off(), &mut screen, &mut app).unwrap();
    let (mut repl, _, _) = line.await.unwrap();
    take_ended(&mut beside, &mut app, 1).await;
    assert!(beside.close(&mut repl));
    beside.take_names(&mut app, &mut repl);
    assert_eq!(repl.engine.sessions.name(), Some("my work"));
}

#[tokio::test]
async fn a_rename_typed_after_a_command_that_leaves_the_chat_waits_for_the_next_one() {
    let (mut r, mut app) = session("names-next", NAMES_IT).await;
    let console = r.repl.console.clone();
    let (stop, stops) = tokio::sync::mpsc::unbounded_channel();
    let mut screen = screen(&mut app);
    let mut now = |app: &mut App, beside: &mut Beside, line: &str| {
        carry_out(vec![Action::RunNow(line.into())], app, &mut screen, &mut None, &stop, &mut None, beside, Style::off(), &console, None);
    };
    let mut beside = Beside::default();
    beside.open(&mut r.repl, false);
    now(&mut app, &mut beside, "/rename for this one");
    assert!(app.after_stop.is_empty(), "nothing leaves the chat");
    take_ended(&mut beside, &mut app, 1).await;
    app.after_stop.extend(["/undo".into(), "/new".into()]);
    for line in ["/rename", "/rename next", "/status"] {
        now(&mut app, &mut beside, line);
    }
    assert_eq!(app.after_stop, ["/undo", "/new", "/rename", "/rename next"]);
    app.after_stop.clear();
    take_ended(&mut beside, &mut app, 1).await;
    assert!(beside.close(&mut r.repl));
    let mut idle = Some((r.repl, Stops(stops)));
    let line = start(&mut idle, &mut beside, "/new", false, Style::off(), &mut Screen::new(std::io::stdout(), false), &mut app).unwrap();
    now(&mut app, &mut beside, "/rename");
    assert_eq!(app.after_stop, ["/rename"]);
    drop(line.await);
}

#[tokio::test]
async fn quitting_tells_whether_a_name_was_still_wanted() {
    let (r, _) = session("names-quit", NAMES_IT).await;
    let mut names = Names::default();
    assert!(!names.end().await);
    names.rename(&r.repl);
    assert!(names.end().await && names.tasks.is_empty());
    let mut names = Names::default();
    asked(&mut names, &r.repl).await;
    assert!(names.end().await, "it came, and nobody has taken it");
    names.given(&r.repl);
    assert!(!names.end().await, "they gave their own");
}
