//! Cmd-K, tried, and the menu a "/" opens over the message box.

use gpui::{point, px, Point, Result};
use turnout_core::application::{Command, Update};
use turnout_core::domain::asks::Approval;
use turnout_core::domain::session::NEW_CHAT;

use super::{chat, turns, Chat, Tried};
use crate::window::Centre;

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

/// The rows it shows.
fn finds(w: &Tried) -> Result<Vec<String>> {
    Ok(w.finds()?.ok_or_else(|| std::io::Error::other("it is shut"))?)
}

/// Opens it and types `text`, and lets the store answer.
fn search(w: &Tried, text: &str) -> Result<Vec<String>> {
    w.keys("ctrl-k")?;
    w.types(text);
    w.pass(300);
    finds(w)
}

/// The commands the menu over the message box shows, the highlighted one after "> "; none when
/// it is shut.
fn slash(w: &Tried) -> Result<Option<Vec<&'static str>>> {
    w.look(|w, _, cx| w.commands(cx).map(|asked| asked.entries.iter().map(|e| e.slug).collect()))
}

/// The turn at the top of the conversation.
fn top(w: &Tried) -> Result<usize> {
    w.look(|w, _, _| w.scroll.at_top().map_or(0, |(key, _)| key.turn))
}

/// A place beside it.
fn beside() -> Point<gpui::Pixels> {
    point(px(60.0), px(700.0))
}

/// A card that asks whether a command may run comes up in the chat on screen.
fn card(w: &Tried, engine: usize, id: u64) {
    w.says(engine, Update::Approval(Approval {
        id,
        tool: "Bash".into(),
        summary: "ls".into(),
        ..Approval::default()
    }));
}

fn asks(w: &Tried) -> Result<Option<u64>> {
    w.look(|w, _, _| w.session.approval.as_ref().map(|a| a.id))
}

#[test]
fn it_opens_on_the_chats_and_enter_goes_to_the_newest() -> Result<()> {
    let w = Tried::with(some())?;
    w.keys("ctrl-k")?;
    assert_eq!(w.keyboard_on()?, "search");
    let rows = finds(&w)?;
    assert_eq!(rows[..4], ["> Fix the parser", "Port the gateway", "Port the lexer", "Draft the notes"]);
    assert_eq!(rows[4..6], ["/new", "/folder"]);
    w.keys("down down up enter")?;
    assert_eq!((w.on_screen()?.as_str(), w.keyboard_on()?), ("Port the gateway", "message"));
    assert_eq!((w.finds()?, w.typed()?.as_str()), (None, ""));
    // The one on screen isn't among them now.
    w.keys("ctrl-k")?;
    assert_eq!(finds(&w)?[..3], ["> Fix the parser", "Port the lexer", "Draft the notes"]);
    Ok(())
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
    Ok(())
}

#[test]
fn enter_before_the_finds_are_in_waits_and_opens_no_other_chat() -> Result<()> {
    let w = Tried::with(some())?;
    // Found by "done", three chats show; the word typed next is only in the notes.
    assert_eq!(search(&w, "done")?.len(), 3);
    w.keys("ctrl-a")?;
    w.types("striped");
    assert_eq!(finds(&w)?, Vec::<String>::new(), "none of them holds it");
    w.keys("enter")?;
    assert_eq!(w.on_screen()?, NEW_CHAT);
    w.pass(300);
    assert_eq!((w.on_screen()?.as_str(), w.finds()?), ("Draft the notes", None));

    // With nothing found it opens nothing, and says nothing to the AI.
    assert_eq!(search(&w, "nowhere")?, Vec::<String>::new());
    w.keys("enter enter")?;
    w.pass(300);
    assert_eq!((w.on_screen()?.as_str(), w.typed()?.as_str()), ("Draft the notes", ""));
    assert!(w.look(|w, _, _| !w.session.busy())?);
    Ok(())
}

