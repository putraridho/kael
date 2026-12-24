//! Text that starts with "/", tried: which words a command takes, what happens to the others, and
//! that nothing typed is lost or sent by surprise.

use gpui::{point, px, Result};
use turnout_core::application::{Canned, Command, Provider, Steer, Update};
use turnout_core::domain::asks::Approval;
use turnout_core::domain::session::{Effort, Mode, Pick};
use turnout_core::domain::transcript::{TurnEnd, TurnEvent, Ran};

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

/// The choices it was last told to keep.
fn kept(w: &Tried, engine: usize) -> Option<Steer> {
    let engines = w.engines.borrow();
    engines[engine].told.iter().rev().find_map(|c| match c {
        Command::Keep { steer, .. } => Some(steer.clone()),
        _ => None,
    })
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

/// The theme picked. What shows is one for all windows, so for all the tests that run now.
fn theme(w: &Tried) -> Result<Theme> {
    w.look(|_, _, cx| Workspace::t(cx).theme)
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
    let was = theme(&w)?;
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
    assert_eq!(theme(&w)?, was);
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
    // Also through those of one that takes them.
    w.look(|w, _, _| w.diffs = None)?;
    w.keys("ctrl-a backspace")?;
    w.types("/commit one");
    w.keys("shift-enter")?;
    w.types("two");
    w.keys("up")?;
    w.types("x");
    assert_eq!(w.typed()?.lines().next(), Some("/coxmmit one"));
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
    assert_eq!(kept(&w, engine).map(|s| s.effort), Some(Effort::High), "for the next chat too");

    let helpers = |w: &Tried| is(w, |w| w.session.orchestrate);
    for (line, on) in [("/orchestrate on", true), ("/orchestrate on", true), ("/helpers off", false), ("/orchestrate off", false)] {
        enters(&w, line)?;
        assert_eq!(helpers(&w)?, on, "{line}");
        assert_eq!(kept(&w, engine).map(|s| s.orchestrate), Some(on), "{line}");
    }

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
    for line in ["/model clod", "/model codex"] {
        enters(&w, line)?;
        assert_eq!((w.typed()?.as_str(), why(&w)?.as_str()), (line, "Still looking for your models. Try again in a moment."));
    }
    let provider = |id: &str, name: &str, ready: bool| Provider {
        id: id.into(),
        name: name.into(),
        ready,
        detail: String::new(),
        back_ms: None,
        guess: false,
        set_up: ready,
        off: false,
        sign_in: None,
    };
    w.says(engine, Update::Providers(vec![provider("claude", "Claude", true), provider("codex", "Codex", false)]));
    assert_eq!(why(&w)?, "Codex isn\u{2019}t set up here.", "it says so as it learns it");
    let off = Provider { set_up: true, detail: "turned off in the terminal".into(), ..provider("grok", "Grok", false) };
    w.says(engine, Update::Providers(vec![provider("claude", "Claude", true), off]));
    enters(&w, "/model grok")?;
    assert_eq!(why(&w)?, "Grok can\u{2019}t take a turn now: turned off in the terminal.");
    enters(&w, "/model claude")?;
    assert_eq!(is(&w, |w| w.session.pick.clone())?, Pick::Provider("claude".into()));
    assert_eq!(kept(&w, engine).map(|s| s.pick), Some(Pick::Provider("claude".into())));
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
    assert!(is(&w, |w| w.session.turns.last().is_some_and(|t| t.sums_up()))?, "it is no message to fork from");
    w.says(engine, Update::Turn(TurnEvent::Ended(TurnEnd::Done)));
    w.look(|w, _, cx| w.composer.update(cx, |a, cx| a.set_text(&format!("/compact {}", "word ".repeat(900)), cx)))?;
    assert_eq!(why(&w)?, "That is more than /compact can pass on. Shorten it.");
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
    // Over a draft that waits in the empty chat, with a file it has already.
    enters(&w, "/new a draft")?;
    let attach = |w: &Tried| w.look(|w, _, _| w.attachments = vec!["/w/a.png".into()]);
    attach(&w)?;
    w.click(w.row("Port the gateway")?);
    attach(&w)?;
    enters(&w, "/new first")?;
    assert_eq!((w.typed()?.as_str(), is(&w, |w| w.attachments.len())?), ("first\n\na draft", 1));
    w.keys("ctrl-a backspace")?;
    w.click(w.row("Port the gateway")?);
    enters(&w, "/clear")?;
    assert_eq!((w.on_screen()?.as_str(), w.typed()?.as_str()), ("New chat", ""), "as in the terminal");
    Ok(())
}

#[test]
fn stop_stops_whatever_follows_it() -> Result<()> {
    for (line, stays) in [("/stop use the other file", "use the other file"), ("/stop, no", "no"), ("/stop!", ""), ("/stop", "")] {
        let (w, engine) = ready()?;
        enters(&w, "go")?;
        enters(&w, line)?;
        assert!(told(&w, engine, |c| matches!(c, Command::Stop)), "{line}");
        assert_eq!((w.typed()?.as_str(), sent(&w, engine)), (stays, vec!["go".to_owned()]), "{line}");
        w.keys("ctrl-a backspace up")?;
        assert_eq!(w.typed()?, line);
    }
    Ok(())
}

#[test]
fn stop_is_no_answer_to_a_card() -> Result<()> {
    let (w, engine) = ready()?;
    enters(&w, "go")?;
    let card = |id| Update::Approval(Approval { id, tool: "Bash".into(), summary: "ls".into(), ..Approval::default() });
    w.says(engine, card(1));
    // Any other command there is an answer, as it always was.
    enters(&w, "/copy")?;
    assert!(told(&w, engine, |c| matches!(c, Command::Approve { .. })) && notice(&w)?.is_empty());
    let (w, engine) = ready()?;
    enters(&w, "go")?;
    w.says(engine, card(2));
    enters(&w, "/stop, not that one")?;
    assert!(told(&w, engine, |c| matches!(c, Command::Stop)));
    assert!(!told(&w, engine, |c| matches!(c, Command::Approve { .. })));
    assert_eq!(w.typed()?, "not that one");
    w.says(engine, Update::Turn(TurnEvent::Ended(TurnEnd::Stopped)));
    w.keys("ctrl-a backspace up")?;
    assert_eq!(w.typed()?, "/stop, not that one", "Up brings it back");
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
    assert_eq!(is(&w, |w| (w.centre, w.settings_page, w.session.orchestrate))?, (Centre::Settings, Page::Shortcuts, on));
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
    for line in ["/co", "/cop", "/und", "/undo it all", "/xyzzy"] {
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

#[test]
fn esc_counts_for_the_line_it_was_pressed_on() -> Result<()> {
    let (w, engine) = ready()?;
    w.types("/xyzzy");
    w.keys("escape")?;
    w.types(" now");
    assert_eq!(slash(&w)?, None, "it goes on");
    // Another line in its place is read anew, however it came.
    enters(&w, "/copy")?;
    assert_eq!((w.typed()?.as_str(), notice(&w)?.as_str()), ("", "Copied the last answer."));
    w.types("/xyzzy");
    w.keys("escape up")?;
    assert_eq!((w.typed()?.as_str(), slash(&w)?), ("/copy", Some(vec!["copy"])));
    w.keys("down escape")?;
    w.look(|w, _, cx| w.composer.update(cx, |a, cx| a.set_text("/copy", cx)))?;
    assert!(slash(&w)?.is_some(), "pasted over");
    w.keys("escape ctrl-a backspace")?;
    w.types("/xyzzy");
    w.keys("enter")?;
    assert_eq!(w.typed()?, "/xyzzy");
    assert!(sent(&w, engine).is_empty());
    Ok(())
}

#[test]
fn a_copy_ends_with_the_message_that_was_named() -> Result<()> {
    let (w, engine) = ready()?;
    let asked = |w: &Tried| is(w, |w| w.session.turns.iter().map(|t| t.prompt.clone()).collect::<Vec<_>>());
    enters(&w, "go")?;
    w.says(engine, Update::Turn(TurnEvent::Text("half an answer".into())));
    for (line, says) in [
        ("/fork 4", "Message 4 has no finished answer to end a copy with."),
        ("/fork 5", "This chat has only 4 messages so far."),
    ] {
        enters(&w, line)?;
        assert_eq!((w.typed()?.as_str(), why(&w)?.as_str()), (line, says));
    }
    enters(&w, "/fork 2")?;
    w.pass(200);
    assert_eq!(w.on_screen()?, "Port the gateway (fork)");
    assert_eq!(asked(&w)?, ["question 0", "question 1"]);
    // What the person ran, a summary and what Kael asked by itself are no messages of theirs.
    for not_one in ["!ls", "[workers] Every task you handed out has ended."] {
        w.look(|w, _, _| w.session.turns.last_mut().map(|t| t.prompt = not_one.into()))?;
        assert!(is(&w, |w| w.message_to_fork(2))?.is_err(), "{not_one}");
    }
    w.look(|w, _, _| w.session.turns.last_mut().map(|t| (t.prompt, t.ran) = ("Compact the chat".into(), Some(Ran::Compact(None)))))?;
    assert!(is(&w, |w| w.message_to_fork(2))?.is_err());
    w.look(|w, _, _| w.session.turns.last_mut().map(|t| (t.prompt, t.ran) = ("Compact the chat: why?".into(), None)))?;
    assert_eq!(is(&w, |w| w.message_to_fork(2))?, Ok(1), "asked by the person, it is one");
    Ok(())
}

#[test]
fn a_row_that_is_clicked_does_it_with_the_words_and_up_brings_what_ran() -> Result<()> {
    let (w, _) = ready()?;
    w.types("/rename Gateway");
    let frame = is(&w, |w| w.slash.message_box.get())?;
    // Over the menu's foot, and the gap to the message box.
    w.click(point(frame.left() + px(60.0), frame.top() - px(8.0 + 36.0 + 20.0)));
    assert_eq!((is(&w, |w| w.session.title.clone())?.as_str(), w.typed()?.as_str()), ("Gateway", ""));
    // Another row than the one the text names.
    w.types("/mode");
    w.keys("down enter escape up")?;
    assert_eq!(w.typed()?, "/model");
    Ok(())
}

#[test]
fn unpin_never_pins() -> Result<()> {
    let (w, _) = ready()?;
    let pinned = |w: &Tried| is(w, |w| w.pinned());
    for (line, says) in [("/unpin", "This chat isn\u{2019}t pinned."), ("/unp", "This chat isn\u{2019}t pinned."), ("/un", "This chat isn\u{2019}t pinned.")] {
        enters(&w, line)?;
        assert_eq!((w.typed()?.as_str(), why(&w)?.as_str(), pinned(&w)?), (line, says, false));
    }
    enters(&w, "/pin")?;
    w.pass(100);
    assert!(pinned(&w)?);
    enters(&w, "/unpin")?;
    w.pass(100);
    assert!(!pinned(&w)?);
    Ok(())
}

#[test]
fn a_line_brought_back_is_read_anew_though_it_reads_the_same() -> Result<()> {
    let (w, engine) = ready()?;
    enters(&w, "/copy")?;
    w.types("/copy");
    w.keys("escape up")?;
    assert_eq!((w.typed()?.as_str(), slash(&w)?), ("/copy", Some(vec!["copy"])));
    w.keys("enter")?;
    assert!(sent(&w, engine).is_empty());
    Ok(())
}

#[test]
fn a_careful_command_left_alone_is_not_lit() -> Result<()> {
    let (w, _) = ready()?;
    w.look(|w, _, _| w.session.undoable = true)?;
    // "/unpin" starts so too, but there is nothing to unpin.
    enters(&w, "/un")?;
    assert_eq!((w.typed()?.as_str(), slash(&w)?), ("/un", Some(vec!["undo"])));
    Ok(())
}

#[test]
fn the_row_enter_runs_is_in_sight() -> Result<()> {
    let (w, _) = ready()?;
    let down = |w: &Tried| is(w, |w| -f32::from(w.slash.scroll.offset().y));
    w.types("/th");
    w.settle();
    assert!(down(&w)? > 0.0, "/theme is far down among the labels with a \"th\"");
    w.keys("backspace backspace")?;
    w.settle();
    assert!(down(&w)? < 10.0, "and with none lit it starts at the top");
    Ok(())
}

#[test]
fn a_number_waits_for_the_first_messages_of_a_long_chat() -> Result<()> {
    let (w, _) = ready()?;
    w.look(|w, _, _| {
        let held = w.session.turns.iter().cloned().collect();
        w.session.turns = turnout_core::domain::turns::Turns::newest(5, held);
    })?;
    enters(&w, "/fork 1")?;
    assert_eq!(w.typed()?, "/fork 1");
    assert!(why(&w)?.contains("still coming in"), "{}", why(&w)?);
    Ok(())
}
