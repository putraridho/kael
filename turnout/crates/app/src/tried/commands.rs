//! The commands, tried: from Cmd-K and from the menu a "/" opens over the message box, what is
//! offered when, and what runs. Where typing goes after is in [`super::keyboard`].

use gpui::Result;
use turnout_core::application::{Command, Update};
use turnout_core::domain::session::Mode;

use super::palette::{finds, search, some};
use super::Tried;
use crate::window::Centre;

/// The commands the menu over the message box shows; none when it is shut.
pub(super) fn slash(w: &Tried) -> Result<Option<Vec<&'static str>>> {
    w.look(|w, _, cx| w.commands(cx).map(|asked| asked.entries.iter().map(|e| e.slug).collect()))
}

/// The one of them that is highlighted.
fn lit(w: &Tried) -> Result<Option<&'static str>> {
    w.look(|w, _, cx| {
        let asked = w.commands(cx)?;
        w.highlighted(&asked.entries, cx).map(|at| asked.entries[at].slug)
    })
}

/// Runs what is lit once `text` is typed in Cmd-K.
pub(super) fn run(w: &Tried, text: &str) -> Result<()> {
    w.keys("ctrl-k")?;
    w.types(text);
    w.keys("enter")?;
    assert_eq!(w.finds()?, None, "{text}");
    Ok(())
}

/// Goes to the row called `row` with the arrows and runs it, after `text` is typed in Cmd-K.
fn go_and_run(w: &Tried, text: &str, row: &str) -> Result<()> {
    w.keys("ctrl-k")?;
    w.types(text);
    for _ in 0..40 {
        if finds(w)?.iter().any(|r| r.strip_prefix("> ") == Some(row)) {
            return w.keys("enter");
        }
        w.keys("down")?;
    }
    Err(std::io::Error::other(format!("no row {row:?}: {:?}", finds(w)?)))?
}

/// What is typed now is in the message box.
pub(super) fn types_a_message(w: &Tried, when: &str) -> Result<()> {
    w.types("hi");
    assert_eq!((w.keyboard_on()?, w.typed()?.as_str()), ("message", "hi"), "{when}");
    w.keys("backspace backspace")
}

#[test]
fn a_few_letters_never_run_a_careful_command() -> Result<()> {
    let w = Tried::with(some())?;
    w.click(w.row("Port the gateway")?);
    let engine = w.newest_engine();
    w.says(engine, Update::Ready { came: Vec::new(), context: None });
    for letters in ["com", "comm", "arc", "del", "pul", "auto", "full", "edit"] {
        search(&w, letters)?;
        w.keys("enter")?;
        w.keys("escape escape")?;
    }
    assert!(w.look(|w, _, _| !w.session.busy() && w.session.mode == Mode::Ask)?);
    assert_eq!(w.saved.archived("Port the gateway"), Some(false));
    assert_ne!(w.keyboard_on()?, "keep");
    assert!(!w.engines.borrow()[engine].told.iter().any(|c| matches!(c, Command::Compact)));
    go_and_run(&w, "com", "/compact")?;
    assert!(w.engines.borrow()[engine].told.iter().any(|c| matches!(c, Command::Compact)));
    Ok(())
}

#[test]
fn the_mode_goes_up_only_by_its_own_words() -> Result<()> {
    let w = Tried::with(some())?;
    let mode = |w: &Tried| w.look(|w, _, _| w.session.mode);
    assert_eq!(mode(&w)?, Mode::Ask);
    run(&w, "full auto")?;
    assert_eq!(mode(&w)?, Mode::Auto);
    run(&w, "plan")?;
    assert_eq!(mode(&w)?, Mode::Plan, "down again it is as any other");
    go_and_run(&w, "permissions", "/edit mode")?;
    assert_eq!(mode(&w)?, Mode::Edit);
    types_a_message(&w, "a mode")?;
    run(&w, "mode")?;
    assert!(w.look(|w, _, _| w.steering().is_some())?, "all of them, side by side");
    w.keys("left enter escape")?;
    assert_eq!(mode(&w)?, Mode::Ask);
    Ok(())
}

#[test]
fn stop_and_the_text_size_are_there_too() -> Result<()> {
    let w = Tried::with(some())?;
    let engine = w.newest_engine();
    w.says(engine, Update::Ready { came: Vec::new(), context: None });
    assert!(!search(&w, "stop")?.iter().any(|r| r.ends_with("/stop")));
    w.keys("escape")?;
    w.types("go");
    w.keys("enter")?;
    run(&w, "stop")?;
    assert!(w.engines.borrow()[engine].told.iter().any(|c| matches!(c, Command::Stop)));
    let body = |w: &Tried| w.look(|_, _, cx| crate::window::Workspace::t(cx).body());
    let was = body(&w)?;
    run(&w, "bigger")?;
    assert!(body(&w)? > was);
    run(&w, "smaller")?;
    assert_eq!(body(&w)?, was);
    Ok(())
}