#[test]
fn the_pick_stays_when_late_finds_come_in() -> Result<()> {
    let mut chats = some();
    chats[0].turns[0].answer = "port it".into();
    let w = Tried::with(chats)?;
    w.keys("ctrl-k")?;
    w.types("port");
    w.keys("down")?;
    assert_eq!(finds(&w)?, ["Port the gateway", "> Port the lexer"]);
    w.pass(300);
    // Newer than both, and under them all the same.
    assert_eq!(finds(&w)?, ["Port the gateway", "> Port the lexer", "Fix the parser"]);
    w.types(" internal");
    assert_eq!(finds(&w)?, ["> Port the lexer"], "by its folder's label too");
    w.keys("enter")?;
    assert_eq!(w.on_screen()?, "Port the lexer");
    Ok(())
}

#[test]
fn a_chat_that_goes_meanwhile_is_not_opened() -> Result<()> {
    let w = Tried::with(some())?;
    w.keys("ctrl-k")?;
    w.types("port");
    w.saved.chats().retain(|c| c.row.title != "Port the gateway");
    w.look(|w, _, cx| w.reload_saved(cx))?;
    w.pass(300);
    assert_eq!(finds(&w)?, ["> Port the lexer"]);
    Ok(())
}

#[test]
fn shut_again_all_is_as_it_was() -> Result<()> {
    let w = Tried::with(some())?;
    w.types("half a thought");
    w.keys("left left")?;
    let button = |w: &Tried| -> Result<()> {
        w.keys("tab")?;
        Ok(())
    };
    for from in ["message", "list", "rename", "title", "picked", "button", "settings", "changes", "archived"] {
        match from {
            "list" => w.to_list()?,
            "rename" => {
                w.to_list()?;
                w.keys("down f2")?;
                w.types("Another na");
            }
            "title" => w.look(|w, window, cx| w.start_rename(window, cx))?,
            "picked" => {
                w.to_list()?;
                w.keys("space")?;
            }
            "button" => button(&w)?,
            "settings" => w.keys("ctrl-,")?,
            "changes" => w.look(|w, _, cx| w.show_changes(cx))?,
            "archived" => {
                w.look(|w, _, cx| w.show_archived(cx))?;
                w.to_list()?;
            }
            _ => {}
        }
        w.settle();
        let now = |w: &Tried| {
            w.look(|w, window, cx| {
                let renamed = w.panel.rename.as_ref().map(|r| r.field.read(cx).text().to_owned());
                let shows = (w.centre, w.panel.view, w.panel.picked.len(), w.title_edit.is_some());
                (window.focused(cx), renamed, shows)
            })
        };
        let was = now(&w)?;
        for shuts in ["escape", "ctrl-k", "click"] {
            w.keys("ctrl-k")?;
            assert_eq!(w.keyboard_on()?, "search", "{from}");
            w.types("gate");
            w.keys("tab")?;
            assert_eq!((w.keyboard_on()?, finds(&w)?.len()), ("search", 1), "{from}");
            match shuts {
                "escape" => w.keys("escape")?,
                "ctrl-k" => w.keys("ctrl-k")?,
                _ => w.click(beside()),
            }
            assert_eq!(w.finds()?, None, "{from}, {shuts}");
            assert!(now(&w)? == was, "{from}, {shuts}: {:?}, {:?}", now(&w)?, was);
            assert_eq!(w.typed()?, "half a thought", "{from}, {shuts}");
        }
        w.keys("escape escape")?;
        w.look(|w, window, cx| {
            w.centre = Centre::Conversation;
            w.type_message(window, cx);
        })?;
        w.settle();
    }
    assert_eq!(w.saved.rows(false).len(), 4, "nothing was renamed or gone");
    assert_eq!(w.saved.archived("Fix the parser"), Some(false));
    // The draft with its caret.
    w.types("!");
    assert_eq!(w.typed()?, "half a thoug!ht");
    Ok(())
}

#[test]
fn a_chat_opened_from_it_leaves_the_draft_with_its_own() -> Result<()> {
    let w = Tried::with(some())?;
    w.types("half a thought");
    w.keys("ctrl-,")?;
    assert_eq!(search(&w, "gate")?, ["> Port the gateway"]);
    w.keys("enter")?;
    assert_eq!((w.on_screen()?.as_str(), w.keyboard_on()?), ("Port the gateway", "message"));
    assert_eq!(w.typed()?, "");
    w.keys("ctrl-n")?;
    w.look(|w, _, cx| w.new_chat("/w/repo".into(), cx))?;
    assert_eq!(w.typed()?, "half a thought");
    Ok(())
}

