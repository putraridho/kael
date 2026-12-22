//! Finding a chat from the command menu, tried.

use gpui::{px, Result};
use turnout_core::application::Update;
use turnout_core::domain::asks::Approval;

use super::{chat, turns, Chat, Tried};

/// Four chats; the notes were said to be "striped" long ago, and an archived one is all stripes.
fn some() -> Vec<Chat> {
    let mut notes = turns(200, "an answer");
    notes[37].answer = "striped, as asked".into();
    let mut old = chat("Zebra crossing", "/w/kael", 900, turns(2, "striped"));
    old.archived = true;
    vec![
        chat("Fix the parser", "/w/repo", 5, turns(3, "done")),
        chat("Port the gateway", "/w/client/api", 20, turns(3, "done")),
        chat("Port the lexer", "/w/internal/api", 30, turns(3, "done")),
        chat("Draft the notes", "/w/kael", 400, notes),
        old,
    ]
}

/// The titles the menu shows.
fn finds(w: &Tried) -> Result<Vec<String>> {
    Ok(w.finds()?.ok_or_else(|| std::io::Error::other("the menu is shut"))?)
}

/// The turn at the top of the conversation.
fn top(w: &Tried) -> Result<usize> {
    w.look(|w, _, _| w.scroll.at_top().map_or(0, |(key, _)| key.turn))
}

#[test]
fn a_chat_is_found_by_what_was_said_and_opens_there() -> Result<()> {
    let w = Tried::with(some())?;
    w.keys("ctrl-k")?;
    w.types("striped");
    assert_eq!(finds(&w)?, Vec::<String>::new(), "no title has it");
    w.pass(300);
    assert_eq!(finds(&w)?, ["> Draft the notes"], "nor does an archived one come up");
    w.keys("enter")?;
    w.pass(300);
    assert_eq!((w.on_screen()?.as_str(), w.keyboard_on()?), ("Draft the notes", "message"));
    assert!((30..=37).contains(&top(&w)?), "{}", top(&w)?);
    assert_eq!((w.finds()?, w.typed()?.as_str()), (None, ""));
    // The open one isn't listed.
    w.keys("ctrl-k")?;
    w.types("striped");
    w.pass(300);
    assert_eq!(finds(&w)?, Vec::<String>::new());
    Ok(())
}

#[test]
fn enter_while_results_are_coming_waits_for_them_and_opens_no_other_chat() -> Result<()> {
    let w = Tried::with(some())?;
    let before = w.on_screen()?;
    // Found by "done", three chats show; the word typed next is only in the notes.
    w.keys("ctrl-k")?;
    w.types("done");
    w.pass(300);
    assert_eq!(finds(&w)?.len(), 3);
    w.keys("ctrl-a")?;
    w.types("striped");
    assert_eq!((finds(&w)?.len(), w.typed()?.as_str()), (3, "/striped"), "they stay meanwhile");
    w.keys("enter")?;
    assert_eq!(w.on_screen()?, before, "none of them opens");
    w.pass(300);
    assert_eq!(w.on_screen()?, "Draft the notes");

    // One picked that isn't found any more opens nothing in its place.
    w.keys("ctrl-k")?;
    w.types("done");
    w.pass(300);
    w.keys("ctrl-a")?;
    w.types("question 1");
    w.keys("down enter")?;
    w.keys("ctrl-a")?;
    w.types("nowhere");
    w.keys("enter")?;
    w.pass(300);
    assert_eq!((w.on_screen()?.as_str(), finds(&w)?.len()), ("Draft the notes", 0));
    w.keys("enter")?;
    assert_eq!(w.typed()?, "/nowhere", "and it is never sent");
    assert!(w.look(|w, _, _| !w.session.busy())?);
    Ok(())
}

#[test]
fn titles_come_first_and_a_name_opens_without_waiting() -> Result<()> {
    let w = Tried::with(some())?;
    w.keys("ctrl-k")?;
    w.types("port");
    assert_eq!(finds(&w)?, ["> Port the gateway", "Port the lexer"]);
    w.types(" internal");
    assert_eq!(finds(&w)?, ["> Port the lexer"], "by its folder's label too");
    w.keys("enter")?;
    assert_eq!(w.on_screen()?, "Port the lexer");
    // Words after a command that aren't for it are searched for.
    w.keys("ctrl-k")?;
    w.types("copy the parser");
    assert_eq!(w.look(|w, _, cx| w.commands(cx).map(|(found, _)| found.len()))?, Some(0));
    Ok(())
}

