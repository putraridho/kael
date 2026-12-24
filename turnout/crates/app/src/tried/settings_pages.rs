//! The pages of Settings, tried: how they are gone through and searched, and what the ones about
//! the AIs change.

use std::sync::{Arc, Mutex, PoisonError};

use gpui::{Focusable, Result};
use turnout_core::application::{Command, ConnectionsPort, KeyOf, KeysPort, Provider, SpendingPort, Steer, SteerPart, Update};
use turnout_core::domain::connections::{Connections, Skill, Source};
use turnout_core::domain::session::{Check, Effort, Mode, Pick};
use turnout_core::domain::settings::Setting;

use super::palette::some;
use super::Tried;
use crate::settings::Page;
use crate::theme::Theme;
use crate::window::{Centre, Workspace};

type Done = std::result::Result<(), String>;

fn at(w: &Tried, page: Page) -> Result<()> {
    w.look(|w, _, cx| {
        w.centre = Centre::Settings;
        w.settings_page = page;
        cx.notify();
    })?;
    w.pass(100);
    Ok(())
}

fn page(w: &Tried) -> Result<(Centre, Page)> {
    w.look(|w, _, _| (w.centre, w.settings_page))
}

/// Presses the button kept as `id`, with the keyboard.
fn press(w: &Tried, id: &'static str) -> Result<()> {
    let there = w.look(|w, window, cx| {
        let handle = w.tab_handles.borrow().get(&id.into()).cloned();
        handle.map(|h| window.focus(&h, cx)).is_some()
    })?;
    assert!(there, "there is a button {id}");
    w.keys("enter")?;
    w.pass(100);
    Ok(())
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

/// What the engine on screen was told, but for what every chat tells it.
fn told(w: &Tried) -> Vec<Command> {
    let engines = w.engines.borrow();
    let told = engines[w.newest_engine()].told.iter();
    told.filter(|c| matches!(c, Command::Keep { .. } | Command::Switch { .. } | Command::LookAgain)).cloned().collect()
}

#[test]
fn the_search_finds_a_setting_and_enter_goes_to_it() -> Result<()> {
    let w = Tried::with(some())?;
    let query = |w: &Tried| w.look(|w, _, _| w.prefs.query().to_owned());
    at(&w, Page::Models)?;
    w.keys("ctrl-f")?;
    w.types("yolo");
    w.pass(50);
    assert_eq!(query(&w)?, "yolo");
    assert!(w.look(|w, _, _| w.tab_handles.borrow().contains_key(&"start-in-tab-0".into()))?, "it can be changed right there");
    w.keys("enter")?;
    w.pass(100);
    assert_eq!(page(&w)?, (Centre::Settings, Page::NewChats));
    assert_eq!((query(&w)?.as_str(), w.look(|w, _, _| w.prefs.goal())?), ("", Some(Setting::StartIn)));
    w.keys("ctrl-f")?;
    w.types("xyzzy");
    w.keys("enter")?;
    assert_eq!((page(&w)?.1, query(&w)?.as_str()), (Page::NewChats, "xyzzy"), "nothing to go to");
    w.keys("escape")?;
    assert_eq!((page(&w)?.0, query(&w)?.as_str()), (Centre::Settings, ""), "Esc ends the search first");
    w.keys("escape")?;
    assert_eq!(page(&w)?.0, Centre::Conversation);
    super::commands::types_a_message(&w, "after Settings")
}

#[test]
fn what_is_found_is_changed_among_the_results() -> Result<()> {
    let w = Tried::with(some())?;
    at(&w, Page::Models)?;
    w.keys("ctrl-f")?;
    w.types("light");
    w.pass(50);
    press(&w, "theme-tab-0")?;
    assert_eq!(w.look(|_, _, cx| Workspace::t(cx).theme)?, Theme::ALL[0]);
    assert_eq!(w.look(|w, _, _| w.prefs.query().to_owned())?, "light", "the results stay");
    Ok(())
}

#[test]
fn cmd_k_goes_to_a_setting() -> Result<()> {
    let w = Tried::with(some())?;
    w.keys("ctrl-k")?;
    w.types("api key");
    w.pass(300);
    w.keys("enter")?;
    w.pass(100);
    assert_eq!(page(&w)?, (Centre::Settings, Page::Models));
    assert_eq!(w.look(|w, _, _| w.prefs.goal())?, Some(Setting::Ais));
    Ok(())
}

#[test]
fn a_setting_far_down_its_page_is_scrolled_to() -> Result<()> {
    let w = Tried::with(some())?;
    w.types("/help");
    w.keys("enter")?;
    w.pass(200);
    assert_eq!(page(&w)?, (Centre::Settings, Page::Shortcuts));
    assert!(w.look(|w, _, _| w.settings_scroll.offset().y)? < gpui::px(-300.0), "to the commands");
    Ok(())
}

#[test]
fn settings_open_on_the_page_that_was_left_or_at_the_ais_when_none_works() -> Result<()> {
    let w = Tried::with(some())?;
    let engine = w.newest_engine();
    at(&w, Page::Appearance)?;
    w.keys("ctrl-, ctrl-,")?;
    assert_eq!(page(&w)?, (Centre::Settings, Page::Appearance));
    w.keys("ctrl-,")?;
    let off = Provider { off: true, ready: false, ..ai("claude", "Claude") };
    w.says(engine, Update::Providers(vec![off, Provider { ready: false, set_up: false, ..ai("codex", "Codex") }]));
    w.keys("ctrl-,")?;
    assert_eq!(page(&w)?, (Centre::Settings, Page::Models));
    Ok(())
}

#[test]
fn an_ai_is_switched_and_shows_it_at_once() -> Result<()> {
    let w = Tried::with(some())?;
    let engine = w.newest_engine();
    w.says(engine, Update::Providers(vec![ai("claude", "Claude"), ai("codex", "Codex")]));
    at(&w, Page::Models)?;
    press(&w, "ai-codex-tab")?;
    assert_eq!(told(&w), [Command::Switch { provider: "codex".into(), on: false }]);
    press(&w, "ai-codex-tab")?;
    assert_eq!(told(&w).last(), Some(&Command::Switch { provider: "codex".into(), on: true }), "it was off already");
    Ok(())
}

#[test]
fn new_chats_get_what_is_picked_and_the_open_one_stays_as_it_is() -> Result<()> {
    let w = Tried::with(some())?;
    let engine = w.newest_engine();
    let standard = Steer { orchestrate: true, ..Steer::default() };
    w.says(engine, Update::Steer { steer: standard.clone(), keeps: 0 });
    w.click(w.row("Port the lexer")?);
    let open = w.look(|w, _, _| w.steer())?;
    at(&w, Page::NewChats)?;
    let kept = |w: &Tried| w.look(|w, _, _| w.chats.for_new().cloned().unwrap_or_default());
    press(&w, "start-in-tab-1")?;
    w.keys("tab tab enter end enter")?;
    w.pass(50);
    let now = kept(&w)?;
    assert_eq!((now.mode, now.effort, now.orchestrate), (Mode::Plan, Effort::Default, true), "{now:?}");
    press(&w, "new-effort-tab")?;
    w.keys("end enter")?;
    press(&w, "new-helpers-tab")?;
    let now = kept(&w)?;
    assert_eq!((now.mode, now.effort, now.orchestrate), (Mode::Plan, Effort::High, false));
    assert_eq!(w.look(|w, _, _| w.steer())?, open, "that chat keeps its own");
    let parts: Vec<SteerPart> = told(&w).into_iter().filter_map(|c| match c {
        Command::Keep { choice, .. } => Some(choice),
        _ => None,
    }).collect();
    assert_eq!(parts, [SteerPart::Mode, SteerPart::Effort, SteerPart::Helpers], "one for each");
    press(&w, "reset-tab")?;
    assert_eq!(kept(&w)?, standard);
    press(&w, "reset-tab")?;
    assert_eq!(kept(&w)?, now, "and back");
    w.keys("escape ctrl-n")?;
    assert_eq!(w.look(|w, _, _| w.steer())?, now, "a new chat has them");
    Ok(())
}

#[test]
fn a_check_of_ones_own_is_typed_and_kept() -> Result<()> {
    let w = Tried::with(some())?;
    let check = |w: &Tried| w.look(|w, _, _| w.chats.for_new().map(|steer| steer.check.clone()));
    at(&w, Page::NewChats)?;
    press(&w, "new-check-tab-2")?;
    assert_eq!(check(&w)?.unwrap_or_default(), Check::Auto, "nothing is typed yet");
    w.types("npm test");
    w.keys("enter")?;
    assert_eq!(check(&w)?, Some(Check::Command("npm test".into())));
    press(&w, "new-check-tab-0")?;
    assert_eq!(check(&w)?, Some(Check::Off));
    press(&w, "new-check-tab-2")?;
    assert_eq!(check(&w)?, Some(Check::Command("npm test".into())), "the one used last");
    Ok(())
}

#[test]
fn a_check_counts_when_its_field_is_left_and_the_one_it_replaces_is_not_lost() -> Result<()> {
    let w = Tried::with(some())?;
    let check = |w: &Tried| w.look(|w, _, _| w.chats.for_new().map(|steer| steer.check.clone()));
    let command = |command: &str| Some(Check::Command(command.into()));
    let steer = Steer { check: Check::Command("cargo test".into()), ..Steer::default() };
    w.says(w.newest_engine(), Update::Steer { steer, keeps: 0 });
    at(&w, Page::NewChats)?;
    press(&w, "new-check-tab-1")?;
    assert_eq!(check(&w)?, Some(Check::Auto));
    press(&w, "new-check-tab-2")?;
    assert_eq!(check(&w)?, command("cargo test"), "the one from the terminal is still known");
    let field = |w: &Tried| w.look(|w, window, cx| {
        let field = w.prefs.check_field();
        field.map(|field| window.focus(&field.read(cx).focus_handle(cx), cx)).is_some()
    });
    assert!(field(&w)?);
    w.keys("ctrl-a backspace")?;
    w.types("make lint");
    at(&w, Page::Appearance)?;
    w.look(|w, window, cx| window.focus(&w.focus_handle(cx), cx))?;
    w.pass(100);
    assert_eq!(check(&w)?, command("make lint"));
    at(&w, Page::NewChats)?;
    assert!(field(&w)?);
    w.keys("ctrl-a backspace")?;
    press(&w, "new-check-tab-0")?;
    assert_eq!(check(&w)?, Some(Check::Off), "a press beside it is what was meant");
    press(&w, "new-check-tab-2")?;
    assert!(field(&w)?);
    w.keys("ctrl-a backspace enter")?;
    assert_eq!(check(&w)?, Some(Check::Auto), "none is typed");
    Ok(())
}

#[test]
fn a_reset_is_not_undone_over_what_was_picked_since() -> Result<()> {
    let w = Tried::with(some())?;
    let steer = Steer { mode: Mode::Auto, ..Steer::default() };
    w.says(w.newest_engine(), Update::Steer { steer, keeps: 0 });
    at(&w, Page::NewChats)?;
    let mode = |w: &Tried| w.look(|w, _, _| w.chats.for_new().map(|steer| steer.mode));
    press(&w, "reset-tab")?;
    assert_eq!(mode(&w)?, Some(Mode::Ask));
    press(&w, "start-in-tab-1")?;
    press(&w, "reset-tab")?;
    assert_eq!(mode(&w)?, Some(Mode::Ask), "another reset, and not Full auto again");
    Ok(())
}

#[test]
fn a_search_shuts_a_menu_that_would_take_its_letters() -> Result<()> {
    let w = Tried::with(some())?;
    at(&w, Page::NewChats)?;
    press(&w, "new-effort-tab")?;
    w.keys("ctrl-f")?;
    w.types("theme");
    w.pass(50);
    assert_eq!(w.look(|w, _, _| (w.menu.is_none(), w.prefs.query().to_owned()))?, (true, "theme".to_owned()));
    press(&w, "theme-tab-0")?;
    w.keys("escape")?;
    assert_eq!((page(&w)?.0, w.look(|w, _, _| w.prefs.finding())?), (Centre::Settings, false), "first the search ends");
    Ok(())
}

#[test]
fn escape_shuts_the_note_about_a_key_of_the_shell_and_stays_in_settings() -> Result<()> {
    struct Shells;
    impl KeysPort for Shells {
        fn keys(&self) -> Vec<KeyOf> {
            vec![KeyOf { provider: "deepseek".into(), ending: Some("1234".into()), from_shell: true }]
        }

        fn keep(&self, _: &str, _: &str) -> std::result::Result<(), String> {
            Err("not here".into())
        }

        fn forget(&self, _: &str) -> std::result::Result<(), String> {
            Err("not here".into())
        }
    }
    let w = Tried::with(some())?;
    w.look(|w, _, _| w.prefs.keys.files = Arc::new(Shells))?;
    at(&w, Page::Models)?;
    w.pass(50);
    w.look(|w, window, cx| w.edit_key("deepseek".into(), window, cx))?;
    let typing = |w: &Tried| w.look(|w, window, cx| w.prefs.keys.typing().map(|field| field.read(cx).focus_handle(cx).is_focused(window)));
    assert_eq!(typing(&w)?, Some(false), "there is no field to type in");
    w.keys("escape")?;
    assert_eq!((typing(&w)?, page(&w)?.0), (None, Centre::Settings));
    Ok(())
}

#[test]
fn an_ai_that_is_picked_stays_in_the_list_though_it_is_off() -> Result<()> {
    let w = Tried::with(some())?;
    let engine = w.newest_engine();
    let pick = Pick::Model { provider: "codex".into(), model: "o9".into() };
    w.says(engine, Update::Steer { steer: Steer { pick, ..Steer::default() }, keeps: 0 });
    let idle = |id, name| Provider { off: true, ready: false, ..ai(id, name) };
    w.says(engine, Update::Providers(vec![ai("claude", "Claude"), idle("codex", "Codex"), idle("grok", "Grok")]));
    at(&w, Page::NewChats)?;
    press(&w, "new-ai-tab")?;
    let labels = w.look(|w, _, _| w.prefs.drop.labels().into_iter().map(str::to_owned).collect::<Vec<_>>())?;
    assert_eq!(labels, ["Automatic", "Claude", "Codex", "Codex \u{b7} o9"]);
    w.keys("home enter")?;
    assert_eq!(w.look(|w, _, _| w.chats.for_new().map(|s| s.pick.clone()))?, Some(Pick::Auto));
    Ok(())
}

/// Files that hold what the test says.
#[derive(Default)]
struct Kept {
    key: Mutex<Option<String>>,
    paid: Mutex<bool>,
    skill: Mutex<bool>,
    stuck: Option<String>,
}

impl Kept {
    fn change<T>(&self, at: &Mutex<T>, to: T) -> Done {
        if let Some(why) = &self.stuck {
            return Err(why.clone());
        }
        *at.lock().unwrap_or_else(PoisonError::into_inner) = to;
        Ok(())
    }

    fn read<T: Clone>(&self, at: &Mutex<T>) -> T {
        at.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }
}

impl KeysPort for Kept {
    fn keys(&self) -> Vec<KeyOf> {
        let ending = self.read(&self.key).map(|key| key.chars().skip(key.len().saturating_sub(4)).collect());
        vec![KeyOf { provider: "deepseek".into(), ending, from_shell: false }]
    }

    fn keep(&self, _: &str, key: &str) -> Done {
        self.change(&self.key, Some(key.to_owned()))
    }

    fn forget(&self, _: &str) -> Done {
        self.change(&self.key, None)
    }
}

impl SpendingPort for Kept {
    fn paid(&self) -> std::result::Result<bool, String> {
        Ok(self.read(&self.paid))
    }

    fn set_paid(&self, on: bool) -> Done {
        self.change(&self.paid, on)
    }
}

impl ConnectionsPort for Kept {
    fn connections(&self, _: &str) -> Connections {
        let skill = Skill { name: "notes".into(), about: "Writes notes".into(), source: Source::You, on: self.read(&self.skill) };
        Connections { skills: vec![skill], ..Connections::default() }
    }

    fn switch_skill(&self, _: &str, _: &str, on: bool) -> Done {
        self.change(&self.skill, on)
    }
}

fn with_kept(stuck: Option<&str>) -> Result<(Tried, Arc<Kept>)> {
    let w = Tried::with(some())?;
    let kept = Arc::new(Kept { stuck: stuck.map(Into::into), ..Kept::default() });
    let given = kept.clone();
    w.look(|w, _, _| {
        w.prefs.keys.files = given.clone();
        w.prefs.spending.file = given.clone();
        w.prefs.connections.files = given;
    })?;
    w.says(w.newest_engine(), Update::Providers(vec![ai("claude", "Claude"), Provider { ready: false, set_up: false, ..ai("deepseek", "DeepSeek") }]));
    at(&w, Page::Models)?;
    Ok((w, kept))
}

#[test]
fn a_key_is_kept_and_never_shows_or_leaves_by_the_clipboard() -> Result<()> {
    let (w, kept) = with_kept(None)?;
    press(&w, "key-deepseek-tab")?;
    w.types("sk-test-0123456789");
    w.keys("ctrl-a ctrl-c ctrl-x")?;
    let field = |w: &Tried| {
        w.look(|w, window, cx| {
            let field = w.prefs.keys.typing()?;
            Some((field.read(cx).text().len(), field.read(cx).focus_handle(cx).is_focused(window)))
        })
    };
    assert_eq!(field(&w)?, Some((18, true)), "Cut takes nothing it can't give back");
    let drawn = w.look(|w, _, cx| w.prefs.keys.typing().map(|field| field.read(cx).drawn().to_string()))?;
    assert_eq!(drawn.as_deref(), Some("******************"));
    let copied = w.look(|_, _, cx| cx.read_from_clipboard().and_then(|item| item.text()))?;
    assert!(copied.is_none_or(|text| !text.contains("sk-test")));
    w.keys("enter")?;
    w.pass(100);
    assert_eq!(kept.read(&kept.key).as_deref(), Some("sk-test-0123456789"));
    assert_eq!(field(&w)?, None, "the field is gone, and the key with it");
    assert_eq!(told(&w), [Command::LookAgain], "whether it can work now");
    press(&w, "key-deepseek-tab")?;
    press(&w, "key-remove-tab")?;
    assert_eq!(kept.read(&kept.key), None);
    Ok(())
}

#[test]
fn a_key_that_cannot_be_kept_stays_in_the_field_and_says_why() -> Result<()> {
    let (w, _) = with_kept(Some("the disk is full"))?;
    press(&w, "key-deepseek-tab")?;
    w.types("sk-test-0123456789");
    w.keys("enter")?;
    w.pass(100);
    assert_eq!(w.look(|w, _, _| w.prefs.keys.failed().map(str::to_owned))?.as_deref(), Some("the disk is full"));
    at(&w, Page::About)?;
    at(&w, Page::Models)?;
    assert!(w.look(|w, _, _| w.prefs.keys.typing().is_none())?, "nothing of it is left on another visit");
    Ok(())
}

#[test]
fn paid_ais_and_skills_are_switched() -> Result<()> {
    let (w, kept) = with_kept(None)?;
    press(&w, "paid-tab")?;
    assert!(kept.read(&kept.paid));
    press(&w, "paid-tab")?;
    assert!(!kept.read(&kept.paid));
    at(&w, Page::Connections)?;
    press(&w, "skill-notes-tab")?;
    assert!(kept.read(&kept.skill));
    Ok(())
}