#[test]
fn a_menu_shuts_for_it() -> Result<()> {
    let w = Tried::with(some())?;
    w.look(|w, window, cx| w.open_model_menu(window, cx))?;
    w.keys("ctrl-k")?;
    assert!(w.look(|w, _, _| w.menu.is_none())?);
    assert_eq!(w.keyboard_on()?, "search");
    w.keys("escape")?;
    w.types("/pi");
    assert!(slash(&w)?.is_some());
    w.keys("ctrl-k")?;
    assert_eq!(slash(&w)?, None);
    w.keys("escape")?;
    assert_eq!((w.keyboard_on()?, w.typed()?.as_str()), ("message", "/pi"));
    Ok(())
}

#[test]
fn nothing_typed_for_it_answers_a_card() -> Result<()> {
    let w = Tried::with(some())?;
    let engine = w.newest_engine();
    w.says(engine, Update::Ready { came: Vec::new(), context: None });
    w.types("go");
    w.keys("enter")?;
    card(&w, engine, 1);
    w.types("not that");
    assert_eq!(search(&w, "nowhere")?, Vec::<String>::new());
    w.keys("enter ctrl-enter alt-enter shift-enter")?;
    assert_eq!((asks(&w)?, finds(&w)?.len()), (Some(1), 0), "neither told nor allowed");
    w.keys("escape")?;
    assert_eq!((w.typed()?.as_str(), asks(&w)?), ("not that", Some(1)));

    // Another card came up while it was open, over the button that had the keyboard.
    w.keys("tab")?;
    assert_eq!(w.keyboard_on()?, "elsewhere");
    w.keys("ctrl-k")?;
    w.says(engine, Update::ApprovalGone(1));
    card(&w, engine, 2);
    w.keys("escape")?;
    assert_eq!((w.keyboard_on()?, asks(&w)?), ("message", Some(2)));

    w.keys("ctrl-k")?;
    w.types("gate");
    w.keys("enter")?;
    assert_eq!(w.on_screen()?, "Port the gateway");
    let told = &w.engines.borrow()[engine].told;
    assert!(!told.iter().any(|c| matches!(c, Command::Approve { .. })));
    Ok(())
}

#[test]
fn it_offers_only_what_can_be_done_now() -> Result<()> {
    let w = Tried::with(some())?;
    w.keys("ctrl-k")?;
    let commands = |w: &Tried| -> Result<Vec<String>> {
        Ok(finds(w)?.into_iter().filter(|r| r.contains('/')).collect())
    };
    let empty = commands(&w)?;
    for no in ["/copy", "/export", "/compact", "/archive", "/pin", "/undo", "/diff", "/cost"] {
        assert!(!empty.iter().any(|c| c == no), "{no}");
    }
    w.keys("down enter")?;
    w.keys("ctrl-k")?;
    let saved = commands(&w)?;
    for yes in ["/copy", "/export", "/compact", "/archive", "/pin", "/rename"] {
        assert!(saved.iter().any(|c| c == yes), "{yes}");
    }
    // One that can't run any more by the time Enter comes does nothing.
    w.types("archive");
    assert_eq!(finds(&w)?[0], "> /archive");
    w.look(|w, _, _| w.session.key = None)?;
    w.keys("enter")?;
    assert_eq!(w.saved.archived("Port the gateway"), Some(false));
    Ok(())
}

#[test]
fn its_commands_do_what_they_say() -> Result<()> {
    let w = Tried::with(some())?;
    w.types("a draft");
    let shown = |w: &Tried| w.look(|w, _, _| (w.sessions_shown(), w.details_shown()));
    let run = |text: &str| -> Result<()> {
        w.keys("ctrl-k")?;
        w.types(text);
        w.keys("enter")
    };
    run("hide the se")?;
    assert_eq!(shown(&w)?, (false, true));
    run("sessions")?;
    run("hide det")?;
    assert_eq!(shown(&w)?, (true, false));
    assert_eq!((w.keyboard_on()?, w.typed()?.as_str()), ("message", "a draft"));
    run("settings")?;
    assert!(w.look(|w, _, _| w.centre == Centre::Settings)?);
    run("new chat")?;
    assert!(w.look(|w, _, _| w.centre == Centre::Conversation)?);

    run("fix")?;
    assert_eq!(w.on_screen()?, "Fix the parser");
    run("rename")?;
    let field = w.look(|w, window, cx| {
        let (field, _) = w.title_edit.as_ref()?;
        let field = field.read(cx);
        Some((field.text().to_owned(), gpui::Focusable::focus_handle(field, cx).is_focused(window)))
    })?;
    assert_eq!(field, Some(("Fix the parser".into(), true)));
    w.keys("escape")?;
    run("rename Mend the parser")?;
    assert_eq!((w.on_screen()?.as_str(), w.keyboard_on()?), ("Mend the parser", "message"));
    Ok(())
}

