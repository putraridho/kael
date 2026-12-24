//! Text that starts with "/", tried: which words a command takes, what happens to the others, and
//! that nothing typed is lost or sent by surprise.

use gpui::{point, px, Result};
use turnout_core::application::{Canned, Command, Provider, Update};
use turnout_core::domain::asks::Approval;
use turnout_core::domain::session::{Effort, Mode, Pick};
use turnout_core::domain::transcript::{TurnEnd, TurnEvent};

use super::commands::slash;
use super::palette::some;
use super::Tried;
use crate::settings::Page;
use crate::theme::Theme;
use crate::window::{Centre, Workspace};

/// In "Port the gateway", which has three answers, with its engine ready.
fn ready() -> Result<(Tried, usize)> {
    let w = Tried::with(some())?;
    w.click(w.row("Port the gateway")?);
    let engine = w.newest_engine();
    w.says(engine, Update::Ready { came: Vec::new(), context: None });
    Ok((w, engine))
}

/// Types `text` over whatever is in the message box, and presses Enter.
fn enters(w: &Tried, text: &str) -> Result<()> {
    w.keys("ctrl-a backspace")?;
    w.types(text);
    w.keys("enter")
}

/// The messages the engine was given to send.
fn sent(w: &Tried, engine: usize) -> Vec<String> {
    let engines = w.engines.borrow();
    let texts = engines[engine].told.iter().filter_map(|c| match c {
        Command::Send { text, .. } => Some(text.clone()),
        _ => None,
    });
    texts.collect()
}

/// Whether the engine was told something that `is` says yes to.
fn told(w: &Tried, engine: usize, is: impl Fn(&Command) -> bool) -> bool {
    w.engines.borrow()[engine].told.iter().any(is)
}

/// Why Enter runs nothing, as the open menu says it.
fn why(w: &Tried) -> Result<String> {
    let said = w.look(|w, _, cx| w.commands(cx).and_then(|asked| asked.why_not))?;
    Ok(said.unwrap_or_default())
}

fn notice(w: &Tried) -> Result<String> {
    w.look(|w, _, _| w.notice.clone().unwrap_or_default())
}

fn is<R>(w: &Tried, of: impl FnOnce(&Workspace) -> R) -> Result<R> {
    w.look(|w, _, _| of(w))
}

/// The middle of the Send button.
fn send(w: &Tried) -> Result<gpui::Point<gpui::Pixels>> {
    let frame = is(w, |w| w.slash.message_box.get())?;
    Ok(point(frame.right() - px(40.0), frame.bottom() - px(26.0)))
}

#[test]
fn words_a_command_does_not_take_run_nothing_and_stay() -> Result<()> {
    let (w, engine) = ready()?;
    let shown = is(&w, |w| (w.sessions_shown(), w.details_shown()))?;
    let light = is(&w, |_| crate::theme::light())?;
    for line in [
        "/undo the last line only", "/pr 123 is broken, why?", "/pull origin main", "/summarize the readme",
        "/branch off", "/copy that", "/archive this", "/sessions parser", "/details please", "/diff a.txt",
        "/theme blue", "/orchestrate the move", "/clear the table", "/settings now", "/effort lots",
        "/mode plan the refactor", "/fork 9", "/model nothing-like-it", "/help me fix the parser",
    ] {
        enters(&w, line)?;
        assert_eq!(w.typed()?, line);
        assert!(!why(&w)?.is_empty(), "{line}: it says why");
        assert_eq!(slash(&w)?, Some(vec![]), "{line}: nothing to click either");
    }
    assert!(sent(&w, engine).is_empty());
    assert!(!is(&w, |w| w.session.busy())?);
    assert_eq!(is(&w, |w| (w.sessions_shown(), w.details_shown()))?, shown);
    assert_eq!(is(&w, |_| crate::theme::light())?, light);
    assert_eq!(is(&w, |w| (w.session.mode, w.session.effort, w.centre))?, (Mode::Ask, Effort::Default, Centre::Conversation));
    assert_eq!((w.on_screen()?.as_str(), w.saved.archived("Port the gateway")), ("Port the gateway", Some(false)));
    Ok(())
}

