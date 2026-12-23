//! The panel, tried.

use gpui::{Modifiers, MouseButton, Result};
use turnout_core::application::{Command, Update};
use turnout_core::domain::asks::Approval;
use turnout_core::domain::motion::Motion;

use super::{chat, turns, Chat, Tried};

fn some() -> Vec<Chat> {
    let mut old = chat("Zebra crossing", "/w/kael", 900, turns(2, "striped"));
    old.archived = true;
    vec![
        chat("Fix the parser", "/w/repo", 5, turns(3, "done")),
        chat("Speed up the list", "/w/repo", 10, turns(3, "done")),
        chat("Port the gateway", "/w/kael", 20, turns(3, "done")),
        chat("Draft the notes", "/w/kael", 400, turns(3, "done")),
        old,
    ]
}

#[test]
fn a_new_chat_takes_the_typing_with_it_from_wherever_it_was() -> Result<()> {
    let w = Tried::with(some())?;
    for before in ["", "f2", "delete", "ctrl-k"] {
        w.to_list()?;
        if !before.is_empty() {
            w.keys(before)?;
        }
        w.keys("ctrl-n")?;
        w.types("hi there");
        assert_eq!((w.keyboard_on()?, w.typed()?.as_str()), ("message", "hi there"), "{before}");
        w.keys("ctrl-a backspace")?;
    }
    assert_eq!(w.saved.archived("Fix the parser"), Some(false), "and nothing was renamed or gone");
    Ok(())
}

#[test]
fn tab_goes_to_the_open_chat_of_the_list_or_the_first() -> Result<()> {
    let w = Tried::with(some())?;
    w.to_list()?;
    w.keys("down enter")?;
    assert_eq!((w.on_screen()?.as_str(), w.keyboard_on()?), ("Fix the parser", "message"));
    w.click(w.row("Port the gateway")?);
    w.to_list()?;
    w.keys("down enter")?;
    assert_eq!(w.on_screen()?, "Draft the notes", "the one under the open one");
    // Also when that was not opened from the list.
    w.keys("ctrl-k")?;
    w.types("speed");
    w.keys("enter")?;
    w.to_list()?;
    w.keys("up enter")?;
    assert_eq!(w.on_screen()?, "Fix the parser");
    Ok(())
}

#[test]
fn a_chat_archived_from_the_keyboard_is_a_ctrl_z_away() -> Result<()> {
    let w = Tried::with(some())?;
    let before = w.lines()?;
    w.click(w.row("Port the gateway")?);
    w.to_list()?;
    w.keys("space tab tab")?;
    assert_ne!(w.keyboard_on()?, "list");
    // Tab goes over the button that lets go of them to Archive.
    w.keys("enter")?;
    assert_eq!(w.saved.archived("Port the gateway"), Some(true));
    assert_eq!(w.keyboard_on()?, "list", "it is back where it was before the button");
    w.keys("tab")?;
    assert_eq!(w.keyboard_on()?, "undo", "and Undo is next");
    w.keys("shift-tab ctrl-z")?;
    w.settle();
    assert_eq!(w.saved.archived("Port the gateway"), Some(false));
    assert_eq!(w.on_screen()?, "Port the gateway", "it was on screen, so it is again");
    assert_eq!(w.lines()?, before);
    // The keyboard is on it, not on the one that took its place.
    w.keys("delete left enter")?;
    w.settle();
    assert_eq!(w.saved.archived("Port the gateway"), None);
    Ok(())
}

#[test]
fn after_an_archive_with_the_mouse_ctrl_z_brings_it_back() -> Result<()> {
    let w = Tried::with(some())?;
    let title = "Draft the notes";
    archive(&w, title)?;
    w.click(w.middle());
    assert_eq!((w.keyboard_on()?, w.saved.archived(title)), ("message", Some(true)));
    // What was typed since is undone first.
    w.types("hm");
    w.keys("ctrl-z")?;
    assert_eq!((w.typed()?.as_str(), w.saved.archived(title)), ("", Some(true)));
    w.keys("ctrl-z")?;
    assert_eq!((w.keyboard_on()?, w.saved.archived(title)), ("message", Some(false)));
    Ok(())
}

