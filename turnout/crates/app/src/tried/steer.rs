//! The message box's one button, a card's keys and a held key, with several chats, tried.

use gpui::{Keystroke, Result};
use turnout_core::application::{Command, Provider, Steer, SteerPart, Update};
use turnout_core::domain::asks::Approval;
use turnout_core::domain::limit::Limit;
use turnout_core::domain::session::{Effort, Mode, Pick};
use turnout_core::domain::steer_menu::Spot;
use turnout_core::domain::transcript::{TurnEnd, TurnEvent};

use super::{chat, turns, Tried};

/// One and Two, saved, with One on screen.
fn two() -> Result<Tried> {
    let w = Tried::with(vec![
        chat("One", "/w/repo", 5, turns(1, "first")),
        chat("Two", "/w/repo", 6, turns(1, "second")),
    ])?;
    w.click(w.row("One")?);
    Ok(w)
}

/// Starts a turn in the chat on screen, whose engine is the `n`th.
fn runs(w: &Tried, n: usize) -> Result<()> {
    w.says(n, Update::Ready {
        came: Vec::new(),
        context: None,
    });
    w.types("go");
    w.keys("enter")
}

fn asks(w: &Tried, n: usize, id: u64, command: &str) {
    w.says(n, Update::Approval(Approval {
        id,
        tool: "Bash".into(),
        summary: command.into(),
        ..Approval::default()
    }));
}

/// The approvals the `n`th engine was given an answer to.
fn answered(w: &Tried, n: usize) -> Vec<u64> {
    let engines = w.engines.borrow();
    let told = engines.get(n).map(|e| e.told.iter()).into_iter().flatten();
    told.filter_map(|c| match c {
        Command::Approve { id, .. } => Some(*id),
        _ => None,
    })
    .collect()
}

/// The modes the `n`th engine was told to keep, with their numbers.
fn kept(w: &Tried, n: usize) -> Vec<(Mode, u64)> {
    let engines = w.engines.borrow();
    let told = engines.get(n).map(|e| e.told.iter()).into_iter().flatten();
    told.filter_map(|c| match c {
        Command::Keep { steer, choice: SteerPart::Mode, keeps } => Some((steer.mode, *keeps)),
        _ => None,
    })
    .collect()
}

fn mode(w: &Tried) -> Result<Mode> {
    w.look(|w, _, _| w.session.mode)
}

/// Opens the menu with a click on its button.
fn opens(w: &Tried) -> Result<()> {
    let button = w.look(|w, _, _| w.steer_view.button.get().center())?;
    w.click(button);
    assert!(menu_open(w)?);
    Ok(())
}

fn menu_open(w: &Tried) -> Result<bool> {
    w.look(|w, _, _| w.steering().is_some())
}

/// Picks `mode` in the menu, by its keys, and shuts it.
fn picks(w: &Tried, mode: Mode) -> Result<()> {
    w.look(|w, window, cx| w.open_steer(|menu| menu.on(Spot::Mode(mode)), window, cx))?;
    w.settle();
    w.keys("enter escape")?;
    assert!(!menu_open(w)?);
    Ok(())
}

/// Says to the window, as the `n`th engine, that something else kept `mode`, when the window's
/// own choice kept last was its `keeps`th.
fn terminal_keeps(w: &Tried, n: usize, mode: Mode, keeps: u64) {
    let steer = Steer {
        mode,
        ..Steer::default()
    };
    w.says(n, Update::Steer { steer, keeps });
}

/// The modes the `n`th engine was told the person picked.
fn told_modes(w: &Tried, n: usize) -> Vec<Mode> {
    let engines = w.engines.borrow();
    let told = engines.get(n).map(|e| e.told.iter()).into_iter().flatten();
    told.filter_map(|c| match c {
        Command::Mode(mode) => Some(*mode),
        _ => None,
    })
    .collect()
}

/// The mode the `n`th engine was told its chat opens in.
fn opened_in(w: &Tried, n: usize) -> Option<Mode> {
    let engines = w.engines.borrow();
    engines.get(n)?.told.iter().find_map(|c| match c {
        Command::Open { mode, .. } => Some(*mode),
        _ => None,
    })
}

#[test]
fn a_mode_picked_while_a_turn_runs_reaches_that_turn() -> Result<()> {
    let w = two()?;
    let one = w.newest_engine();
    runs(&w, one)?;
    picks(&w, Mode::Ask)?;
    picks(&w, Mode::Auto)?;
    assert_eq!(told_modes(&w, one), [Mode::Ask, Mode::Auto]);
    w.look(|w, _, cx| {
        w.session.effort = Effort::High;
        w.keep_steer(SteerPart::Effort, cx);
    })?;
    assert_eq!(told_modes(&w, one).len(), 2, "an effort is no mode");
    Ok(())
}