#[test]
fn more_lines_after_a_command_are_words_too() -> Result<()> {
    let (w, engine) = ready()?;
    w.types("/copy");
    w.keys("shift-enter shift-enter")?;
    w.types("and explain it");
    w.keys("enter")?;
    assert_eq!((w.typed()?.as_str(), notice(&w)?.as_str()), ("/copy\n\nand explain it", ""));
    assert_eq!(why(&w)?, "/copy takes no words after it.");
    assert!(sent(&w, engine).is_empty());
    // The arrows move the caret through them.
    w.keys("up")?;
    w.types("x");
    assert_eq!(w.typed()?, "/copy\nx\nand explain it");
    Ok(())
}

#[test]
fn a_command_is_set_by_the_words_after_it() -> Result<()> {
    let (w, engine) = ready()?;
    enters(&w, "/mode auto")?;
    assert_eq!((is(&w, |w| w.session.mode)?, w.typed()?.as_str()), (Mode::Auto, ""));
    enters(&w, "/mode plan")?;
    assert_eq!(is(&w, |w| w.session.mode)?, Mode::Plan);
    assert!(told(&w, engine, |c| matches!(c, Command::Mode(Mode::Plan))));
    assert_eq!(notice(&w)?, "Plan is on. Plans only, changes nothing.");
    enters(&w, "/mode plan")?;
    assert_eq!((is(&w, |w| w.session.mode)?, w.typed()?.as_str()), (Mode::Plan, ""), "again is fine");

    enters(&w, "/effort high")?;
    assert_eq!(is(&w, |w| w.session.effort)?, Effort::High);

    let helpers = |w: &Tried| is(w, |w| w.session.orchestrate);
    for (line, on) in [("/orchestrate on", true), ("/orchestrate on", true), ("/helpers off", false), ("/orchestrate off", false)] {
        enters(&w, line)?;
        assert_eq!(helpers(&w)?, on, "{line}");
    }

    let theme = |w: &Tried| w.look(|_, _, cx| Workspace::t(cx).theme);
    for (line, to) in [("/theme dark", Theme::Dark), ("/theme dark", Theme::Dark), ("/theme light", Theme::Light), ("/theme system", Theme::System)] {
        enters(&w, line)?;
        assert_eq!(theme(&w)?, to, "{line}");
    }
    assert!(sent(&w, engine).is_empty());
    Ok(())
}

#[test]
fn a_model_is_picked_by_its_name_when_it_can_be_used() -> Result<()> {
    let (w, engine) = ready()?;
    enters(&w, "/model codex")?;
    assert_eq!((w.typed()?.as_str(), why(&w)?.as_str()), ("/model codex", "Still looking for your models. Try again in a moment."));
    let provider = |id: &str, name: &str, ready: bool| Provider {
        id: id.into(),
        name: name.into(),
        ready,
        detail: String::new(),
    };
    w.says(engine, Update::Providers(vec![provider("claude", "Claude", true), provider("codex", "Codex", false)]));
    assert_eq!(why(&w)?, "Codex isn\u{2019}t set up here.", "it says so as it learns it");
    enters(&w, "/model claude")?;
    assert_eq!(is(&w, |w| w.session.pick.clone())?, Pick::Provider("claude".into()));
    enters(&w, "/model opus")?;
    assert!(matches!(is(&w, |w| w.session.pick.clone())?, Pick::Model { provider, model } if provider == "claude" && model.contains("opus")));
    enters(&w, "/model auto")?;
    assert_eq!(is(&w, |w| w.session.pick.clone())?, Pick::Auto);
    enters(&w, "/model clod")?;
    assert_eq!(is(&w, |w| w.session.pick.clone())?, Pick::Auto);
    assert!(why(&w)?.starts_with("There\u{2019}s no model called clod."));
    Ok(())
}