#[test]
fn a_rename_is_only_by_the_row_that_says_so() -> Result<()> {
    let w = Tried::with(some())?;
    w.click(w.row("Port the gateway")?);
    for query in ["rename", "rename chat", "rename this chat"] {
        run(&w, query)?;
        assert!(w.look(|w, _, _| w.title_edit.is_some())?, "{query}");
        w.keys("escape")?;
        assert_eq!(w.on_screen()?, "Port the gateway", "{query}");
    }
    // The two rows are two.
    w.keys("ctrl-k")?;
    w.types("rename c");
    assert_eq!(finds(&w)?[..2], ["> /rename", "name it c"]);
    w.keys("down")?;
    assert_eq!(finds(&w)?[..2], ["/rename", "> name it c"]);
    w.keys("enter")?;
    assert_eq!((w.on_screen()?.as_str(), w.keyboard_on()?), ("c", "message"));
    // While the title is being changed, by hand here or in its row: the last word counts.
    w.look(|w, window, cx| w.start_rename(window, cx))?;
    run(&w, "rename Gateway")?;
    w.settle();
    assert_eq!((w.on_screen()?.as_str(), w.look(|w, _, _| w.title_edit.is_none())?), ("Gateway", true));
    w.to_list()?;
    w.keys("f2")?;
    w.types("er");
    run(&w, "rename Port")?;
    w.settle();
    assert_eq!(w.on_screen()?, "Port");
    Ok(())
}

#[test]
fn an_archived_chat_is_restored_from_all_its_menus() -> Result<()> {
    let mut chats = some();
    let mut newer = chats[0].clone();
    (newer.row.key, newer.row.title, newer.archived) = ("newer".into(), "Newer".into(), true);
    chats.push(newer);
    let w = Tried::with(chats)?;
    w.click(w.row("Archived")?);
    w.click(w.row("Zebra crossing")?);
    assert_eq!(w.on_screen()?, "Zebra crossing");
    let archived = |w: &Tried| w.look(|w, _, _| w.archived());
    assert!(archived(&w)?);
    // Also with the list back, and after another chat.
    w.look(|w, _, cx| w.leave_archived(cx))?;
    w.look(|w, _, cx| w.reload_saved(cx))?;
    w.pass(100);
    assert!(archived(&w)?);
    let rows = search(&w, "archive")?;
    assert!(!rows.iter().any(|r| r.ends_with("/archive")), "{rows:?}");
    w.keys("escape")?;
    w.look(|w, _, cx| w.show_archived(cx))?;
    run(&w, "restore")?;
    w.pass(100);
    assert_eq!((w.saved.archived("Zebra crossing"), archived(&w)?), (Some(false), false));
    assert!(w.lines()?.contains(&"Zebra crossing".to_owned()), "the list it is back in shows");
    assert_eq!(w.on_screen()?, "Zebra crossing");
    types_a_message(&w, "Restore")?;
    let rows = search(&w, "archive")?;
    assert_eq!(rows[0], "> /archive");
    w.keys("escape")?;

    // The menu behind "…" goes by the same.
    w.look(|w, _, cx| w.mark_session(turnout_core::domain::session::SessionMark::Archive(!w.archived()), cx))?;
    w.pass(100);
    assert_eq!(w.saved.archived("Zebra crossing"), Some(true));
    Ok(())
}

#[test]
fn over_a_slash_menu_it_gives_it_back_as_it_was() -> Result<()> {
    let w = Tried::with(some())?;
    w.click(w.row("Port the gateway")?);
    w.types("/co");
    w.keys("down down")?;
    let was = (slash(&w)?, lit(&w)?);
    assert!(was.1.is_some());
    for shut in ["escape", "ctrl-k"] {
        w.keys("ctrl-k")?;
        assert_eq!(slash(&w)?, None);
        w.types("gate");
        w.keys(shut)?;
        assert_eq!((slash(&w)?, lit(&w)?), was);
    }
    w.keys("ctrl-a")?;
    w.types("/copy");
    w.keys("ctrl-k escape enter")?;
    assert_eq!((w.typed()?.as_str(), w.look(|w, _, _| w.session.busy())?), ("", false));
    Ok(())
}

#[test]
fn the_slash_menu_has_one_lit_row() -> Result<()> {
    let w = Tried::with(some())?;
    w.click(w.row("Port the gateway")?);
    w.types("/");
    w.keys("down")?;
    let (first, all) = (lit(&w)?, slash(&w)?.unwrap_or_default());
    assert_eq!(first, all.first().copied());
    let list = w.look(|w, _, _| w.slash.scroll.bounds())?;
    w.moves_to(gpui::point(list.center().x, list.bottom() - gpui::px(20.0)));
    let pointed = lit(&w)?;
    assert!(pointed.is_some() && pointed != first, "the pointer has it now");
    w.keys("up")?;
    assert_ne!(lit(&w)?, pointed, "and the arrows go on from there");
    Ok(())
}

#[test]
fn a_folder_that_cannot_be_picked_says_so_where_it_is_seen() -> Result<()> {
    let w = Tried::with(some())?;
    w.keys("ctrl-,")?;
    run(&w, "open another folder")?;
    assert!(w.look(|w, _, _| w.notice.is_some() && w.centre == Centre::Conversation)?);
    types_a_message(&w, "no picker")
}

#[test]
fn a_command_comes_in_when_it_can_run() -> Result<()> {
    let w = Tried::with(some())?;
    w.click(w.row("Port the gateway")?);
    let engine = w.newest_engine();
    w.says(engine, Update::Ready { came: Vec::new(), context: None });
    w.types("go");
    w.keys("enter ctrl-k")?;
    assert!(!finds(&w)?.contains(&"/compact".to_owned()));
    let ended = turnout_core::domain::transcript::TurnEvent::Ended(turnout_core::domain::transcript::TurnEnd::Done);
    w.says(engine, Update::Turn(ended));
    let rows = finds(&w)?;
    assert!(rows.contains(&"/compact".to_owned()) && !rows.contains(&"/stop".to_owned()), "{rows:?}");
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
