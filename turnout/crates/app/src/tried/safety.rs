//! What a slip must not do: say yes to a card nobody sees, loosen what a message was written
//! under, or close Turnout over work and typed words.

use gpui::{Keystroke, Result};
use turnout_core::application::{Command, Steer, Update};
use turnout_core::domain::asks::Approval;
use turnout_core::domain::elsewhere::{Elsewhere, Place};
use turnout_core::domain::session::Mode;

use super::{chat, turns, Tried};
use crate::draft_file::DraftFile;
use crate::window::Centre;

fn one() -> Result<Tried> {
    let w = Tried::with(vec![
        chat("One", "/w/repo", 5, turns(1, "first")),
        chat("Two", "/w/repo", 6, turns(1, "second")),
    ])?;
    w.click(w.row("One")?);
    Ok(w)
}

/// Starts a turn in the chat on screen, which asks for an OK.
fn asks(w: &Tried, n: usize, id: u64) -> Result<()> {
    runs(w, n)?;
    w.says(n, Update::Approval(Approval {
        id,
        tool: "Bash".into(),
        summary: "cargo test".into(),
        ..Approval::default()
    }));
    // A card that just came up takes no answer.
    std::thread::sleep(std::time::Duration::from_millis(320));
    Ok(())
}

fn runs(w: &Tried, n: usize) -> Result<()> {
    w.says(n, Update::Ready { came: Vec::new(), context: None });
    w.types("go");
    w.keys("enter")
}

fn answered(w: &Tried, n: usize) -> usize {
    let engines = w.engines.borrow();
    let told = engines.get(n).map(|e| e.told.iter()).into_iter().flatten();
    told.filter(|c| matches!(c, Command::Approve { .. })).count()
}

fn presses_yes(w: &Tried) -> Result<()> {
    w.keys("ctrl-enter")?;
    w.lets_go(Keystroke::parse("ctrl-enter")?);
    std::thread::sleep(std::time::Duration::from_millis(120));
    Ok(())
}

fn waiting(w: &Tried) -> Result<Vec<String>> {
    w.look(|w, _, _| w.waiting().into_iter().map(|(_, title)| title).collect())
}

#[test]
fn no_key_says_yes_to_a_card_that_isnt_on_screen_and_settings_leads_to_it() -> Result<()> {
    let w = one()?;
    let n = w.newest_engine();
    asks(&w, n, 1)?;
    for page in [Centre::Settings, Centre::Changes] {
        w.look(|w, _, cx| {
            w.centre = page;
            cx.notify();
        })?;
        w.settle();
        presses_yes(&w)?;
        assert_eq!(answered(&w, n), 0, "{page:?} hides the card");
        assert_eq!(w.look(|w, _, _| w.centre)?, page, "and stays");
    }
    w.look(|w, _, cx| {
        w.centre = Centre::Conversation;
        cx.notify();
    })?;
    w.settle();
    w.types("because");
    w.look(|w, _, cx| {
        if let Some(turn) = w.session.turns.last_mut() {
            turn.attachments = vec!["/a/b.png".into()];
        }
        w.preview = w.session.turns.last_number().map(|last| (last, 0));
        cx.notify();
    })?;
    w.settle();
    std::thread::sleep(std::time::Duration::from_millis(320));
    presses_yes(&w)?;
    w.keys("enter tab enter tab")?;
    assert_eq!((answered(&w, n), w.typed()?.as_str()), (0, "because"), "a picture is over it");
    assert!(w.look(|w, window, cx| w.preview_whole.contains_focused(window, cx))?, "Tab stays in it");
    w.keys("escape")?;
    w.keys("enter")?;
    assert_eq!(answered(&w, n), 0, "the card just came back");
    // Its turn went, as after Compact: nothing shows, and nothing holds the keys.
    w.look(|w, _, cx| {
        w.preview = Some((99, 0));
        cx.notify();
    })?;
    w.settle();
    assert_eq!(w.keyboard_on()?, "message");
    assert_eq!(waiting(&w)?, ["One"]);
    let id = w.look(|w, _, _| w.waiting()[0].0)?;
    w.keys("ctrl-,")?;
    w.look(|w, _, cx| w.show_waiting(id, cx))?;
    assert_eq!(w.look(|w, _, _| w.centre)?, Centre::Conversation);
    presses_yes(&w)?;
    assert_eq!(answered(&w, n), 0, "it just came up");
    std::thread::sleep(std::time::Duration::from_millis(320));
    presses_yes(&w)?;
    assert_eq!(answered(&w, n), 1);
    Ok(())
}