#[test]
fn a_projects_limit_takes_a_chat_out_of_its_mode_and_leaves_the_usual_one() -> Result<()> {
    let w = two()?;
    let one = w.newest_engine();
    picks(&w, Mode::Auto)?;
    let limit = Limit { most: Mode::Ask, file: ".kael/team.json".into(), broken: None };
    w.says(one, Update::Limit(Some(limit)));
    assert_eq!(mode(&w)?, Mode::Ask);
    assert!(w.look(|w, _, _| w.notice.take())?.is_some_and(|n| n.contains("no more than Ask")));
    picks(&w, Mode::Auto)?;
    assert_eq!(mode(&w)?, Mode::Ask, "it can't be picked");
    assert!(w.look(|w, _, _| w.notice.take())?.is_some());
    assert_eq!(told_modes(&w, one), [Mode::Auto], "nor does the engine hear of it");
    w.look(|w, _, cx| {
        w.session.effort = Effort::High;
        w.keep_steer(SteerPart::Effort, cx);
    })?;
    assert_eq!(kept(&w, one).last().map(|(mode, _)| *mode), Some(Mode::Auto), "other projects keep it");
    picks(&w, Mode::Plan)?;
    assert_eq!(kept(&w, one).last().map(|(mode, _)| *mode), Some(Mode::Plan), "a pick counts");
    Ok(())
}