#[test]
fn every_pixel_of_the_list_belongs_to_a_row() -> Result<()> {
    let w = Tried::with(some())?;
    let (one, two) = (w.row("Fix the parser")?, w.row("Speed up the list")?);
    let mut y = one.y;
    while y < two.y {
        w.click(w.row("Port the gateway")?);
        w.click(gpui::point(one.x, y));
        assert_ne!(w.on_screen()?, "Port the gateway", "nothing at {y:?}");
        y += gpui::px(1.0);
    }
    Ok(())
}

#[test]
fn archiving_and_deleting_leave_the_folders_where_they_are() -> Result<()> {
    let w = Tried::with(some())?;
    let folders = |lines: Vec<String>| lines.into_iter().filter(|l| l.starts_with('[')).collect::<Vec<_>>();
    assert_eq!(folders(w.lines()?), ["[repo]", "[kael]"]);
    for title in ["Fix the parser", "Speed up the list"] {
        archive(&w, title)?;
        w.settle();
        assert_eq!(w.saved.archived(title), Some(true));
        if title == "Fix the parser" {
            assert_eq!(folders(w.lines()?), ["[repo]", "[kael]"], "though kael has a newer one now");
        }
    }
    Ok(())
}

#[test]
fn delete_asks_and_only_then_does_it() -> Result<()> {
    let w = Tried::with(some())?;
    w.click(w.row("Draft the notes")?);
    w.to_list()?;
    w.keys("delete")?;
    assert_eq!(w.keyboard_on()?, "keep");
    w.keys("enter")?;
    assert_eq!(w.saved.archived("Draft the notes"), Some(false), "kept");
    w.keys("delete left enter")?;
    w.settle();
    assert_eq!(w.saved.archived("Draft the notes"), None);
    assert!(!w.lines()?.contains(&"Draft the notes".to_owned()));
    Ok(())
}

/// Has the engine started last be ready, and sends `message` to it.
fn sends(w: &Tried, message: &str) -> Result<usize> {
    let engine = w.newest_engine();
    w.says(engine, Update::Ready { came: Vec::new(), context: None });
    w.types(message);
    w.keys("enter")?;
    Ok(engine)
}

fn stops(w: &Tried, engine: usize) -> bool {
    let engines = w.engines.borrow();
    engines.get(engine).is_some_and(|e| e.told.iter().any(|c| matches!(c, Command::Stop)))
}

#[test]
fn esc_leaves_archived_before_it_stops_the_turn() -> Result<()> {
    let w = Tried::with(some())?;
    let all = w.lines()?.len();
    w.click(w.row("Port the gateway")?);
    let engine = sends(&w, "go on")?;
    w.click(w.row("Archived")?);
    assert_eq!((w.lines()?, w.keyboard_on()?), (vec!["Zebra crossing".to_owned()], "message"));
    w.keys("escape")?;
    assert!(w.lines()?.len() >= all && !stops(&w, engine));

    // In a panel that is hidden it is in nobody's way.
    w.click(w.row("Archived")?);
    w.look(|w, _, cx| {
        w.left_open = false;
        cx.notify();
    })?;
    w.settle();
    w.keys("escape")?;
    assert!(stops(&w, engine));
    Ok(())
}