#[test]
fn settings_shows_the_way_to_a_chat_behind_that_waits() -> Result<()> {
    let w = one()?;
    let n = w.newest_engine();
    asks(&w, n, 1)?;
    w.click(w.row("Two")?);
    w.keys("ctrl-,")?;
    assert_eq!(waiting(&w)?, ["One"]);
    let id = w.look(|w, _, _| w.waiting()[0].0)?;
    w.look(|w, _, cx| w.show_waiting(id, cx))?;
    assert_eq!(w.on_screen()?, "One");
    Ok(())
}

fn elsewhere_keeps(w: &Tried, n: usize, mode: Mode) {
    let steer = Steer { mode, ..Steer::default() };
    w.says(n, Update::Steer { steer, keeps: 0 });
}

fn mode(w: &Tried) -> Result<Mode> {
    w.look(|w, _, _| w.session.mode)
}

#[test]
fn a_message_written_on_ask_isnt_put_on_full_auto_from_somewhere_else() -> Result<()> {
    let w = Tried::with(Vec::new())?;
    let n = w.newest_engine();
    elsewhere_keeps(&w, n, Mode::Ask);
    w.types("clean up");
    elsewhere_keeps(&w, n, Mode::Auto);
    assert_eq!(mode(&w)?, Mode::Ask);
    elsewhere_keeps(&w, n, Mode::Plan);
    assert_eq!(mode(&w)?, Mode::Plan, "one that asks as much counts");
    w.keys("enter")?;
    let engines = w.engines.borrow();
    let sent = engines[n].told.iter().find_map(|c| match c {
        Command::Send { steer, .. } => Some(steer.mode),
        _ => None,
    });
    assert_eq!(sent, Some(Mode::Plan));
    Ok(())
}

#[test]
fn an_empty_new_chat_still_follows_what_is_picked_elsewhere() -> Result<()> {
    let w = Tried::with(Vec::new())?;
    let n = w.newest_engine();
    elsewhere_keeps(&w, n, Mode::Ask);
    elsewhere_keeps(&w, n, Mode::Auto);
    assert_eq!(mode(&w)?, Mode::Auto);
    Ok(())
}

#[test]
fn a_message_put_away_on_ask_comes_back_on_ask() -> Result<()> {
    let w = Tried::with(vec![chat("One", "/w/repo", 5, turns(1, "first"))])?;
    let n = w.newest_engine();
    elsewhere_keeps(&w, n, Mode::Ask);
    w.types("clean up");
    w.click(w.row("One")?);
    elsewhere_keeps(&w, n, Mode::Auto);
    elsewhere_keeps(&w, w.newest_engine(), Mode::Auto);
    w.look(|w, _, cx| w.open("/w/repo".into(), None, cx))?;
    w.settle();
    assert_eq!((w.typed()?.as_str(), mode(&w)?), ("clean up", Mode::Ask));
    Ok(())
}

#[test]
fn a_stricter_mode_picked_in_another_window_is_taken_over_and_said() -> Result<()> {
    let w = one()?;
    let n = w.newest_engine();
    w.look(|w, _, _| {
        w.session.elsewhere = Elsewhere { open_in: Some(Place::Terminal), ..Elsewhere::default() };
    })?;
    w.says(n, Update::PickedElsewhere { mode: Mode::Ask, picks: 0 });
    assert_eq!(mode(&w)?, Mode::Ask);
    let said = w.look(|w, _, _| w.notice.clone())?.unwrap_or_default();
    assert_eq!(said, "This chat is on Ask now, as you picked in the terminal.");
    Ok(())
}

fn asked(w: &Tried) -> Result<bool> {
    w.look(|w, _, _| w.closing.is_some())
}

#[test]
fn closing_asks_while_the_ai_works_and_no_repeated_key_answers() -> Result<()> {
    let w = one()?;
    let n = w.newest_engine();
    runs(&w, n)?;
    for close in ["ctrl-w", "ctrl-q"] {
        w.keys(close)?;
        w.keys("ctrl-w ctrl-q ctrl-enter x")?;
        assert_eq!((asked(&w)?, w.screen.quits()), (true, false), "{close}");
        assert_eq!(w.typed()?, "", "nothing is typed behind it");
        w.keys("enter")?;
        assert_eq!((asked(&w)?, w.screen.quits()), (false, false), "Enter keeps working");
    }
    assert!(!w.screen.closes(), "its own button asks too");
    assert!(asked(&w)?);
    w.keys("escape")?;
    assert!(!asked(&w)? && w.look(|w, _, _| w.session.busy())?, "Esc stops nothing");
    w.keys("ctrl-q tab enter")?;
    assert!(w.screen.quits());
    Ok(())
}