#[test]
fn a_mode_over_the_projects_limit_says_so_and_keeps_the_line() -> Result<()> {
    let (w, engine) = ready()?;
    let limit = turnout_core::domain::limit::Limit { most: Mode::Ask, file: "team.json".into(), broken: None };
    w.says(engine, Update::Limit(Some(limit)));
    enters(&w, "/mode auto")?;
    assert_eq!((is(&w, |w| w.session.mode)?, w.typed()?.as_str()), (Mode::Ask, "/mode auto"));
    assert_eq!(why(&w)?, "This project's team.json doesn't allow that mode.");
    Ok(())
}

#[test]
fn what_is_said_about_a_commit_or_a_summary_goes_with_it() -> Result<()> {
    let (w, engine) = ready()?;
    w.look(|w, _, _| w.diffs = None)?;
    enters(&w, "/commit only a.txt")?;
    assert!(told(&w, engine, |c| matches!(c, Command::Canned { ask: Canned::Commit, words: Some(words), .. } if words == "only a.txt")));
    assert_eq!(is(&w, |w| w.session.turns.last().map(|t| t.prompt.clone()))?.as_deref(), Some("Commit the changes: only a.txt"));
    w.says(engine, Update::Turn(TurnEvent::Ended(TurnEnd::Done)));
    enters(&w, "/compact keep the API")?;
    assert!(told(&w, engine, |c| matches!(c, Command::Compact { focus: Some(focus) } if focus == "keep the API")));
    Ok(())
}

#[test]
fn a_new_chat_starts_with_the_words_not_sent() -> Result<()> {
    let (w, engine) = ready()?;
    w.look(|w, _, _| w.attachments.push("/w/a.png".into()))?;
    enters(&w, "/new Fix the parser")?;
    assert_eq!((w.on_screen()?.as_str(), w.typed()?.as_str(), w.keyboard_on()?), ("New chat", "Fix the parser", "message"));
    assert_eq!(is(&w, |w| w.attachments.clone())?, ["/w/a.png"], "with the files that were attached");
    assert!(sent(&w, engine).is_empty() && sent(&w, w.newest_engine()).is_empty());
    w.keys("ctrl-a backspace")?;
    w.click(w.row("Port the gateway")?);
    assert_eq!((w.typed()?.as_str(), is(&w, |w| w.attachments.len())?), ("", 0));
    enters(&w, "/clear")?;
    assert_eq!((w.on_screen()?.as_str(), w.typed()?.as_str()), ("New chat", ""), "as in the terminal");
    Ok(())
}

#[test]
fn stop_stops_whatever_follows_it() -> Result<()> {
    let (w, engine) = ready()?;
    enters(&w, "go")?;
    enters(&w, "/stop use the other file")?;
    assert!(told(&w, engine, |c| matches!(c, Command::Stop)));
    assert_eq!(w.typed()?, "use the other file");
    assert_eq!(sent(&w, engine), ["go"]);
    Ok(())
}

#[test]
fn stop_is_no_answer_to_a_card() -> Result<()> {
    let (w, engine) = ready()?;
    enters(&w, "go")?;
    let card = |id| Update::Approval(Approval { id, tool: "Bash".into(), summary: "ls".into(), ..Approval::default() });
    w.says(engine, card(1));
    enters(&w, "/stop not that one")?;
    assert!(told(&w, engine, |c| matches!(c, Command::Stop)));
    assert!(!told(&w, engine, |c| matches!(c, Command::Approve { .. })));
    assert_eq!(w.typed()?, "not that one");
    Ok(())
}

