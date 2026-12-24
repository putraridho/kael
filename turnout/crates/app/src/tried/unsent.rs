//! Messages not sent yet, when things go wrong: each comes back once, in its own chat, or the
//! person is told.

use std::path::{Path, PathBuf};

use gpui::Result;
use turnout_core::application::{Command, Steer, Update};
use turnout_core::domain::session::Mode;
use turnout_core::domain::transcript::{TurnEnd, TurnEvent};
use turnout_core::infrastructure::engine::now_ms;

use super::{chat, turns, Tried};
use crate::draft_file::DraftFile;
use crate::drafts::{Draft, Slot};

fn at(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("turnout-unsent-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    dir.join("drafts.json")
}

fn done(file: &Path) {
    let _ = file.parent().map(std::fs::remove_dir_all);
}

fn ready(w: &Tried, n: usize) {
    w.says(n, Update::Ready { came: Vec::new(), context: None });
}

fn ends(w: &Tried, n: usize) {
    w.says(n, Update::Turn(TurnEvent::Ended(TurnEnd::Done)));
}

fn to(w: &Tried, file: &Path) -> Result<()> {
    w.look(|w, _, _| w.draft_file = DraftFile::new(Some(file.into())))
}

/// The window opens again: what the last one left is taken over.
fn back(w: &Tried, file: &Path) -> Result<()> {
    w.look(|w, _, cx| {
        w.draft_file = DraftFile::new(Some(file.into()));
        w.bring_back_drafts(cx);
    })?;
    w.settle();
    Ok(())
}

fn closes(w: &Tried) -> Result<()> {
    w.look(|w, _, cx| drop(w.stop_all(cx)))
}

fn says(w: &Tried) -> Result<String> {
    Ok(w.look(|w, _, _| w.notice.clone())?.unwrap_or_default())
}

fn asked(w: &Tried) -> Result<bool> {
    w.look(|w, _, _| w.closing.is_some())
}

/// No file can be written beside `file` any more, as on a full disk.
fn full(file: &Path) -> Result<()> {
    Ok(std::fs::create_dir_all(file.with_extension("new"))?)
}

fn one() -> super::Chat {
    chat("One", "/w/repo", 5, turns(1, "first"))
}

fn mode(w: &Tried) -> Result<Mode> {
    w.look(|w, _, _| w.session.mode)
}

#[test]
fn a_message_queued_in_a_chats_first_turn_is_back_in_that_chat() -> Result<()> {
    let file = at("begun");
    let w = Tried::with(Vec::new())?;
    to(&w, &file)?;
    for (first, then) in [("build the parser", "then test it"), ("clean the tables", "drop the old one")] {
        ready(&w, w.newest_engine());
        w.types(first);
        w.keys("enter")?;
        w.types(then);
        w.keys("enter")?;
        w.look(|w, _, cx| w.open("/w/repo".into(), None, cx))?;
        w.settle();
    }
    closes(&w)?;
    // The engines save both chats as they stop, with the names of attached files under the prompt.
    let saved = |title: &str| {
        let mut chat = chat(title, "/w/repo", 0, turns(1, "x"));
        for turn in &mut chat.turns {
            (turn.prompt, turn.asked_ms) = (format!("{title}\n\nAttached files:\n- /a.pdf"), now_ms());
        }
        chat
    };
    let w = Tried::with(vec![saved("build the parser"), saved("clean the tables")])?;
    back(&w, &file)?;
    assert_eq!(w.typed()?, "");
    w.click(w.row("build the parser")?);
    assert_eq!(w.typed()?, "then test it");
    w.click(w.row("clean the tables")?);
    assert_eq!(w.typed()?, "drop the old one");
    done(&file);
    Ok(())
}

#[test]
fn a_queued_message_that_was_sent_is_off_the_file() -> Result<()> {
    let file = at("queued");
    let w = Tried::with(vec![one()])?;
    to(&w, &file)?;
    w.click(w.row("One")?);
    let n = w.newest_engine();
    ready(&w, n);
    w.types("go");
    w.keys("enter")?;
    w.types("push to main");
    w.keys("enter")?;
    w.pass(1200);
    assert!(std::fs::read_to_string(&file)?.contains("push to main"));
    ends(&w, n);
    let told = w.engines.borrow()[n].told.iter().filter(|c| matches!(c, Command::Send { .. })).count();
    assert_eq!((told, file.exists()), (2, false), "a crash now would bring it back");
    done(&file);
    Ok(())
}

#[test]
fn a_message_sent_with_a_full_disk_doesnt_come_back() -> Result<()> {
    let file = at("full");
    let w = Tried::with(vec![one()])?;
    to(&w, &file)?;
    w.click(w.row("One")?);
    let n = w.newest_engine();
    ready(&w, n);
    w.types("deploy it");
    w.pass(1200);
    full(&file)?;
    w.keys("enter")?;
    ends(&w, n);
    closes(&w)?;
    let w = Tried::with(vec![one()])?;
    back(&w, &file)?;
    w.click(w.row("One")?);
    assert_eq!(w.typed()?, "");
    done(&file);
    Ok(())
}

#[test]
fn it_is_said_once_that_messages_cant_be_saved() -> Result<()> {
    let file = at("said");
    let w = Tried::with(Vec::new())?;
    to(&w, &file)?;
    full(&file)?;
    w.look(|w, _, _| w.notice = Some("something else".into()))?;
    w.types("a long message");
    w.pass(2500);
    assert_eq!(says(&w)?, "something else");
    w.look(|w, _, _| w.notice = None)?;
    w.pass(1200);
    assert!(says(&w)?.starts_with("Messages you haven't sent can't be saved now"), "{}", says(&w)?);
    w.look(|w, _, _| w.notice = None)?;
    w.pass(2500);
    assert_eq!(says(&w)?, "");
    std::fs::remove_dir(file.with_extension("new"))?;
    w.pass(1200);
    assert!(std::fs::read_to_string(&file)?.contains("a long message"));
    done(&file);
    Ok(())
}

#[test]
fn a_file_that_cant_be_made_out_is_said_and_doesnt_stop_saving() -> Result<()> {
    let file = at("bad");
    std::fs::create_dir_all(file.with_file_name(""))?;
    std::fs::write(&file, b"{\"windows\": [\xff\xfe]}")?;
    let w = Tried::with(Vec::new())?;
    back(&w, &file)?;
    assert!(says(&w)?.contains("drafts.broken-"), "{}", says(&w)?);
    w.types("hi");
    w.keys("ctrl-q")?;
    assert!(!asked(&w)?);
    assert!(std::fs::read_to_string(&file)?.contains("\"hi\""));
    done(&file);
    Ok(())
}

#[test]
fn a_picture_that_is_gone_is_said_and_the_words_are_back() -> Result<()> {
    let file = at("picture");
    let w = Tried::with(Vec::new())?;
    to(&w, &file)?;
    w.look(|w, _, _| w.attachments = vec!["/not/there/pasted-1.png".into()])?;
    w.types("what is wrong here");
    closes(&w)?;
    let w = Tried::with(Vec::new())?;
    back(&w, &file)?;
    assert_eq!(w.typed()?, "what is wrong here");
    assert!(says(&w)?.ends_with("gone from this computer: pasted-1.png."), "{}", says(&w)?);
    done(&file);
    Ok(())
}

#[test]
fn what_was_typed_in_a_chat_that_was_deleted_goes_from_the_file() -> Result<()> {
    let file = at("deleted");
    let w = Tried::with(vec![one()])?;
    to(&w, &file)?;
    let draft = |text: &str| Draft { text: text.into(), ..Draft::default() };
    w.look(|w, _, _| {
        w.drafts.keep(Slot::Saved("gone".into()), draft("my secret"));
        w.drafts.keep(Slot::Saved("One".into()), draft("kept"));
    })?;
    closes(&w)?;
    let w = Tried::with(vec![one()])?;
    back(&w, &file)?;
    w.pass(1200);
    let left = std::fs::read_to_string(&file)?;
    assert!(left.contains("kept") && !left.contains("my secret"), "{left}");
    done(&file);
    Ok(())
}

#[test]
fn keys_that_go_over_text_pick_no_answer_to_closing() -> Result<()> {
    let w = Tried::with(Vec::new())?;
    ready(&w, w.newest_engine());
    w.types("go");
    w.keys("enter")?;
    w.types("one two");
    w.keys("ctrl-w ctrl-left enter")?;
    assert!(!w.screen.quits());
    Ok(())
}

fn saved_in(w: &Tried, title: &str, mode: Mode) {
    for c in w.saved.chats().iter_mut().filter(|c| c.row.title == title) {
        c.mode = Some(mode);
    }
}

#[test]
fn a_copy_of_a_chat_on_ask_is_on_ask_whatever_was_picked_elsewhere() -> Result<()> {
    let w = Tried::with(vec![one()])?;
    w.click(w.row("One")?);
    w.look(|w, _, cx| w.pick_mode(Mode::Ask, cx))?;
    saved_in(&w, "One", Mode::Auto);
    w.look(|w, _, cx| w.fork_here(cx))?;
    w.pass(200);
    assert!(w.on_screen()?.contains("fork"), "{}", w.on_screen()?);
    assert_eq!(mode(&w)?, Mode::Ask);
    Ok(())
}

#[test]
fn a_new_chat_put_on_plan_stays_on_plan_when_ask_is_picked_elsewhere() -> Result<()> {
    let w = Tried::with(Vec::new())?;
    let n = w.newest_engine();
    w.says(n, Update::Steer { steer: Steer { mode: Mode::Auto, ..Steer::default() }, keeps: 0 });
    w.look(|w, _, cx| w.pick_mode(Mode::Plan, cx))?;
    w.types("how would you port it");
    let keeps = w.engines.borrow()[n].told.iter().rev().find_map(|c| match c {
        Command::Keep { keeps, .. } => Some(*keeps),
        _ => None,
    });
    let steer = Steer { mode: Mode::Ask, ..Steer::default() };
    w.says(n, Update::Steer { steer, keeps: keeps.unwrap_or_default() });
    assert_eq!(mode(&w)?, Mode::Plan);
    Ok(())
}

#[test]
fn it_is_said_that_a_chats_choices_arent_saved() -> Result<()> {
    let file = at("choices").with_file_name("chats.json");
    std::fs::create_dir_all(file.with_extension("new"))?;
    let w = Tried::with(vec![one()])?;
    w.look(|w, _, _| w.chats.choices = crate::choices::Choices::new(Some(file.clone())))?;
    w.click(w.row("One")?);
    w.look(|w, _, cx| w.pick_mode(Mode::Plan, cx))?;
    w.pass(200);
    assert!(says(&w)?.starts_with("Couldn't save the choices for this chat"), "{}", says(&w)?);
    done(&file);
    Ok(())
}