#[test]
fn archived_makes_way_for_a_chat_that_is_not_in_it() -> Result<()> {
    let w = Tried::with(some())?;
    // A turn that waits, to go back to.
    w.click(w.row("Fix the parser")?);
    let waits = sends(&w, "go")?;
    for (route, to_new) in [("ctrl-n", true), ("/new", true), ("the folder box", true), ("needs you", false)] {
        w.click(w.row("Archived")?);
        match route {
            "ctrl-n" => w.keys("ctrl-n")?,
            "/new" => {
                w.types("/new");
                w.keys("enter")?;
            }
            "the folder box" => w.look(|w, _, cx| w.new_chat("/w/other".into(), cx))?,
            _ => {
                w.says(waits, Update::Approval(Approval {
                    id: 1,
                    tool: "Bash".into(),
                    summary: "ls".into(),
                    ..Approval::default()
                }));
                w.look(|w, window, cx| w.go_to_waiting(window, cx))?;
            }
        }
        w.settle();
        let lines = w.lines()?;
        assert!(lines.contains(&"Draft the notes".to_owned()), "{route}: {lines:?}");
        assert_eq!(w.look(|w, _, _| w.session.untouched())?, to_new, "{route}");
    }
    assert_eq!(w.on_screen()?, "Fix the parser");
    Ok(())
}

/// Archives the chat called `title` from the menu of its row.
fn archive(w: &Tried, title: &str) -> Result<()> {
    w.press(w.row(title)?, MouseButton::Right, Modifiers::default());
    w.types("a");
    w.keys("enter")
}

#[test]
fn a_notice_stays_as_long_as_the_pointer_is_on_it() -> Result<()> {
    let w = Tried::with(some())?;
    archive(&w, "Draft the notes")?;
    let says = |w: &Tried| w.look(|w, _, _| w.panel.bar.is_some());
    w.moves_to(w.look(|w, _, _| w.panel.foot.bounds().center())?);
    w.pass(20_000);
    assert!(says(&w)?);
    w.moves_to(w.middle());
    w.pass(6_000);
    assert!(!says(&w)?);
    Ok(())
}

#[test]
fn a_press_meant_for_a_notice_that_just_went_opens_nothing() -> Result<()> {
    let chats = (0..40).map(|i| chat(&format!("chat {i}"), &format!("/w/f{}", i / 5), i, turns(1, "a")));
    let w = Tried::with(chats.collect())?;
    archive(&w, "chat 0")?;
    let foot = w.look(|w, _, _| w.panel.foot.bounds().center())?;
    w.moves_to(w.middle());
    let says = |w: &Tried| w.look(|w, _, _| w.panel.bar.is_some());
    w.pass(8_000);
    while says(&w)? {
        w.pass(50);
    }
    let before = w.on_screen()?;
    w.click(foot);
    assert_eq!(w.on_screen()?, before);
    std::thread::sleep(std::time::Duration::from_millis(450));
    w.click(foot);
    assert_ne!(w.on_screen()?, before, "a moment later it is for the row there");
    Ok(())
}

#[test]
fn the_wheel_shuts_an_open_menu() -> Result<()> {
    let w = Tried::with(some())?;
    let row = w.row("Fix the parser")?;
    w.press(row, MouseButton::Right, Modifiers::default());
    assert!(w.look(|w, _, _| w.panel.menu.is_some())?);
    // Beside the menu, which hangs over the rows under this one.
    w.wheel(gpui::point(row.x - gpui::px(40.0), row.y), 40.0);
    assert!(w.look(|w, _, _| w.panel.menu.is_none())?);
    Ok(())
}

#[test]
fn a_chat_left_with_words_in_its_box_says_draft_until_they_go() -> Result<()> {
    let w = Tried::with(some())?;
    let drafts = |w: &Tried| {
        w.look(|w, _, _| {
            let chats = w.panel.pane().lines.iter().filter_map(|l| l.chat());
            chats.filter(|c| c.unsent).map(|c| c.title.clone()).collect::<Vec<_>>()
        })
    };
    w.click(w.row("Fix the parser")?);
    w.types("half a");
    assert!(drafts(&w)?.is_empty(), "the one on screen shows its own words");
    w.click(w.row("Port the gateway")?);
    assert_eq!(drafts(&w)?, ["Fix the parser"]);
    w.click(w.row("Fix the parser")?);
    assert_eq!(w.typed()?, "half a");
    w.keys("ctrl-a backspace")?;
    w.click(w.row("Port the gateway")?);
    assert!(drafts(&w)?.is_empty());
    Ok(())
}