#[test]
fn it_opens_from_anywhere_and_gives_the_draft_back() -> Result<()> {
    let w = Tried::with(some())?;
    w.types("half a thought");
    w.keys("left left")?;
    for from in ["list", "rename", "picked", "settings", "box"] {
        match from {
            "list" => w.to_list()?,
            "rename" => {
                w.to_list()?;
                w.keys("down f2")?;
            }
            "picked" => {
                w.to_list()?;
                w.keys("space")?;
            }
            "settings" => w.keys("ctrl-,")?,
            _ => {}
        }
        w.keys("ctrl-k")?;
        assert_eq!((w.keyboard_on()?, w.typed()?.as_str()), ("message", "/"), "{from}");
        w.types("gate");
        assert_eq!(finds(&w)?, ["> Port the gateway"], "{from}");
        let picked = |w: &Tried| w.look(|w, _, _| w.panel.picked.len());
        let were = picked(&w)?;
        w.keys("escape")?;
        assert_eq!((w.finds()?, w.typed()?.as_str()), (None, "half a thought"), "{from}");
        assert_eq!(picked(&w)?, were, "{from}: nothing else is shut");
        w.keys("escape")?;
    }
    // With its caret, and what can be undone in it.
    w.types("!");
    assert_eq!(w.typed()?, "half a thoug!ht");
    w.keys("ctrl-k")?;
    w.types("gate");
    w.keys("enter")?;
    assert_eq!((w.on_screen()?.as_str(), w.typed()?.as_str()), ("Port the gateway", ""));
    w.look(|w, _, cx| w.new_chat("/w/repo".into(), cx))?;
    assert_eq!(w.typed()?, "half a thoug!ht", "it stayed with its chat");
    Ok(())
}

#[test]
fn an_empty_box_is_empty_again_after_a_search() -> Result<()> {
    let w = Tried::with(some())?;
    w.keys("ctrl-k")?;
    w.types("gate");
    w.keys("escape enter")?;
    assert_eq!(w.typed()?, "");
    w.keys("ctrl-z")?;
    assert_eq!(w.typed()?, "", "Undo doesn't bring the search into it");
    w.types("/");
    assert!(w.finds()?.is_some(), "a / opens the menu as before");
    Ok(())
}

#[test]
fn over_a_card_the_search_is_no_answer_to_it() -> Result<()> {
    let w = Tried::with(some())?;
    let engine = w.newest_engine();
    w.says(engine, Update::Ready { came: Vec::new(), context: None });
    w.types("go");
    w.keys("enter")?;
    w.says(engine, Update::Approval(Approval {
        id: 1,
        tool: "Bash".into(),
        summary: "ls".into(),
        ..Approval::default()
    }));
    let waits = |w: &Tried| w.look(|w, _, _| w.session.approval.is_some());
    w.types("not that");
    w.keys("ctrl-k")?;
    w.types("nowhere");
    w.pass(300);
    w.keys("enter ctrl-enter")?;
    assert!(waits(&w)?, "neither told nor allowed");
    w.keys("escape")?;
    assert_eq!((w.typed()?.as_str(), waits(&w)?), ("not that", true));
    w.keys("ctrl-k")?;
    w.types("gate");
    w.keys("enter")?;
    assert_eq!(w.on_screen()?, "Port the gateway");
    Ok(())
}

#[test]
fn a_slash_typed_by_hand_is_still_a_message_when_it_is_no_command() -> Result<()> {
    let w = Tried::with(some())?;
    w.says(w.newest_engine(), Update::Ready { came: Vec::new(), context: None });
    w.types("/striped");
    w.pass(300);
    assert_eq!(finds(&w)?, ["Draft the notes"], "found, not highlighted");
    w.keys("enter")?;
    assert!(w.look(|w, _, _| w.session.busy())?);
    Ok(())
}

#[test]
fn there_is_no_other_search() -> Result<()> {
    let w = Tried::with(some())?;
    let before = (w.lines()?, w.keyboard_on()?);
    w.keys("ctrl-f")?;
    assert_eq!((w.lines()?, w.keyboard_on()?), before);
    Ok(())
}

#[test]
fn rows_stay_where_they_are_while_more_are_found() -> Result<()> {
    let w = Tried::with(some())?;
    let list = |w: &Tried| w.look(|w, _, _| w.finding.scroll.bounds());
    w.keys("ctrl-k")?;
    let open = list(&w)?;
    assert!(open.size.height > px(200.0), "{open:?}");
    w.types("n");
    assert_eq!(list(&w)?, open);
    w.pass(300);
    assert_eq!(list(&w)?, open);
    Ok(())
}
