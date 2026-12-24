//! Where the keyboard is, tried: after a command, and when what had it goes or is hidden.

use gpui::Result;
use turnout_core::domain::motion::Motion;

use super::commands::{run, types_a_message};
use super::palette::some;
use super::Tried;
use crate::panel::View;
use crate::window::Centre;

#[test]
fn after_a_command_typing_is_in_the_message_box_wherever_it_was_before() -> Result<()> {
    for from in ["message", "list", "row rename", "title", "button", "settings", "settings by mouse", "changes", "archived"] {
        for command in ["copy", "cost", "helpers", "pin", "why", "theme", "sessions", "details"] {
            let w = Tried::with(some())?;
            w.click(w.row("Port the gateway")?);
            w.look(|w, _, _| w.session.spent.turns = 1)?;
            match from {
                "list" => w.to_list()?,
                "row rename" => {
                    w.to_list()?;
                    w.keys("f2")?;
                }
                "title" => w.look(|w, window, cx| w.start_rename(window, cx))?,
                "button" => w.keys("tab")?,
                "settings" => w.keys("ctrl-,")?,
                "settings by mouse" => {
                    w.keys("ctrl-,")?;
                    w.click(w.middle());
                }
                "changes" => w.look(|w, _, cx| w.show_changes(cx))?,
                "archived" => {
                    w.look(|w, _, cx| w.show_archived(cx))?;
                    w.to_list()?;
                }
                _ => {}
            }
            w.settle();
            let settings = w.look(|w, _, _| w.centre == Centre::Settings)?;
            if settings && matches!(command, "sessions" | "details") {
                continue;
            }
            run(&w, command)?;
            if w.look(|w, _, _| w.centre)? == Centre::Conversation {
                types_a_message(&w, &format!("{command} from {from}"))?;
            } else {
                // A page of its own stays, and Esc still leads back to the message box.
                w.keys("escape")?;
                types_a_message(&w, &format!("{command} from {from}, then Esc"))?;
            }
        }
    }
    Ok(())
}

#[test]
fn a_page_that_goes_away_keeps_no_keyboard() -> Result<()> {
    let w = Tried::with(some())?;
    // Given back to Settings, then left without Esc.
    w.keys("ctrl-, ctrl-k escape ctrl-,")?;
    types_a_message(&w, "Settings by its key")?;
    for by_mouse in [false, true] {
        w.look(|w, _, cx| w.show_changes(cx))?;
        w.settle();
        w.keys("ctrl-k")?;
        if by_mouse {
            w.click(gpui::point(gpui::px(60.0), gpui::px(700.0)));
        } else {
            w.keys("escape")?;
        }
        w.look(|w, _, cx| {
            w.centre = Centre::Conversation;
            cx.notify();
        })?;
        w.settle();
        types_a_message(&w, "Changes")?;
    }
    w.look(|w, _, cx| w.show_archived(cx))?;
    w.to_list()?;
    w.keys("ctrl-k escape")?;
    assert_eq!(w.keyboard_on()?, "list");
    run(&w, "hide the sessions panel")?;
    types_a_message(&w, "Archived")
}

/// Every way the panel of chats is hidden.
fn hides(w: &Tried, how: &str) -> Result<()> {
    match how {
        "its button" => {
            let at = w.look(|w, _, _| w.panel.width)?;
            w.click(gpui::point(gpui::px(at - 20.0), gpui::px(66.0)));
        }
        "the bar's button" => w.click(gpui::point(gpui::px(24.0), gpui::px(22.0))),
        "a command" => run(w, "hide the sessions panel")?,
        "a narrow window" => w.screen.widen(900.0),
        // As anything written later may do it.
        _ => w.look(|w, _, cx| {
            w.left_open = false;
            cx.notify();
        })?,
    }
    w.settle();
    Ok(())
}

#[test]
fn a_hidden_panel_hears_no_key() -> Result<()> {
    for how in ["its button", "the bar's button", "a command", "a narrow window", "by hand"] {
        for held in ["the list", "a rename", "the question", "behind cmd-k"] {
            if held == "behind cmd-k" && !matches!(how, "a narrow window" | "by hand") {
                continue;
            }
            let w = Tried::with(some())?;
            w.to_list()?;
            w.keys("down")?;
            match held {
                "a rename" => w.keys("f2")?,
                "the question" => w.keys("delete")?,
                "behind cmd-k" => w.keys("ctrl-k")?,
                _ => {}
            }
            hides(&w, how)?;
            if held == "behind cmd-k" {
                w.keys("escape")?;
            }
            let what = format!("{held}, hidden by {how}");
            assert!(!w.look(|w, _, _| w.sessions_shown())?, "{what}");
            w.keys("down delete left enter ctrl-a delete enter")?;
            w.pass(300);
            assert_eq!(w.saved.rows(false).len(), 4, "{what}: nothing is deleted unseen");
            assert!(w.look(|w, _, _| w.panel.picked.is_empty())?, "{what}");
            types_a_message(&w, &what)?;
            // Tab goes round without it.
            for _ in 0..3 {
                w.keys("tab")?;
                assert_eq!(w.keyboard_on()?, "elsewhere", "{what}");
            }
        }
    }
    Ok(())
}