#[test]
fn a_message_sent_in_an_archived_chat_shows_the_list_it_is_back_in() -> Result<()> {
    let w = Tried::with(some())?;
    w.click(w.row("Archived")?);
    w.click(w.row("Zebra crossing")?);
    let ready = Update::Ready {
        came: Vec::new(),
        context: None,
    };
    w.says(w.newest_engine(), ready);
    w.types("more stripes");
    assert_eq!(w.lines()?, ["Zebra crossing"]);
    w.keys("enter")?;
    w.settle();
    assert_eq!(w.saved.archived("Zebra crossing"), Some(false));
    assert!(w.lines()?.contains(&"[kael]".to_owned()), "{:?}", w.lines()?);
    Ok(())
}

#[test]
fn every_chat_that_waits_is_counted_and_the_one_to_go_to_is_not_the_open_one() -> Result<()> {
    let w = Tried::with(some())?;
    let asks = |title: &str| -> Result<()> {
        w.click(w.row(title)?);
        let engine = w.newest_engine();
        let ready = Update::Ready {
            came: Vec::new(),
            context: None,
        };
        w.says(engine, ready);
        w.types("go");
        w.keys("enter")?;
        w.says(engine, Update::Approval(Approval {
            id: 1,
            tool: "Bash".into(),
            summary: "ls".into(),
            always: None,
            no_always: None,
            shown_ms: 1,
        }));
        Ok(())
    };
    let waits = |w: &Tried| {
        w.look(|w, _, _| {
            let (count, first) = w.panel.waiting();
            (count, first.map(|c| c.title.clone()))
        })
    };
    asks("Port the gateway")?;
    assert_eq!(waits(&w)?, (1, Some("Port the gateway".into())));
    asks("Fix the parser")?;
    assert_eq!(waits(&w)?, (2, Some("Port the gateway".into())));
    Ok(())
}

/// Chats in ten folders, four in each, the newest first: more than the list has room for.
fn many() -> Vec<Chat> {
    let one = |i: u64| chat(&format!("chat {i}"), &format!("/w/f{}", i / 4), i + 1, turns(1, "a"));
    (0..40).map(one).collect()
}

/// How far down the list is scrolled.
fn scrolled(w: &Tried) -> Result<f32> {
    w.look(|w, _, _| -f32::from(w.panel.pane().scroll.offset().y))
}

/// Whether all of the row called `title` is in the list's view.
fn in_view(w: &Tried, title: &str) -> Result<bool> {
    let (at, list) = (w.row(title)?.y, w.look(|w, _, _| w.panel.pane().scroll.bounds())?);
    Ok(at - gpui::px(15.0) >= list.top() && at + gpui::px(15.0) <= list.bottom())
}

#[test]
fn a_chat_that_goes_into_active_takes_the_list_to_what_needs_the_person() -> Result<()> {
    let w = Tried::with(many())?;
    w.click(w.row("chat 0")?);
    let engine = sends(&w, "go")?;
    w.says(engine, Update::Approval(Approval {
        id: 1,
        tool: "Bash".into(),
        summary: "ls".into(),
        ..Approval::default()
    }));
    for by in ["mouse", "cmd-k"] {
        w.wheel(w.row("chat 1")?, 600.0);
        assert!(scrolled(&w)? > 300.0);
        if by == "mouse" {
            w.click(w.row("chat 22")?);
        } else {
            w.keys("ctrl-k")?;
            w.types("chat 30");
            w.keys("enter")?;
        }
        w.moves_to(w.middle());
        sends(&w, "go on")?;
        w.pass(100);
        assert_eq!(scrolled(&w)?, 0.0, "{by}");
        assert!(in_view(&w, "chat 0")? && in_view(&w, &w.on_screen()?)?, "{by}");
    }
    // The arrows only go as far as they have to.
    w.to_list()?;
    w.keys("end pageup pageup pageup")?;
    let mut was = scrolled(&w)?;
    while was > 0.0 {
        w.keys("up")?;
        let now = scrolled(&w)?;
        assert!(was - now <= 80.0, "from {was} to {now}");
        was = now;
    }
    Ok(())
}