#[test]
fn a_command_is_one_whether_or_not_it_can_run_now() -> Result<()> {
    let (w, engine) = ready()?;
    w.look(|w, _, _| w.diffs = None)?;
    enters(&w, "go")?;
    for line in ["/commit fix the parser", "/compact", "/compact keep it", "/request"] {
        enters(&w, line)?;
        assert_eq!((w.typed()?.as_str(), why(&w)?.as_str()), (line, "The running turn has to end first."));
    }
    enters(&w, "/undo the last line only")?;
    assert_eq!(why(&w)?, "/undo takes no words after it.", "it never will");
    assert!(is(&w, |w| w.session.queue.is_empty())?);
    assert_eq!(sent(&w, engine), ["go"]);
    Ok(())
}

#[test]
fn a_name_that_is_not_there_is_not_sent_until_esc() -> Result<()> {
    let (w, engine) = ready()?;
    for (line, says) in [
        ("/hlep", "Turnout has no /hlep. Did you mean /help?"),
        ("/xyzzy", "Turnout has no /xyzzy."),
        ("/xyzzy now", "Turnout has no /xyzzy."),
        ("/mod plan", "Turnout has no /mod. Did you mean /mode?"),
        ("/plan the move", "Turnout has no /plan. Did you mean /mode plan?"),
    ] {
        enters(&w, line)?;
        assert_eq!((w.typed()?.as_str(), why(&w)?.as_str()), (line, says));
    }
    assert!(why_with_panel(&w, "/delete")?.contains("is only in"));
    assert!(sent(&w, engine).is_empty());
    // The person's own command for Claude, say.
    w.keys("ctrl-a backspace")?;
    w.types("/greet Bob");
    w.keys("escape enter")?;
    assert_eq!((sent(&w, engine), w.typed()?.as_str()), (vec!["/greet Bob".to_owned()], ""));
    Ok(())
}

fn why_with_panel(w: &Tried, line: &str) -> Result<String> {
    enters(w, line)?;
    why(w)
}

#[test]
fn a_path_is_a_message() -> Result<()> {
    let (w, engine) = ready()?;
    w.types("/etc/hosts is wrong");
    assert_eq!(slash(&w)?, None);
    w.keys("enter")?;
    assert_eq!(sent(&w, engine), ["/etc/hosts is wrong"]);
    Ok(())
}

#[test]
fn a_space_in_front_is_no_way_round() -> Result<()> {
    let (w, engine) = ready()?;
    enters(&w, " /copy")?;
    assert_eq!((w.typed()?.as_str(), notice(&w)?.as_str()), ("", "Copied the last answer."));
    enters(&w, " /xyzzy")?;
    assert_eq!(w.typed()?, " /xyzzy");
    assert!(sent(&w, engine).is_empty());
    Ok(())
}

#[test]
fn help_shows_the_commands_and_leaves_the_helpers_alone() -> Result<()> {
    let (w, _) = ready()?;
    let on = is(&w, |w| w.session.orchestrate)?;
    enters(&w, "/help")?;
    assert_eq!(is(&w, |w| (w.centre, w.settings_page, w.session.orchestrate))?, (Centre::Settings, Page::Commands, on));
    w.keys("escape")?;
    super::commands::types_a_message(&w, "after /help")
}

#[test]
fn up_brings_a_command_back_and_goes_on_past_it() -> Result<()> {
    let (w, _) = ready()?;
    enters(&w, "first")?;
    w.says(w.newest_engine(), Update::Turn(TurnEvent::Ended(TurnEnd::Done)));
    enters(&w, "/rename Gateway")?;
    enters(&w, "/mode")?;
    w.keys("escape")?;
    w.types("/cop");
    w.keys("enter up")?;
    assert_eq!(w.typed()?, "/copy", "all of its name");
    w.keys("up")?;
    assert_eq!(w.typed()?, "/mode");
    w.keys("up")?;
    assert_eq!(w.typed()?, "/rename Gateway");
    w.keys("up")?;
    assert_eq!(w.typed()?, "first");
    // Typed over, the arrows are the menu's again.
    w.keys("ctrl-a")?;
    w.types("/co");
    w.keys("down down")?;
    assert_eq!(w.typed()?, "/co");
    assert_eq!(is(&w, |w| w.session.title.clone())?, "Gateway");
    Ok(())
}