#[test]
fn a_chat_opens_in_the_mode_it_was_saved_in_last() -> Result<()> {
    let folder = std::env::temp_dir().join(format!("turnout-left-in-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    let w = many(&folder.join("chats.json"))?;
    picks(&w, Mode::Auto)?;
    let mut left = chat("Left", "/w/repo", 0, turns(1, "a"));
    left.mode = Some(Mode::Ask);
    w.saved.chats().push(left);
    goes_to(&w, "Left")?;
    let engine = w.newest_engine();
    assert_eq!((mode(&w)?, opened_in(&w, engine)), (Mode::Ask, Some(Mode::Ask)));
    picks(&w, Mode::Plan)?;
    lets_go_of(&w, "Left")?;
    for chat in w.saved.chats().iter_mut().filter(|c| c.row.title == "Left") {
        chat.mode = Some(Mode::Auto);
    }
    w.look(|w, _, cx| w.open("/w/repo".into(), Some("Left".into()), cx))?;
    w.settle();
    assert_eq!(mode(&w)?, Mode::Auto, "the terminal had it since");
    let _ = std::fs::remove_dir_all(&folder);
    Ok(())
}

#[test]
fn a_menu_left_open_is_shut_by_a_switch_and_its_picks_stay_in_their_chat() -> Result<()> {
    let w = two()?;
    picks(&w, Mode::Plan)?;
    opens(&w)?;
    // The store was slow to read Two: it comes while the menu is open over One.
    w.look(|w, _, cx| w.open("/w/repo".into(), Some("Two".into()), cx))?;
    w.settle();
    assert_eq!(w.on_screen()?, "Two");
    assert!(!menu_open(&w)?);
    w.keys("down enter")?;
    let both = |w: &Tried| -> Result<_> { Ok((mode(w)?, w.typed()?)) };
    assert_eq!(both(&w)?, (Mode::Plan, String::new()), "the keys pick nothing");
    picks(&w, Mode::Auto)?;
    opens(&w)?;
    let one = w.look(|w, _, _| w.chat_of("One"))?;
    w.look(|w, _, cx| one.map(|one| w.show_chat(one, cx)))?;
    w.settle();
    assert_eq!((w.on_screen()?.as_str(), menu_open(&w)?), ("One", false));
    assert_eq!(mode(&w)?, Mode::Plan, "One has its own");
    // The one on screen goes, with the menu open over it.
    opens(&w)?;
    w.look(|w, _, cx| w.forget_chat("One", cx))?;
    w.settle();
    assert_eq!((mode(&w)?, menu_open(&w)?), (Mode::Auto, false), "a new chat has the last pick");
    Ok(())
}

#[test]
fn what_a_chat_behind_says_leaves_the_open_menu_as_it_is() -> Result<()> {
    let w = two()?;
    let one = w.newest_engine();
    runs(&w, one)?;
    w.look(|w, _, _| w.session.pick = Pick::Provider("grok".into()))?;
    w.click(w.row("Two")?);
    let two = w.newest_engine();
    w.look(|w, _, _| w.session.pick = Pick::Provider("codex".into()))?;
    opens(&w)?;
    let provider = |id: &str, ready| Provider {
        id: id.into(),
        name: id.into(),
        ready,
        detail: String::new(),
        back_ms: None,
        guess: false,
        set_up: ready,
        off: false,
        sign_in: None,
    };
    let all = vec![provider("claude", true), provider("codex", false), provider("grok", false)];
    w.says(two, Update::Providers(Vec::new()));
    w.says(two, Update::Providers(all));
    // The one behind may use other AIs, in its folder: that is its own list.
    w.says(one, Update::Providers(Vec::new()));
    w.says(one, Update::Providers(vec![provider("claude", false), provider("grok", true)]));
    asks(&w, one, 7, "ls");
    w.says(one, Update::Turn(TurnEvent::Ended(TurnEnd::Done)));
    let rows = w.look(|w, _, _| w.steering().map(|menu| menu.rows.clone()))?;
    let listed = [
        Spot::AutoModel,
        Spot::Provider("claude".into()),
        // Not ready, but picked in the chat on screen.
        Spot::Provider("codex".into()),
        Spot::Effort,
        Spot::Helpers,
        Spot::Attach,
    ];
    assert_eq!(rows.as_deref(), Some(&listed[..]));
    let ready = |w: &Tried| w.look(|w, _, _| w.providers.iter().filter(|p| p.ready).map(|p| p.id.clone()).collect::<Vec<_>>());
    assert_eq!(ready(&w)?, ["claude"]);
    let id = w.look(|w, _, _| w.chat_of("One"))?;
    w.look(|w, _, cx| id.map(|id| w.show_chat(id, cx)))?;
    w.settle();
    assert_eq!(ready(&w)?, ["grok"], "each chat has its own");
    Ok(())
}

#[test]
fn an_older_choice_never_undoes_a_pick_in_any_chat() -> Result<()> {
    let w = two()?;
    let one = w.newest_engine();
    w.click(w.row("Two")?);
    let two = w.newest_engine();
    picks(&w, Mode::Plan)?;
    w.click(w.row("One")?);
    picks(&w, Mode::Edit)?;
    assert_eq!((kept(&w, two), kept(&w, one)), (vec![(Mode::Plan, 1)], vec![(Mode::Edit, 2)]));
    // Read before either pick was written, or between the two.
    terminal_keeps(&w, one, Mode::Ask, 0);
    terminal_keeps(&w, two, Mode::Auto, 1);
    assert_eq!(mode(&w)?, Mode::Edit);
    w.keys("ctrl-n")?;
    let new = w.newest_engine();
    assert!(new > two, "a new chat");
    assert_eq!(mode(&w)?, Mode::Edit, "it starts with the last pick");
    terminal_keeps(&w, new, Mode::Ask, 0);
    terminal_keeps(&w, one, Mode::Auto, 1);
    assert_eq!(mode(&w)?, Mode::Edit);
    // The terminal's own change after them all: for the new chat alone, whoever tells of it.
    terminal_keeps(&w, two, Mode::Auto, 2);
    assert_eq!(mode(&w)?, Mode::Auto);
    for (title, own) in [("One", Mode::Edit), ("Two", Mode::Plan)] {
        w.click(w.row(title)?);
        assert_eq!(mode(&w)?, own, "{title}");
    }
    Ok(())
}

/// `key`, down or repeated by the keyboard.
fn down(w: &Tried, key: &'static str) -> Result<()> {
    w.holds(Keystroke::parse(key)?);
    Ok(())
}

/// Longer than a card that just came on screen takes no answer.
fn a_moment() {
    std::thread::sleep(std::time::Duration::from_millis(320));
}

#[test]
fn a_yes_key_held_through_a_switch_answers_nothing_there() -> Result<()> {
    let w = two()?;
    let one = w.newest_engine();
    runs(&w, one)?;
    w.click(w.row("Two")?);
    let two = w.newest_engine();
    runs(&w, two)?;
    asks(&w, two, 2, "rm two");
    w.click(w.row("One")?);
    asks(&w, one, 1, "ls one");
    a_moment();
    down(&w, "ctrl-enter")?;
    assert_eq!(answered(&w, one), [1]);
    w.click(w.row("Two")?);
    for _ in 0..3 {
        a_moment();
        down(&w, "ctrl-enter")?;
    }
    assert!(answered(&w, two).is_empty(), "still the press meant for One");
    w.lets_go(Keystroke::parse("ctrl-enter")?);
    std::thread::sleep(std::time::Duration::from_millis(120));
    down(&w, "ctrl-enter")?;
    assert_eq!(answered(&w, two), [2], "pressed again, for this one");
    Ok(())
}

#[test]
fn enter_held_on_a_row_of_the_panel_sends_nothing_in_the_chat_it_opens() -> Result<()> {
    let w = two()?;
    w.types("not yet");
    w.click(w.row("Two")?);
    w.to_list()?;
    w.keys("up")?;
    down(&w, "enter")?;
    assert_eq!(w.on_screen()?, "One");
    w.look(|w, window, cx| {
        let composer = gpui::Focusable::focus_handle(w.composer.read(cx), cx);
        window.focus(&composer, cx);
    })?;
    for _ in 0..3 {
        down(&w, "enter")?;
    }
    assert_eq!(w.typed()?, "not yet");
    assert_eq!(w.look(|w, _, _| w.session.turns.iter().count())?, 1);
    Ok(())
}

#[test]
fn a_card_is_left_scrolled_where_it_was_and_the_page_keys_move_it_first() -> Result<()> {
    let w = two()?;
    let one = w.newest_engine();
    runs(&w, one)?;
    let long: String = (0..90).map(|i| format!("echo line {i}\n")).collect();
    asks(&w, one, 1, &long);
    w.pass(200);
    let at = |w: &Tried| w.look(|w, _, _| (w.card_scroll.scrolls(), w.card_scroll.handle.offset().y));
    assert_eq!(at(&w)?, (true, gpui::px(0.0)));
    w.keys("pagedown pagedown")?;
    let read_to = at(&w)?;
    assert!(read_to.1 < gpui::px(-100.0), "{read_to:?}");
    w.click(w.row("Two")?);
    let two = w.newest_engine();
    runs(&w, two)?;
    // Behind, it asks nothing new; here another card shows, from its top.
    asks(&w, two, 1, &long);
    w.pass(200);
    assert_eq!(at(&w)?, (true, gpui::px(0.0)));
    w.click(w.row("One")?);
    w.pass(200);
    assert_eq!(at(&w)?, read_to);
    Ok(())
}

/// One, Two and enough others to have the window let go of the ones opened first.
fn many(file: &std::path::Path) -> Result<Tried> {
    let more = (0..16).map(|i| chat(&format!("Other {i}"), "/w/others", 10 + i, turns(1, "a")));
    let two = ["One", "Two"].map(|title| chat(title, "/w/repo", 5, turns(1, "a")));
    let w = Tried::with(two.into_iter().chain(more).collect())?;
    w.look(|w, _, _| w.chats.choices = crate::choices::Choices::new(Some(file.to_owned())))?;
    Ok(w)
}

fn goes_to(w: &Tried, title: &str) -> Result<()> {
    let folder = if title.starts_with("Other") { "/w/others" } else { "/w/repo" };
    w.look(|w, _, cx| w.open(folder.into(), Some(title.into()), cx))?;
    w.settle();
    assert_eq!(w.on_screen()?, title);
    Ok(())
}

/// Opens so many other chats that `title` is let go of.
fn lets_go_of(w: &Tried, title: &str) -> Result<()> {
    for i in 0..16 {
        goes_to(w, &format!("Other {i}"))?;
    }
    assert!(w.look(|w, _, _| w.chat_of(title))?.is_none(), "{title} is still held");
    Ok(())
}

#[test]
fn a_chat_let_go_of_or_opened_after_a_restart_has_its_own_choices() -> Result<()> {
    let folder = std::env::temp_dir().join(format!("turnout-own-choices-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    let file = folder.join("chats.json");
    let w = many(&file)?;
    goes_to(&w, "One")?;
    picks(&w, Mode::Ask)?;
    w.look(|w, _, cx| {
        w.session.effort = Effort::High;
        w.keep_steer(SteerPart::Effort, cx);
    })?;
    goes_to(&w, "Two")?;
    assert_eq!(mode(&w)?, Mode::Ask, "nothing was ever picked in it");
    picks(&w, Mode::Auto)?;
    lets_go_of(&w, "One")?;
    assert_eq!(mode(&w)?, Mode::Auto, "opened for the first time after that pick");
    goes_to(&w, "One")?;
    assert_eq!(w.look(|w, _, _| (w.session.mode, w.session.effort))?, (Mode::Ask, Effort::High));

    // Compacted, it goes on under another key; the chat before it is still there.
    let one = w.newest_engine();
    w.says(one, Update::Compacted { turns: 1 });
    picks(&w, Mode::Plan)?;
    runs(&w, one)?;
    w.says(one, Update::Turn(TurnEvent::Ended(TurnEnd::Done)));
    w.saved.chats().push(chat("One again", "/w/repo", 0, turns(1, "a")));
    w.says(one, Update::Saved("One again".into()));
    // The window closes with all of it on its way, and another opens.
    w.look(|w, _, cx| drop(w.stop_all(cx)))?;
    drop(w);
    let w = many(&file)?;
    w.saved.chats().push(chat("One again", "/w/repo", 0, turns(1, "a")));
    picks(&w, Mode::Auto)?;
    for (title, own) in [("One", Mode::Ask), ("One again", Mode::Plan), ("Two", Mode::Auto)] {
        w.look(|w, _, cx| w.open("/w/repo".into(), Some(title.into()), cx))?;
        w.settle();
        assert_eq!(mode(&w)?, own, "{title}");
    }

    // A window beside this one.
    let beside = many(&file)?;
    goes_to(&beside, "One")?;
    picks(&beside, Mode::Edit)?;
    lets_go_of(&w, "One")?;
    goes_to(&w, "One")?;
    assert_eq!(mode(&w)?, Mode::Edit, "the last one picked for it, wherever that was");

    w.look(|w, window, cx| {
        w.ask_delete(&["One".to_owned()], window, cx);
        w.delete_chats(window, cx);
    })?;
    w.settle();
    let left = std::fs::read_to_string(&file)?;
    assert!(!left.contains("\"One\"") && left.contains("\"One again\""), "{left}");
    let _ = std::fs::remove_dir_all(&folder);
    Ok(())
}

/// Holds `key` as a keyboard does: down, and down again while the finger stays on it.
fn held(w: &Tried, key: &'static str) -> Result<()> {
    for _ in 0..5 {
        down(w, key)?;
    }
    w.lets_go(Keystroke::parse(key)?);
    // Longer than any keyboard takes between a repeat's release and its press.
    std::thread::sleep(std::time::Duration::from_millis(120));
    Ok(())
}

fn busy(w: &Tried) -> Result<bool> {
    w.look(|w, _, _| w.session.busy())
}

/// How often the `n`th engine was told to stop its turn.
fn stops(w: &Tried, n: usize) -> usize {
    let engines = w.engines.borrow();
    let told = engines.get(n).map(|e| e.told.iter()).into_iter().flatten();
    told.filter(|c| matches!(c, Command::Stop)).count()
}

#[test]
fn a_key_held_elsewhere_does_not_go_on_in_the_message_box() -> Result<()> {
    let w = two()?;
    let one = w.newest_engine();
    w.says(one, Update::Ready { came: Vec::new(), context: None });
    w.types("not yet");
    // The chat on screen, gone to in the list, and its title renamed.
    let renames = |w: &Tried| w.look(|w, window, cx| w.start_rename(window, cx));
    for from in ["list", "title"] {
        match from {
            "list" => w.to_list()?,
            _ => renames(&w)?,
        }
        w.settle();
        assert_ne!(w.keyboard_on()?, "message", "{from}");
        held(&w, "enter")?;
        assert_eq!(w.on_screen()?, "One");
        assert_eq!((w.keyboard_on()?, w.typed()?.as_str()), ("message", "not yet"), "{from}");
        assert!(!busy(&w)?, "{from}");
    }
    w.keys("enter")?;
    assert!(busy(&w)?, "pressed again, it sends");

    for from in ["ctrl-k", "list", "title"] {
        match from {
            "ctrl-k" => w.keys(from)?,
            "list" => w.to_list()?,
            _ => renames(&w)?,
        }
        w.settle();
        held(&w, "escape")?;
        assert_eq!((stops(&w, one), w.keyboard_on()?), (0, "message"), "{from}");
    }
    w.keys("escape")?;
    assert_eq!(stops(&w, one), 1, "pressed again, it stops");
    Ok(())
}

#[test]
fn enter_held_on_keep_opens_nothing_in_the_list() -> Result<()> {
    let w = two()?;
    w.to_list()?;
    w.keys("down delete")?;
    assert_eq!(w.keyboard_on()?, "keep");
    held(&w, "enter")?;
    assert_eq!((w.on_screen()?.as_str(), w.keyboard_on()?), ("One", "list"));
    Ok(())
}