#[test]
fn a_restored_chat_is_in_view_over_the_line_that_says_so() -> Result<()> {
    for motion in [Motion::Reduced, Motion::Full] {
        for title in ["chat 22", "chat 27", "chat 38", "chat 39"] {
            let mut chats = many();
            for chat in chats.iter_mut().filter(|c| c.row.title == title) {
                chat.archived = true;
            }
            let w = Tried::moving(chats, motion)?;
            w.look(|w, _, cx| w.show_archived(cx))?;
            w.settle();
            w.click(w.row(title)?);
            w.keys("ctrl-k")?;
            w.types("restore");
            w.keys("enter")?;
            if motion == Motion::Full {
                w.rest();
            }
            assert!(w.look(|w, _, _| w.panel.bar.is_some())?);
            assert!(in_view(&w, title)?, "{title}, {motion:?}");
        }
    }
    Ok(())
}

#[test]
fn selecting_the_chats_of_a_folder_takes_only_the_ones_under_it() -> Result<()> {
    let mut chats = some();
    chats[3].row.pinned = true;
    let w = Tried::with(chats)?;
    w.press(w.row("kael")?, MouseButton::Right, Modifiers::default());
    w.types("s");
    w.keys("enter")?;
    let picked = w.look(|w, _, _| w.panel.picked.keys().to_vec())?;
    assert_eq!(picked, ["Port the gateway"], "not the pinned one, which is over them");
    Ok(())
}

#[test]
fn a_running_row_says_why_it_cannot_be_deleted_or_picked() -> Result<()> {
    let w = Tried::with(some())?;
    // Its first turn runs, so nothing of it is saved.
    sends(&w, "count the lines")?;
    w.click(w.row("Fix the parser")?);
    // Takes what the panel says, so the next one can't be the one before.
    let says = |w: &Tried| {
        w.look(|w, _, _| match w.panel.bar.take() {
            Some(crate::panel::Bar::Problem(line)) => line,
            _ => "nothing".to_owned(),
        })
    };
    let (stop, later) = ("Stop the turn first", "You can select it once the turn ends");
    w.to_list()?;
    w.keys("home")?;
    let on = w.look(|w, _, _| w.keyed_line().and_then(|l| Some(l.chat()?.title.clone())))?;
    assert_eq!(on.as_deref(), Some("count the lines"));
    for (key, line) in [("delete", stop), ("space", later)] {
        w.keys(key)?;
        assert_eq!((says(&w)?.as_str(), w.keyboard_on()?), (line, "list"), "{key}");
    }
    let row = w.row("count the lines")?;
    for held in ["ctrl-a", "shift-a"] {
        let modifiers = gpui::Keystroke::parse(held)?.modifiers;
        w.press(row, MouseButton::Left, modifiers);
        assert_eq!(says(&w)?, later, "{held}");
    }
    for (letter, line) in [("a", stop), ("d", stop), ("s", later)] {
        w.press(row, MouseButton::Right, Modifiers::default());
        w.types(letter);
        w.keys("enter")?;
        assert_eq!(says(&w)?, line, "{letter} in its menu");
    }
    // While others are picked, a plain click picks too.
    w.press(w.row("Port the gateway")?, MouseButton::Left, gpui::Keystroke::parse("ctrl-a")?.modifiers);
    w.click(w.row("count the lines")?);
    assert_eq!(says(&w)?, later);
    assert_eq!(w.on_screen()?, "Fix the parser", "nothing of all that opened it");
    let picked = w.look(|w, _, _| w.panel.picked.keys().to_vec())?;
    assert_eq!(picked, ["Port the gateway"]);

    // One that is saved, and runs.
    w.keys("escape")?;
    sends(&w, "go")?;
    w.to_list()?;
    w.keys("delete")?;
    assert_eq!(says(&w)?, stop);
    Ok(())
}
