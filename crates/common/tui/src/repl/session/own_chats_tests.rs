//! Reading and going on with the providers' own chats, as the person sees it.

use std::path::PathBuf;

use super::*;
use crate::repl::session::tests::{rig, run, Rig, ANSWER};

const CHAT: &str = r#"{"type":"user","entrypoint":"cli","message":{"role":"user","content":"why is the build slow"}}
{"type":"assistant","message":{"content":[{"type":"text","text":"It links twice."}]}}
"#;

/// A REPL that saves, with one chat of Claude Code's own for its folder.
fn rig_with_a_chat(name: &str) -> (Rig, PathBuf) {
    let Rig { mut repl, out, err, dir } = rig(name, ANSWER);
    let home = dir.join("home");
    repl.engine = repl.engine.with_persistence(Some(dir.join("state")));
    repl.home = Some(home.to_string_lossy().into_owned());
    let chats = session_import::claude_project_dir(&Homes::of(&home, &env_file::lookup).claude, repl.engine.dir());
    std::fs::create_dir_all(&chats).unwrap();
    let file = chats.join("c-1.jsonl");
    std::fs::write(&file, CHAT).unwrap();
    (Rig { repl, out, err, dir }, file)
}

async fn said(r: &mut Rig, line: &str) -> String {
    r.out.clear();
    run(r, line).await;
    r.out.text()
}

#[tokio::test]
async fn resume_lists_a_chat_from_an_app_and_opening_it_only_shows_it() {
    let (mut r, file) = rig_with_a_chat("own-list");
    let listed = said(&mut r, "/resume").await;
    assert!(listed.contains("why is the build slow") && listed.contains("from Claude Code"), "{listed}");
    let read = said(&mut r, "/resume 1").await;
    assert!(read.contains("It links twice.") && read.contains("✓ reading a Claude Code chat 1 turn"), "{read}");
    assert!(read.contains("Nothing is copied yet."), "{read}");
    assert!(r.repl.engine.session_path().is_none());
    assert_eq!(std::fs::read_to_string(&file).unwrap(), CHAT);
    assert!(said(&mut r, "/resume").await.contains("Nothing to resume"), "the open chat is not offered again");
    assert!(said(&mut r, "/fork").await.contains("still its own app's"));
    assert!(said(&mut r, "/rename build time").await.contains("kept with your first message"));
}

#[tokio::test]
async fn a_message_makes_it_a_session_of_kaels_beside_the_chat() {
    let (mut r, file) = rig_with_a_chat("own-send");
    said(&mut r, "/resume slow").await;
    crate::repl::session::tests::judged_turn(&mut r, "make it link once").await;
    assert_eq!(r.repl.engine.sessions.turns(), 2);
    assert!(r.repl.engine.session_path().is_some());
    assert_eq!(std::fs::read_to_string(&file).unwrap(), CHAT);
    said(&mut r, "/new").await;
    let listed = said(&mut r, "/resume").await;
    assert!(listed.contains("2 turns") && listed.contains("from Claude Code"), "both are there: {listed}");
}

#[tokio::test]
async fn replay_shows_a_chat_from_an_app_without_opening_it() {
    let (mut r, _) = rig_with_a_chat("own-replay");
    let shown = said(&mut r, "/replay 1").await;
    assert!(shown.contains("why is the build slow") && shown.contains("It links twice."), "{shown}");
    assert_eq!(r.repl.engine.sessions.turns(), 0);
}

#[tokio::test]
async fn a_chat_that_can_not_be_read_leaves_the_open_one_as_it_is() {
    let (mut r, file) = rig_with_a_chat("own-unreadable");
    let chat = r.repl.own_chats(&[Source::ClaudeCode]).remove(0);
    std::fs::remove_file(file).unwrap();
    r.out.clear();
    r.repl.read_own_chat(&chat);
    let told = r.out.text();
    assert!(told.contains("That Claude Code chat can't be read") && told.contains("You are still in the same chat"), "{told}");
    assert_eq!(r.repl.engine.sessions.turns(), 0);
}

#[tokio::test]
async fn chats_from_apps_are_offered_also_when_kael_saves_none() {
    let (mut r, _) = rig_with_a_chat("own-unsaved");
    r.repl.engine = r.repl.engine.with_persistence(None);
    assert!(said(&mut r, "/resume").await.contains("from Claude Code"));
    assert!(said(&mut r, "/sessions import claude").await.contains("why is the build slow"));
}

#[tokio::test]
async fn a_narrowed_list_keeps_the_numbers_of_the_whole_one() {
    let (mut r, file) = rig_with_a_chat("own-numbers");
    for (name, secs) in [("c-2", 200), ("c-3", 300)] {
        let other = file.with_file_name(format!("{name}.jsonl"));
        std::fs::write(&other, CHAT.replace("why is the build slow", &format!("fix parser {name}"))).unwrap();
        std::fs::File::options().append(true).open(other).unwrap().set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs)).unwrap();
    }
    let listed = said(&mut r, "/resume parser").await;
    assert!(listed.contains("  2  fix parser c-3") && listed.contains("  3  fix parser c-2"), "{listed}");
    assert!(said(&mut r, "/resume 3").await.contains("fix parser c-2"));
}
