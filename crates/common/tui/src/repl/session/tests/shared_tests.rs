//! One chat open here and in another program: who waits, what comes in, and that it stays one.

use super::*;
use kael_session::domain::turn_record::TurnRecord;
use kael_session::infrastructure::session_file;
use kael_turn::infrastructure::{inflight, presence};
use std::path::PathBuf;

/// Another live program: a process of its own that does nothing.
struct Elsewhere(std::process::Child);

impl Elsewhere {
    fn start() -> Self {
        Self(std::process::Command::new("sleep").arg("60").spawn().unwrap())
    }

    /// Mark a turn of its in the chat this terminal holds; the marker's file.
    fn runs_a_turn(&self, r: &Rig) -> PathBuf {
        let marker = inflight::Marker {
            pid: self.0.id(),
            started_ms: r.repl.now(),
            session: r.repl.engine.session_path().unwrap().display().to_string(),
            surface: inflight::DESKTOP.into(),
            ..Default::default()
        };
        let file = state(r).join(format!("inflight-{}-1.json", marker.pid));
        std::fs::write(&file, serde_json::to_string(&marker).unwrap()).unwrap();
        file
    }
}

impl Drop for Elsewhere {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn state(r: &Rig) -> PathBuf {
    r.repl.state_dir().unwrap().to_path_buf()
}

/// A terminal with one turn saved, so it holds a chat.
async fn holding(name: &str) -> Rig {
    let mut r = rig(name, ANSWER);
    let state = kael_testkit::scratch_dir::scratch_dir("repl-state", name);
    r.repl.engine.set_state_dir(Some(state.clone()));
    r.repl = r.repl.with_state_dir(Some(state));
    send(&mut r, "first from here").await;
    assert_eq!(prompts(&r), ["first from here"], "{}", r.err.text());
    r.out.clear();
    r.err.clear();
    r
}

fn prompts(r: &Rig) -> Vec<String> {
    r.repl.engine.sessions.log().iter().map(|t| t.prompt.clone()).collect()
}

/// Another program saves the turn `prompt` into the chat this terminal holds.
fn add_elsewhere(state: &std::path::Path, key: &std::path::Path, prompt: &str) {
    let mut saved = session_file::load_moved(key).unwrap();
    saved.sessions.record(TurnRecord {
        prompt: prompt.into(),
        provider: ProviderId::Codex,
        model: "gpt-6-sol".into(),
        reply: "done there".into(),
        tools: vec![],
        ok: true,
        shown: Default::default(),
    });
    session_file::save(state, key, &saved, session_file::revision(key)).unwrap();
}

/// The prompts of every chat saved in the folder.
fn saved(r: &Rig) -> Vec<Vec<String>> {
    let keys = session_file::session_files(&state(r), &r.dir);
    keys.iter().map(|k| session_file::load_moved(k).unwrap().sessions.log().iter().map(|t| t.prompt.clone()).collect()).collect()
}

fn key(r: &Rig) -> PathBuf {
    r.repl.engine.session_path().unwrap().to_path_buf()
}

#[tokio::test]
async fn a_message_waits_for_the_turn_running_elsewhere_and_builds_on_it() {
    let mut r = holding("waits").await;
    let there = Elsewhere::start();
    let (marker, state, chat) = (there.runs_a_turn(&r), state(&r), key(&r));
    let ends = tokio::task::spawn_blocking(move || {
        std::thread::sleep(Duration::from_millis(400));
        add_elsewhere(&state, &chat, "second from there");
        std::fs::remove_file(marker).unwrap();
    });
    let started = Instant::now();
    send(&mut r, "third from here").await;
    ends.await.unwrap();
    assert!(started.elapsed() >= Duration::from_millis(400));
    assert!(r.err.text().contains("Turnout is running a turn in this chat."), "{}", r.err.text());
    let out = r.out.text();
    assert!(out.contains("1 turn came in from elsewhere") && out.contains("second from there"), "{out}");
    assert_eq!(saved(&r), [["first from here", "second from there", "third from here"]], "one chat, in order");
    assert_eq!(r.repl.log.turns().len(), 3, "what came in counts for /export and /cost");
}

#[tokio::test]
async fn a_message_kept_back_is_not_sent() {
    let mut r = holding("kept-back").await;
    let there = Elsewhere::start();
    there.runs_a_turn(&r);
    let mut int = Presses { pending: vec![Duration::from_millis(50)] };
    let mut io = Io { interrupt: &mut int, confirm: None };
    let flow = r.repl.handle(crate::command::parse("second from here"), &mut io).await;
    assert_eq!(flow, Flow::Continue);
    assert!(r.err.text().contains("Kept back."), "{}", r.err.text());
    assert_eq!(saved(&r), [["first from here"]]);
}

#[tokio::test]
async fn a_program_that_is_gone_holds_nobody_up() {
    let mut r = holding("gone").await;
    let there = Elsewhere::start();
    there.runs_a_turn(&r);
    drop(there);
    send(&mut r, "second from here").await;
    assert!(!r.err.text().contains("is running a turn"), "{}", r.err.text());
    assert_eq!(saved(&r), [["first from here", "second from here"]]);
}

#[tokio::test]
async fn closing_or_naming_a_chat_that_went_on_elsewhere_keeps_it_one() {
    let mut r = holding("one-chat").await;
    add_elsewhere(&state(&r), &key(&r), "second from there");
    run(&mut r, "/rename the parser").await;
    assert_eq!(saved(&r), [["first from here", "second from there"]], "naming it");
    assert_eq!(session_file::load_moved(&key(&r)).unwrap().sessions.name(), Some("the parser"));
    add_elsewhere(&state(&r), &key(&r), "third from there");
    r.repl.engine.save_between_turns().unwrap();
    assert_eq!(saved(&r), [["first from here", "second from there", "third from there"]], "closing it");
}

#[tokio::test]
async fn the_chat_a_terminal_holds_is_said_until_it_leaves() {
    let mut r = holding("said").await;
    let said = |r: &Rig| {
        let file = state(r).join(format!("open-{}.json", std::process::id()));
        std::fs::read_to_string(file).ok().map(|t| serde_json::from_str::<presence::Open>(&t).unwrap())
    };
    assert_eq!(said(&r), None);
    r.repl.announce();
    let open = said(&r).unwrap();
    assert_eq!((open.surface.as_str(), open.session), (inflight::TERMINAL, key(&r).display().to_string()));
    run(&mut r, "/new").await;
    r.repl.announce();
    assert_eq!(said(&r), None, "a new chat isn't saved yet");
    send(&mut r, "another").await;
    r.repl.announce();
    assert_eq!(said(&r).unwrap().session, key(&r).display().to_string());
    r.repl.leave();
    assert_eq!(said(&r), None);
}

#[tokio::test]
async fn a_mode_picked_elsewhere_for_this_chat_counts_from_the_next_message_unless_it_asks_less() {
    use kael_approval::domain::mode::Mode;
    let mut r = holding("mode-from-there").await;
    r.repl.engine.set_mode(Mode::Auto);
    let (state, chat) = (state(&r), key(&r));
    session_file::leave_in(&state, &chat, Mode::Ask).unwrap();
    send(&mut r, "second from here").await;
    assert_eq!(r.repl.engine.mode(), Mode::Ask);
    assert!(r.out.text().contains("now in ask mode, picked for this conversation in another window"), "{}", r.out.text());
    session_file::leave_in(&state, &chat, Mode::Auto).unwrap();
    send(&mut r, "third from here").await;
    assert_eq!(r.repl.engine.mode(), Mode::Ask, "Full auto takes a pick here");
}
