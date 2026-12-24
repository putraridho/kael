//! What the person set, tried: that it stays as they set it, that the keys and the commands for it
//! do what they say, and the first window.

use gpui::{px, Result};
use turnout_core::application::{Command, Provider, Steer, SteerPart, Update};
use turnout_core::domain::session::{Check, Effort, Mode, Pick};

use super::{chat, turns, Tried};
use crate::settings::Page;
use crate::theme::TextSize;
use crate::window::{Centre, Menu};

/// What the terminal left: a model, an effort, no helpers, and a check of the person's own.
fn terminals() -> Steer {
    Steer {
        mode: Mode::Edit,
        pick: Pick::Provider("claude".into()),
        effort: Effort::Medium,
        orchestrate: false,
        reasoning: true,
        check: Check::Command("npm test".into()),
    }
}

/// What the `n`th engine was told to keep.
fn kept(w: &Tried, n: usize) -> Vec<(SteerPart, Steer)> {
    let engines = w.engines.borrow();
    let told = engines.get(n).map(|e| e.told.iter()).into_iter().flatten();
    told.filter_map(|c| match c {
        Command::Keep { steer, choice, .. } => Some((*choice, steer.clone())),
        _ => None,
    })
    .collect()
}

/// How often the `n`th engine was told something that `is` says yes to.
fn told(w: &Tried, n: usize, is: impl Fn(&Command) -> bool) -> usize {
    w.engines.borrow().get(n).map_or(0, |e| e.told.iter().filter(|c| is(c)).count())
}

fn ai(id: &str, name: &str) -> Provider {
    Provider {
        id: id.into(),
        name: name.into(),
        ready: true,
        detail: String::new(),
        back_ms: None,
        guess: false,
        set_up: true,
        off: false,
        sign_in: None,
    }
}

#[test]
fn a_mode_picked_in_an_old_chat_keeps_nothing_else_of_it() -> Result<()> {
    let w = Tried::with(vec![chat("Old", "/w/repo", 5, turns(1, "done"))])?;
    w.says(0, Update::Steer { steer: terminals(), keeps: 0 });
    w.click(w.row("Old")?);
    let engine = w.newest_engine();
    // As it was used last, before the terminal's choices.
    w.look(|w, _, _| {
        w.session.effort = Effort::Default;
        w.session.pick = Pick::Auto;
        w.session.check = Check::Auto;
    })?;
    w.look(|w, _, cx| w.pick_mode(Mode::Plan, cx))?;
    assert_eq!(kept(&w, engine).into_iter().map(|(part, _)| part).collect::<Vec<_>>(), [SteerPart::Mode]);
    w.keys("ctrl-n")?;
    let new = w.look(|w, _, _| w.steer())?;
    assert_eq!(new, Steer { mode: Mode::Plan, ..terminals() }, "a new chat has the terminal's, in the mode picked");
    Ok(())
}

#[test]
fn a_check_of_ones_own_stays_to_be_picked_and_can_be_typed() -> Result<()> {
    let w = Tried::with(vec![])?;
    let engine = w.newest_engine();
    w.says(engine, Update::Steer { steer: terminals(), keeps: 0 });
    w.look(|w, _, cx| w.pick_check(Check::Auto, cx))?;
    assert_eq!(w.look(|w, _, _| (w.session.check.clone(), w.own_check.clone()))?, (Check::Auto, Some("npm test".into())));
    w.types("/verify cargo test -q");
    w.keys("enter")?;
    let last = kept(&w, engine).pop();
    assert!(last.is_some_and(|(part, steer)| part == SteerPart::Check && steer.check == Check::Command("cargo test -q".into())));
    w.look(|w, _, cx| w.pick_check(Check::Off, cx))?;
    assert_eq!(w.look(|w, _, _| w.own_check.clone())?.as_deref(), Some("cargo test -q"));
    w.types("/verify");
    w.keys("enter")?;
    assert_eq!(w.look(|w, _, _| w.menu.clone())?, Some(Menu::Check));
    Ok(())
}

#[test]
fn the_menu_of_checks_takes_the_keys_and_nothing_is_sent() -> Result<()> {
    let w = Tried::with(vec![])?;
    let engine = w.newest_engine();
    w.types("an old message");
    w.keys("enter")?;
    let sent = || told(&w, engine, |c| matches!(c, Command::Send { .. }));
    assert_eq!(sent(), 1);
    w.look(|w, _, cx| w.pick_check(Check::Auto, cx))?;
    w.types("/verify");
    w.keys("enter")?;
    let lit = || w.look(|w, _, _| (w.menu.clone(), w.check_lit));
    assert_eq!(lit()?, (Some(Menu::Check), Some(0)), "the one that is on");
    w.keys("up")?;
    assert_eq!((lit()?.1, w.typed()?), (Some(0), String::new()), "no older message comes up");
    w.keys("down enter")?;
    assert_eq!(w.look(|w, _, _| (w.menu.clone(), w.session.check.clone()))?, (None, Check::Off));
    w.types("/verify");
    w.keys("enter end enter")?;
    assert_eq!(w.typed()?, "/verify ", "typing one of one's own");
    assert_eq!(sent(), 1);
    w.look(|w, _, _| w.menu = Some(Menu::Session))?;
    w.keys("up enter")?;
    assert_eq!((sent(), w.typed()?), (1, "/verify ".to_owned()));
    assert_eq!(lit()?.0, None);
    Ok(())
}

