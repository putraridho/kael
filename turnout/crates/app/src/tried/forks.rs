//! Going on in a copy of a chat, tried: from the commands and from under an answer, with a turn
//! running in the chat it is made from, and with what can't be copied.

use gpui::Result;
use turnout_core::application::{Command, Update};
use turnout_core::domain::session::{Effort, Mode};
use turnout_core::domain::transcript::{Turn, TurnEnd, TurnEvent, Ran};

use super::commands::{run, types_a_message};
use super::{chat, turns, Tried};

fn one() -> Vec<super::Chat> {
    vec![chat("Port it", "/w/repo", 5, turns(3, "done"))]
}

/// The messages of the chat on screen.
fn asked(w: &Tried) -> Result<Vec<String>> {
    w.look(|w, _, _| w.session.turns.iter().map(|t| t.prompt.clone()).collect())
}

fn notice(w: &Tried) -> Result<String> {
    w.look(|w, _, _| w.notice.clone().unwrap_or_default())
}

#[test]
fn the_command_opens_a_copy_with_the_choices_of_the_chat_and_leaves_the_chat() -> Result<()> {
    let w = Tried::with(one())?;
    w.click(w.row("Port it")?);
    w.look(|w, _, cx| {
        w.pick_mode(Mode::Plan, cx);
        w.session.effort = Effort::High;
        w.keep_steer(turnout_core::application::SteerPart::Effort, cx);
    })?;
    w.types("half a thought");
    run(&w, "fork this chat")?;
    w.pass(200);
    assert_eq!((w.on_screen()?.as_str(), asked(&w)?.len()), ("Port it (fork)", 3));
    let said = notice(&w)?;
    assert!(said.contains("in a copy of \u{201c}Port it\u{201d}.") && said.contains("files stay as they are"), "{said}");
    let chosen = w.look(|w, _, _| (w.session.mode, w.session.effort))?;
    assert_eq!(chosen, (Mode::Plan, Effort::High));
    let opened = |c: &Command| matches!(c, Command::Open { resume: Some(key), .. } if key == "Port it (fork)");
    assert!(w.engines.borrow()[w.newest_engine()].told.iter().any(opened));
    w.look(|w, _, cx| w.composer.update(cx, |b, cx| b.swap_draft("", cx)))?;
    types_a_message(&w, "in the copy")?;

    w.click(w.row("Port it")?);
    assert_eq!((w.on_screen()?.as_str(), asked(&w)?.len()), ("Port it", 3));
    assert_eq!((w.typed()?.as_str(), notice(&w)?.as_str()), ("half a thought", ""));
    Ok(())
}

#[test]
fn from_under_an_answer_the_copy_ends_with_it() -> Result<()> {
    let w = Tried::with(one())?;
    w.click(w.row("Port it")?);
    w.look(|w, _, cx| w.fork_at(1, cx))?;
    w.pass(200);
    assert_eq!(asked(&w)?, ["question 0", "question 1"]);
    assert!(notice(&w)?.contains("up to that answer"), "{}", notice(&w)?);
    Ok(())
}

#[test]
fn a_running_turn_goes_on_in_its_chat_and_is_no_part_of_the_copy() -> Result<()> {
    let w = Tried::with(one())?;
    w.click(w.row("Port it")?);
    let engine = w.newest_engine();
    w.says(engine, Update::Ready { came: Vec::new(), context: None });
    w.types("go on");
    w.keys("enter")?;
    assert!(w.look(|w, _, _| w.session.busy())?);
    // The store may have saved something of it.
    w.saved.chats()[0].turns = w.look(|w, _, _| w.session.turns.iter().cloned().collect())?;
    run(&w, "fork this chat")?;
    w.pass(200);
    assert_eq!((asked(&w)?.len(), w.look(|w, _, _| w.session.busy())?), (3, false));
    w.says(engine, Update::Turn(TurnEvent::Text("and done".into())));
    w.says(engine, Update::Turn(TurnEvent::Ended(TurnEnd::Done)));
    assert_eq!(asked(&w)?.len(), 3, "what the other chat says lands there");
    w.click(w.row("Port it")?);
    assert_eq!(asked(&w)?.len(), 4);
    Ok(())
}