#[test]
fn send_does_what_enter_does() -> Result<()> {
    let (w, engine) = ready()?;
    // A command, a name still being typed, words it doesn't take, a name that isn't there.
    w.types("/copy");
    w.click(send(&w)?);
    assert_eq!((w.typed()?.as_str(), notice(&w)?.as_str()), ("", "Copied the last answer."));
    for line in ["/co", "/undo it all", "/xyzzy"] {
        w.look(|w, window, cx| w.type_message(window, cx))?;
        w.keys("ctrl-a backspace")?;
        w.types(line);
        w.click(send(&w)?);
        assert_eq!(w.typed()?, line);
        assert!(slash(&w)?.is_some(), "{line}: the menu stays");
    }
    assert!(sent(&w, engine).is_empty());
    w.look(|w, window, cx| w.type_message(window, cx))?;
    w.keys("ctrl-a backspace")?;
    w.types("hello");
    w.click(send(&w)?);
    assert_eq!(sent(&w, engine), ["hello"], "it is Send that was pressed");
    Ok(())
}

#[test]
fn a_click_elsewhere_makes_no_message_of_a_command() -> Result<()> {
    let (w, engine) = ready()?;
    let away = |w: &Tried| -> Result<()> {
        let frame = is(w, |w| w.slash.message_box.get())?;
        w.click(point(frame.right() - px(10.0), px(20.0)));
        assert_eq!(slash(w)?, None, "it is out of the way");
        w.look(|w, window, cx| w.type_message(window, cx))
    };
    w.types("/copy");
    away(&w)?;
    w.keys("enter")?;
    assert_eq!((w.typed()?.as_str(), notice(&w)?.as_str()), ("", "Copied the last answer."));
    // What doesn't run has the menu back, to be seen.
    for line in ["/co", "/und", "/undo it all", "/xyzzy"] {
        w.keys("ctrl-a backspace")?;
        w.types(line);
        away(&w)?;
        w.keys("enter")?;
        assert_eq!(w.typed()?, line);
        assert!(slash(&w)?.is_some(), "{line}");
    }
    // Esc still makes it one, here too.
    away(&w)?;
    w.keys("escape enter")?;
    assert_eq!(sent(&w, engine), ["/xyzzy"]);
    Ok(())
}

#[test]
fn a_click_in_the_text_leaves_the_menu_open() -> Result<()> {
    let (w, _) = ready()?;
    w.types("/co");
    let frame = is(&w, |w| w.slash.message_box.get())?;
    w.click(point(frame.left() + px(24.0), frame.top() + px(24.0)));
    assert!(slash(&w)?.is_some());
    // The button in there opens a menu of its own, in its place.
    w.click(point(frame.left() + px(50.0), frame.bottom() - px(26.0)));
    assert!(is(&w, |w| w.steering().is_some())?);
    assert_eq!(slash(&w)?, None);
    Ok(())
}

#[test]
fn a_name_that_cannot_run_lights_no_other() -> Result<()> {
    let w = Tried::with(some())?;
    w.says(w.newest_engine(), Update::Ready { came: Vec::new(), context: None });
    // In a new chat there is nothing to pin, and "Pin a model" isn't meant.
    enters(&w, "/pin")?;
    assert_eq!((w.typed()?.as_str(), slash(&w)?, why(&w)?.as_str()), ("/pin", Some(vec![]), "You can pin a chat after its first turn."));
    enters(&w, "/panel")?;
    assert_eq!((w.typed()?.as_str(), is(&w, |w| w.sessions_shown())?), ("/panel", true), "only a word of a label");
    Ok(())
}