#[test]
fn a_held_key_does_nothing_twice() -> Result<()> {
    let w = Tried::with(some())?;
    let hold = |key: &'static str| -> Result<()> {
        for _ in 0..4 {
            w.holds(gpui::Keystroke::parse(key)?);
        }
        w.lets_go(gpui::Keystroke::parse(key)?);
        Ok(())
    };
    hold("ctrl-k")?;
    assert!(w.finds()?.is_some(), "it doesn't open and shut");
    w.types("gate");
    w.look(|w, _, _| w.drafts = Default::default())?;
    hold("enter")?;
    assert_eq!(w.on_screen()?, "Port the gateway");
    assert!(w.look(|w, _, _| !w.session.busy())?);
    w.keys("ctrl-k")?;
    hold("escape")?;
    assert_eq!((w.finds()?, w.keyboard_on()?), (None, "message"));
    Ok(())
}

#[test]
fn the_pointer_picks_and_presses_a_row() -> Result<()> {
    let w = Tried::with(some())?;
    w.moves_to(point(px(640.0), px(300.0)));
    w.keys("ctrl-k")?;
    assert_eq!(w.look(|w, _, _| w.palette.as_ref().and_then(|p| p.finder.at()))?, Some(0), "a still one picks nothing");
    let list = w.look(|w, _, _| w.palette.as_ref().map(|p| p.scroll.bounds()))?;
    let list = list.unwrap_or_default();
    let third = point(list.center().x, list.top() + px(6.0 + 26.0 + 2.5 * 34.0));
    w.moves_to(third);
    assert_eq!(finds(&w)?[2], "> Port the lexer");
    w.keys("up")?;
    assert_eq!(finds(&w)?[1], "> Port the gateway");
    w.click(third);
    assert_eq!((w.on_screen()?.as_str(), w.keyboard_on()?), ("Port the lexer", "message"));
    Ok(())
}

#[test]
fn it_gets_no_smaller_until_the_store_has_answered() -> Result<()> {
    let w = Tried::with(some())?;
    let tall = |w: &Tried| {
        w.look(|w, _, _| w.palette.as_ref().map_or(px(0.0), |p| p.scroll.bounds().size.height))
    };
    w.keys("ctrl-k")?;
    let open = tall(&w)?;
    w.types("gate");
    assert_eq!(tall(&w)?, open);
    w.pass(300);
    assert!(tall(&w)? < px(60.0), "then it is as tall as its one row");
    Ok(())
}

#[test]
fn a_slash_opens_the_commands_over_the_message_box() -> Result<()> {
    let w = Tried::with(some())?;
    w.says(w.newest_engine(), Update::Ready { came: Vec::new(), context: None });
    w.types("/");
    let all = slash(&w)?.unwrap_or_default();
    assert!(all.contains(&"rename") && !all.contains(&"copy"), "{all:?}");
    w.keys("down enter")?;
    assert_eq!((w.typed()?.as_str(), slash(&w)?), ("", None));
    w.keys("escape")?;
    // One that can't run now says so, and is no message.
    w.types("/copy");
    w.keys("enter")?;
    assert_eq!((w.typed()?.as_str(), w.look(|w, _, _| w.session.busy())?), ("/copy", false));
    // What is no command goes to the AI, and Esc leaves the words alone.
    w.keys("ctrl-a")?;
    w.types("/striped");
    w.keys("escape")?;
    assert_eq!((w.typed()?.as_str(), slash(&w)?), ("/striped", None));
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