#[test]
fn a_command_run_since_is_no_turn_and_the_copy_says_what_it_lacks() -> Result<()> {
    let mut with = turns(3, "done");
    with[2].prompt = "!ls".into();
    let w = Tried::with(vec![chat("Port it", "/w/repo", 5, with)])?;
    w.click(w.row("Port it")?);
    for at in [None, Some(1)] {
        w.click(w.row("Port it")?);
        w.look(|w, _, cx| match at {
            Some(at) => w.fork_at(at, cx),
            None => w.fork_here(cx),
        })?;
        w.pass(200);
        let said = notice(&w)?;
        assert!(said.contains("What your !commands printed") && !said.contains("up to that"), "{said}");
        w.saved.chats().pop();
    }
    Ok(())
}

#[test]
fn a_copy_asked_for_in_a_chat_the_person_left_waits_in_the_list() -> Result<()> {
    let w = Tried::with(vec![one().remove(0), chat("Other", "/w/repo", 9, turns(1, "done"))])?;
    for gone in [false, true] {
        w.click(w.row("Port it")?);
        if gone {
            w.saved.chats().retain(|c| c.row.key != "Port it");
        }
        w.look(|w, _, cx| {
            w.fork_here(cx);
            w.open("/w/repo".into(), Some("Other".into()), cx);
        })?;
        w.pass(200);
        assert_eq!((w.on_screen()?.as_str(), notice(&w)?.as_str()), ("Other", ""));
        w.look(|w, _, cx| w.open("/w/repo".into(), Some("Port it".into()), cx))?;
        w.settle();
        let said = if gone { "Couldn\u{2019}t fork the chat: no saved session has that key." } else { "The copy of this chat is in the list." };
        assert_eq!(notice(&w)?, said);
    }
    Ok(())
}

#[test]
fn pressing_twice_makes_one_copy() -> Result<()> {
    let w = Tried::with(one())?;
    w.click(w.row("Port it")?);
    w.look(|w, _, cx| {
        w.fork_here(cx);
        w.fork_here(cx);
    })?;
    w.pass(200);
    assert_eq!(w.saved.chats().len(), 2);
    Ok(())
}

#[test]
fn what_cannot_be_copied_is_not_offered_or_says_why() -> Result<()> {
    let w = Tried::with(one())?;
    assert!(!w.look(|w, _, _| w.can_fork_at(0))?, "a new chat");
    w.look(|w, window, cx| {
        w.run_command(turnout_core::domain::palette::Action::Fork, turnout_core::domain::palette::Arg::None, window, cx);
    })?;
    assert_eq!(notice(&w)?, "You can fork a chat after its first turn.");

    w.click(w.row("Port it")?);
    let can = |at: usize| w.look(|w, _, _| w.can_fork_at(at));
    assert_eq!([can(0)?, can(1)?, can(2)?, can(3)?], [true, true, true, false]);
    let last = |change: fn(&mut Turn)| w.look(|w, _, _| w.session.turns.last_mut().map(change));
    last(|t| t.asked_ms = 0)?;
    assert_eq!([can(0)?, can(1)?, can(2)?], [true, false, true], "when the next was asked isn't known");
    last(|t| t.ran = Some(Ran::Compact(None)))?;
    assert!(!can(2)?, "a summary is no turn of the chat");

    w.saved.chats().clear();
    w.look(|w, _, cx| w.fork_here(cx))?;
    w.pass(200);
    assert_eq!((w.on_screen()?.as_str(), notice(&w)?.as_str()), ("Port it", "Couldn\u{2019}t fork the chat: no saved session has that key."));
    Ok(())
}