#[test]
fn a_panel_on_its_way_out_has_let_go_of_the_keyboard() -> Result<()> {
    let w = Tried::moving(some(), Motion::Full)?;
    w.to_list()?;
    w.look(|w, _, cx| w.flip_sessions(cx))?;
    w.keys("down delete")?;
    assert!(w.look(|w, _, _| w.panel.bar.is_none())?);
    assert_eq!(w.keyboard_on()?, "message");
    Ok(())
}

#[test]
fn a_command_that_opens_something_has_the_keyboard_in_it() -> Result<()> {
    let w = Tried::with(some())?;
    w.click(w.row("Port the gateway")?);
    run(&w, "archived chats")?;
    w.pass(100);
    assert_eq!((w.keyboard_on()?, w.lines()?), ("list", vec!["Zebra crossing".to_owned()]));
    // From a panel that is hidden and from Settings too.
    run(&w, "hide the sessions panel")?;
    w.keys("ctrl-,")?;
    run(&w, "archived")?;
    assert!(w.look(|w, _, _| w.sessions_shown() && w.centre == Centre::Conversation)?);
    assert_eq!(w.keyboard_on()?, "list");
    w.keys("escape")?;
    assert!(w.look(|w, _, _| w.panel.view == View::Chats)?);

    run(&w, "pin a model")?;
    assert!(w.look(|w, _, _| w.steering().is_some())?);
    w.keys("escape escape")?;
    types_a_message(&w, "a menu")
}

#[test]
fn a_command_leads_to_the_open_chat_in_the_list() -> Result<()> {
    let w = Tried::with(some())?;
    let on = |w: &Tried| w.look(|w, _, _| w.keyed_line().and_then(|l| Some(l.chat()?.title.clone())));
    let first = |w: &Tried| w.look(|w, _, _| w.keyed_line().map(|l| l.id()) == w.panel.chats.lines.first().map(|l| l.id()));
    // The empty chat on screen has no row.
    run(&w, "go to the sessions list")?;
    assert_eq!((w.keyboard_on()?, first(&w)?), ("list", true));
    w.click(w.row("Port the lexer")?);
    for from in ["message", "hidden", "settings", "archived", "elsewhere in it"] {
        match from {
            "hidden" => run(&w, "hide the sessions panel")?,
            "settings" => w.keys("ctrl-,")?,
            "archived" => w.look(|w, _, cx| w.show_archived(cx))?,
            "elsewhere in it" => {
                w.to_list()?;
                w.keys("home")?;
            }
            _ => {}
        }
        w.settle();
        run(&w, "go to")?;
        assert_eq!((w.keyboard_on()?, on(&w)?.as_deref()), ("list", Some("Port the lexer")), "{from}");
        w.keys("escape")?;
        types_a_message(&w, from)?;
    }
    for word in ["list", "sidebar", "panel"] {
        let rows = super::palette::search(&w, word)?;
        assert!(rows.iter().any(|r| r.ends_with("/sessions list")), "{word}: {rows:?}");
        w.keys("escape")?;
    }
    Ok(())
}

#[test]
fn tab_reaches_every_choice_in_settings() -> Result<()> {
    let mut reached = std::collections::BTreeSet::new();
    for stop in 1..=28 {
        let w = Tried::with(some())?;
        w.keys("ctrl-,")?;
        w.look(|w, _, _| w.settings_page = crate::settings::Page::Appearance)?;
        let look = |w: &Tried| {
            w.look(|w, _, cx| {
                let t = crate::window::Workspace::t(cx);
                [
                    ("page", format!("{:?}", w.settings_page)),
                    ("size", format!("{:?}", t.size)),
                    ("theme", format!("{:?}", t.theme)),
                    ("spacing", format!("{}", t.compact)),
                    ("motion", format!("{:?}", t.motion)),
                ]
            })
        };
        let was = look(&w)?;
        for _ in 0..stop {
            w.keys("tab")?;
        }
        w.keys("space")?;
        for (was, now) in was.into_iter().zip(look(&w)?).filter(|(was, now)| was != now) {
            reached.insert(format!("{} {}", was.0, now.1));
        }
    }
    let kinds = |kind: &str| reached.iter().filter(|r| r.starts_with(kind)).count();
    let all = ["page", "size", "theme", "spacing", "motion"].map(kinds);
    assert_eq!(all, [6, 3, 2, 1, 2], "all but the one that is on: {reached:?}");
    Ok(())
}

#[test]
fn delete_asks_where_it_always_does_and_gives_the_typing_back() -> Result<()> {
    let w = Tried::with(some())?;
    w.click(w.row("Port the gateway")?);
    run(&w, "hide the sessions panel")?;
    run(&w, "delete")?;
    assert_eq!((w.keyboard_on()?, w.saved.rows(false).len()), ("keep", 4));
    w.keys("enter")?;
    types_a_message(&w, "Keep")?;
    assert_eq!(w.saved.rows(false).len(), 4);
    run(&w, "delete this chat")?;
    w.keys("left enter")?;
    w.pass(100);
    assert!(!w.saved.rows(false).iter().any(|r| r.title == "Port the gateway"));
    types_a_message(&w, "Delete")?;
    // Asked for in the list, the keyboard stays there.
    w.to_list()?;
    w.keys("down delete enter")?;
    assert_eq!(w.keyboard_on()?, "list");
    Ok(())
}