#[test]
fn what_is_typed_or_held_while_closing_is_asked_reaches_no_message() -> Result<()> {
    let w = one()?;
    let n = w.newest_engine();
    runs(&w, n)?;
    w.types("half a");
    w.keys("ctrl-q")?;
    w.screen.typed("\u{4f60}");
    assert_eq!(w.typed()?, "half a", "an input method types past the keys");
    for _ in 0..4 {
        w.holds(Keystroke::parse("enter")?);
    }
    assert!(!asked(&w)?);
    assert_eq!(w.typed()?, "half a", "Enter held on the answer sends nothing");
    assert!(w.look(|w, _, _| w.session.queue.is_empty())?);
    Ok(())
}

#[test]
fn closing_asks_for_a_chat_that_works_behind_the_one_on_screen() -> Result<()> {
    let w = one()?;
    let n = w.newest_engine();
    runs(&w, n)?;
    w.click(w.row("Two")?);
    w.keys("ctrl-q")?;
    assert!(asked(&w)? && !w.screen.quits());
    Ok(())
}

#[test]
fn ctrl_w_asks_over_a_message_being_written_and_quits_an_idle_window() -> Result<()> {
    let folder = std::env::temp_dir().join(format!("turnout-ctrl-w-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    let w = one()?;
    let writes_to = |file: std::path::PathBuf| w.look(|w, _, _| w.draft_file = DraftFile::new(Some(file)));
    writes_to(folder.join("drafts.json"))?;
    w.types("half a");
    w.keys("ctrl-w")?;
    assert!(asked(&w)? && !w.screen.quits());
    w.keys("escape ctrl-q")?;
    assert!(w.screen.quits(), "Ctrl-Q means it, and the message is kept");
    // A folder in the file's place: it can't be written.
    std::fs::create_dir_all(folder.join("other.json"))?;
    writes_to(folder.join("other.json"))?;
    w.keys("ctrl-q")?;
    assert!(asked(&w)? && !w.screen.quits(), "it would be lost, and says so");
    let _ = std::fs::remove_dir_all(&folder);
    let w = one()?;
    w.keys("ctrl-w")?;
    assert!(w.screen.quits());
    Ok(())
}

#[test]
fn messages_not_sent_are_back_after_a_restart_with_the_queued_ones() -> Result<()> {
    let folder = std::env::temp_dir().join(format!("turnout-unsent-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    let file = folder.join("drafts.json");
    let w = one()?;
    w.look(|w, _, _| w.draft_file = DraftFile::new(Some(file.clone())))?;
    w.look(|w, _, _| w.session.set_mode(Mode::Ask))?;
    runs(&w, w.newest_engine())?;
    w.types("then this");
    w.keys("enter")?;
    w.types("and that");
    w.look(|w, _, cx| w.open("/w/repo".into(), None, cx))?;
    w.settle();
    w.look(|w, _, _| w.session.set_mode(Mode::Ask))?;
    w.types("a new one");
    w.look(|w, _, cx| drop(w.stop_all(cx)))?;
    w.click(w.row("One")?);
    assert!(w.look(|w, _, _| w.session.queue.is_empty())?, "none starts as its turn ends");

    let w = Tried::with(vec![chat("One", "/w/repo", 5, turns(1, "first"))])?;
    w.look(|w, _, cx| {
        w.draft_file = DraftFile::new(Some(file.clone()));
        w.bring_back_drafts(cx);
    })?;
    w.settle();
    assert_eq!((w.typed()?.as_str(), mode(&w)?), ("a new one", Mode::Ask));
    elsewhere_keeps(&w, w.newest_engine(), Mode::Auto);
    assert_eq!(mode(&w)?, Mode::Ask, "the last pick doesn't loosen it");
    // The terminal put the chat in Full auto meanwhile.
    w.saved.chats()[0].mode = Some(Mode::Auto);
    w.click(w.row("One")?);
    assert_eq!((w.typed()?.as_str(), mode(&w)?), ("then this\n\nand that", Mode::Ask));
    w.look(|w, _, cx| w.composer.update(cx, |c, cx| c.set_text("sent now", cx)))?;
    w.pass(1200);
    let on_file = || std::fs::read_to_string(&file).unwrap_or_default();
    assert!(on_file().contains("sent now"));
    w.keys("enter")?;
    w.settle();
    assert!(!on_file().contains("sent now"), "a crash right after sending brings nothing back");
    // Sent or cleared, it is gone from the file within a second.
    w.look(|w, _, cx| w.composer.update(cx, |c, cx| c.set_text("", cx)))?;
    w.pass(1200);
    let left = std::fs::read_to_string(&file).unwrap_or_default();
    assert!(!left.contains("then this") && left.contains("a new one"), "{left}");
    let _ = std::fs::remove_dir_all(&folder);
    Ok(())
}