#[test]
fn what_is_typed_over_the_menu_of_checks_picks_none() -> Result<()> {
    let w = Tried::with(vec![])?;
    w.types("/verify");
    w.keys("enter")?;
    let now = || w.look(|w, _, _| (w.menu.clone(), w.session.check.clone()));
    assert_eq!(now()?, (Some(Menu::Check), Check::Auto));
    w.keys("down")?;
    w.types("fix it");
    assert_eq!((w.typed()?, now()?), ("fix it".to_owned(), (None, Check::Auto)));
    w.look(|w, _, _| w.menu = Some(Menu::Check))?;
    w.keys("ctrl-,")?;
    w.pass(50);
    assert_eq!(w.look(|w, _, _| (w.centre, w.menu.clone()))?, (Centre::Settings, None));
    Ok(())
}

#[test]
fn a_usual_check_is_not_lost_by_a_pick_in_an_older_chat() -> Result<()> {
    let w = Tried::with(vec![chat("Old", "/w/repo", 5, turns(1, "done"))])?;
    w.says(0, Update::Steer { steer: terminals(), keeps: 0 });
    w.click(w.row("Old")?);
    w.look(|w, _, cx| {
        w.session.check = Check::Command("make".into());
        w.pick_check(Check::Auto, cx);
    })?;
    assert_eq!(w.look(|w, _, _| w.own_check.clone())?.as_deref(), Some("npm test"));
    Ok(())
}

#[test]
fn a_sign_in_is_looked_at_until_it_is_there() -> Result<()> {
    let w = Tried::with(vec![])?;
    let engine = w.newest_engine();
    let looks = || told(&w, engine, |c| matches!(c, Command::LookAgain));
    let need = |id: &str, name: &str| Provider { ready: false, set_up: false, sign_in: Some("x login"), ..ai(id, name) };
    let back = |all: Vec<Provider>| -> Result<()> {
        w.look(|w, _, cx| w.back_from_signing_in(cx))?;
        w.says(engine, Update::Providers(all));
        Ok(())
    };
    w.look(|w, _, _| w.signing_in = Some(crate::ais::SigningIn { id: "codex".into(), looks: 5 }))?;
    back(vec![need("codex", "Codex"), need("grok", "Grok")])?;
    assert_eq!(looks(), 1);
    back(vec![ai("codex", "Codex"), need("grok", "Grok")])?;
    assert_eq!(looks(), 2);
    back(vec![ai("codex", "Codex"), need("grok", "Grok")])?;
    assert_eq!(looks(), 2, "Grok was not the one");
    Ok(())
}

#[test]
fn the_message_box_has_its_keys_and_passes_on_those_it_has_no_use_for() -> Result<()> {
    let w = Tried::with(vec![chat("Long", "/w/repo", 5, turns(12, &"a line\n\n".repeat(30)))])?;
    w.click(w.row("Long")?);
    w.pass(400);
    let clip = |w: &Tried| w.look(|_, _, cx| cx.read_from_clipboard().and_then(|c| c.text()));
    let at = |w: &Tried| w.look(|w, _, _| w.scroll.y());
    let most = |w: &Tried| w.look(|w, _, _| w.scroll.most());
    let end = at(&w)?;
    w.types("brown fox");
    w.keys("ctrl-a ctrl-c")?;
    assert_eq!(clip(&w)?.as_deref(), Some("brown fox"));
    w.keys("home")?;
    w.types("quick ");
    w.keys("end")?;
    w.types(" jumps");
    assert_eq!(w.typed()?, "quick brown fox jumps");
    assert_eq!(at(&w)?, end, "the chat stayed where it was");
    // With nothing typed they are the chat's.
    w.keys("ctrl-a backspace home")?;
    w.pass(400);
    assert!(at(&w)? > end + 1_000.0, "to its start");
    w.keys("end")?;
    w.pass(400);
    assert!((at(&w)? + most(&w)?).abs() < 1.0, "to its end");
    Ok(())
}

#[test]
fn the_terminals_commands_go_to_their_settings_and_never_to_the_ai() -> Result<()> {
    let w = Tried::with(vec![])?;
    let engine = w.newest_engine();
    w.says(engine, Update::Ready { came: Vec::new(), context: None });
    w.says(engine, Update::Providers(vec![ai("claude", "Claude"), ai("codex", "Codex")]));
    for (typed, page) in [("/privacy local-only on", Page::Permissions), ("/permissions", Page::Permissions)] {
        w.types(typed);
        w.keys("enter")?;
        assert_eq!(w.look(|w, _, _| (w.centre, w.settings_page))?, (Centre::Settings, page), "{typed}");
        w.keys("escape")?;
        assert_eq!(w.typed()?, "");
    }
    for typed in ["/provider off", "/mcp add x", "/providers nobody off"] {
        w.types(typed);
        w.keys("enter")?;
        assert_eq!(w.typed()?, typed, "it stays, with why");
        w.keys("ctrl-a backspace")?;
    }
    w.types("/providers Codex off");
    w.keys("enter")?;
    let off = |c: &Command| matches!(c, Command::Switch { provider, on: false } if provider == "codex");
    assert_eq!(told(&w, engine, off), 1);
    assert_eq!(told(&w, engine, |c| matches!(c, Command::Send { .. })), 0);
    Ok(())
}

/// Gives the keyboard to the button kept as `id`, and whether there is one.
fn focus(w: &Tried, id: &'static str) -> Result<bool> {
    w.look(|w, window, cx| {
        let handle = w.tab_handles.borrow().get(&id.into()).cloned();
        handle.map(|h| window.focus(&h, cx)).is_some()
    })
}

#[test]
fn an_ai_that_is_off_can_be_turned_on_where_it_is_listed() -> Result<()> {
    let w = Tried::with(vec![])?;
    let engine = w.newest_engine();
    let off = Provider { ready: false, off: true, detail: "turned off".into(), ..ai("codex", "Codex") };
    let one_off = || Update::Providers(vec![ai("claude", "Claude"), off.clone()]);
    w.says(engine, one_off());
    w.pass(100);
    w.keys("tab")?;
    assert!(!focus(&w, "new-chat-help-tab-claude")?, "nothing to do about one that is ready");
    assert!(focus(&w, "new-chat-help-tab-codex")?);
    w.keys("enter")?;
    let on = |c: &Command| matches!(c, Command::Switch { provider, on: true } if provider == "codex");
    assert_eq!(told(&w, engine, on), 1);
    // The button goes with what it was for, and typing is for the message box again.
    w.says(engine, Update::Providers(vec![ai("claude", "Claude"), ai("codex", "Codex")]));
    w.pass(100);
    w.says(engine, one_off());
    // It is there in Details too, and is asked again on the way.
    w.types("/providers");
    w.keys("enter")?;
    w.pass(100);
    assert!(focus(&w, "models-help-tab-codex")?);
    assert_eq!(told(&w, engine, |c| matches!(c, Command::LookAgain)), 1);
    Ok(())
}

#[test]
fn the_first_window_hears_its_keys_and_shows_the_way_in_at_any_height() -> Result<()> {
    for (wide, tall, size) in [(1280.0, 820.0, TextSize::Default), (640.0, 600.0, TextSize::Larger)] {
        let w = Tried::with(vec![])?;
        let engine = w.newest_engine();
        w.screen.resizes(wide, tall);
        let missing = |id: &str| Provider { ready: false, set_up: false, detail: "not found on PATH".into(), ..ai(id, id) };
        let mut all: Vec<_> = ["claude", "deepseek", "grok", "antigravity"].map(missing).into();
        all.push(Provider { sign_in: Some("codex login"), ..missing("codex") });
        w.says(engine, Update::Providers(all.clone()));
        w.look(|w, window, cx| {
            w.welcome = true;
            // As at the start, when the message box isn't drawn yet.
            window.focus(&gpui::Focusable::focus_handle(w.composer.read(cx), cx), cx);
            w.set_text_size(size, cx);
        })?;
        w.pass(200);
        assert!(focus(&w, "welcome-help-tab-codex")?, "it can be signed in to");
        assert!(focus(&w, "welcome-look-again-tab")?);
        w.keys("enter")?;
        assert_eq!(told(&w, engine, |c| matches!(c, Command::LookAgain)), 1);
        w.keys("enter")?;
        assert_eq!(told(&w, engine, |c| matches!(c, Command::LookAgain)), 1, "they are being asked");
        all[4] = ai("codex", "Codex");
        w.says(engine, Update::Providers(all));
        assert!(!w.look(|w, _, _| w.asking_ais)?);
        // The page scrolls over the bar with the way in, which is always in sight.
        let under = w.look(|w, _, _| w.settings_scroll.bounds().bottom())?;
        assert!(under < px(tall - 30.0), "{under:?} of {tall}");
        w.look(|w, window, cx| window.focus(&gpui::Focusable::focus_handle(w, cx), cx))?;
        w.keys("ctrl-, enter")?;
        assert_eq!(w.look(|w, _, _| (w.welcome, w.centre))?, (false, Centre::Conversation));
        w.types("hi");
        assert_eq!(w.typed()?, "hi");
    }
    Ok(())
}
