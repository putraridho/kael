//! Settings, tried: its pages, the controls on them and the keys they hear.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use gpui::{point, px, Result};
use turnout_core::application::AllowedPort;
use turnout_core::domain::allowed::{Group, Place, What};
use turnout_core::domain::limit::Limit;

use super::palette::some;
use super::Tried;
use crate::settings::more::beyond;
use crate::settings::{Drop, Page};
use crate::theme::{TextSize, Type};
use crate::window::{Centre, Menu, Workspace};

/// Opens Settings at `page`.
fn at(w: &Tried, page: Page) -> Result<()> {
    w.look(|w, _, cx| {
        w.centre = Centre::Settings;
        w.settings_page = page;
        cx.notify();
    })?;
    w.pass(100);
    Ok(())
}

fn look(w: &Tried) -> Result<Type> {
    w.look(|_, _, cx| Workspace::t(cx))
}

/// Gives the keyboard to the control kept as `id`.
fn focus(w: &Tried, id: &'static str) -> Result<bool> {
    w.look(|w, window, cx| {
        let handle = w.tab_handles.borrow().get(&id.into()).cloned();
        handle.map(|h| window.focus(&h, cx)).is_some()
    })
}

fn focused(w: &Tried, id: &'static str) -> Result<bool> {
    w.look(|w, window, _| w.tab_handles.borrow().get(&id.into()).is_some_and(|h| h.is_focused(window)))
}

/// Files that hold what the test says, and note what is asked of them.
#[derive(Default)]
struct Files {
    kept: Mutex<Vec<Group>>,
    reads: Mutex<Vec<(String, Vec<String>)>>,
    /// Why nothing can be changed.
    stuck: Option<String>,
    limit: Option<Limit>,
}

impl AllowedPort for Files {
    fn always_allowed(&self, folder: &str, others: &[String]) -> Vec<Group> {
        let mut reads = self.reads.lock().unwrap_or_else(PoisonError::into_inner);
        reads.push((folder.to_owned(), others.to_vec()));
        self.kept.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    fn take_back(&self, folder: &str, what: &What) -> std::result::Result<Option<PathBuf>, String> {
        if let Some(why) = &self.stuck {
            return Err(why.clone());
        }
        let mut kept = self.kept.lock().unwrap_or_else(PoisonError::into_inner);
        for group in kept.iter_mut().filter(|g| g.takes_back() == Some(folder)) {
            group.what.retain(|w| w != what);
        }
        Ok(match what {
            What::Rule(_) => None,
            What::Folder(dir) => Some(Path::new("/w").join(dir)),
        })
    }

    fn allow_again(&self, folder: &str, what: &What, was: Option<&Path>) -> std::result::Result<(), String> {
        let back = was.map_or_else(|| what.clone(), |was| What::Folder(was.display().to_string()));
        let mut kept = self.kept.lock().unwrap_or_else(PoisonError::into_inner);
        for group in kept.iter_mut().filter(|g| g.takes_back() == Some(folder)) {
            group.what.push(back.clone());
        }
        Ok(())
    }

    fn add_folder(&self, folder: &str, dir: &Path) -> std::result::Result<(), String> {
        if let Some(why) = &self.stuck {
            return Err(why.clone());
        }
        let mut kept = self.kept.lock().unwrap_or_else(PoisonError::into_inner);
        for group in kept.iter_mut().filter(|g| g.takes_back() == Some(folder)) {
            group.what.push(What::Folder(dir.display().to_string()));
        }
        Ok(())
    }

    fn limit(&self, _: &str) -> Option<Limit> {
        self.limit.clone()
    }
}

fn group(place: Place, rules: &[&str]) -> Group {
    let what = rules.iter().map(|r| What::Rule((*r).into())).collect();
    Group { place, file: "/w/repo/.claude/x.json".into(), what, counts: true, turned_up: false, problem: None }
}

/// Two rules for this folder and one for every folder, on the page.
fn with_rules(stuck: Option<&str>) -> Result<(Tried, Arc<Files>)> {
    let w = Tried::with(some())?;
    let own = group(Place::Folder("/w/repo".into()), &["Bash(ls:*)", "Bash(cargo test:*)"]);
    let files = Arc::new(Files {
        kept: Mutex::new(vec![own, group(Place::Everywhere, &["Read"])]),
        stuck: stuck.map(Into::into),
        ..Files::default()
    });
    let given = files.clone();
    w.look(|w, _, _| w.prefs.allowed.files = given)?;
    at(&w, Page::Permissions)?;
    Ok((w, files))
}

fn rules(w: &Tried) -> Result<Vec<String>> {
    w.look(|w, _, _| {
        let all = w.prefs.allowed.groups().iter().flat_map(|g| g.what.iter());
        all.map(|what| format!("{what:?}")).collect()
    })
}

#[test]
fn a_rule_is_taken_back_from_the_page() -> Result<()> {
    let (w, files) = with_rules(None)?;
    assert_eq!(rules(&w)?.len(), 3);
    assert!(focus(&w, "take-back-0")?, "each rule of this folder has its button");
    assert!(focus(&w, "take-back-1")?);
    assert!(!focus(&w, "take-back-2")?, "one for every folder has none");
    w.keys("enter")?;
    w.pass(100);
    assert_eq!(rules(&w)?, [r#"Rule("Bash(ls:*)")"#, r#"Rule("Read")"#]);
    assert_eq!(files.reads.lock().unwrap_or_else(PoisonError::into_inner).len(), 2, "once as it opened, once after");
    Ok(())
}

#[test]
fn a_rule_that_cannot_be_taken_back_stays_and_says_why() -> Result<()> {
    let (w, _) = with_rules(Some("the disk is full"))?;
    focus(&w, "take-back-0")?;
    w.keys("enter")?;
    w.pass(100);
    assert_eq!(rules(&w)?.len(), 3);
    assert_eq!(w.look(|w, _, _| w.prefs.allowed.failed().map(str::to_owned))?.as_deref(), Some("the disk is full"));
    at(&w, Page::About)?;
    at(&w, Page::Permissions)?;
    assert!(w.look(|w, _, _| w.prefs.allowed.failed().is_none())?, "not said again on another visit");
    Ok(())
}

#[test]
fn a_folder_is_added_and_taken_out_for_the_folder_the_page_is_of() -> Result<()> {
    let (w, files) = with_rules(None)?;
    let add = |w: &Tried| w.look(|w, _, cx| w.allow_folder("/w/repo".into(), "/srv/data".into(), cx));
    add(&w)?;
    w.pass(100);
    assert!(rules(&w)?.contains(&r#"Folder("/srv/data")"#.to_owned()));
    assert!(focus(&w, "take-back-2")?);
    w.keys("enter")?;
    w.pass(100);
    assert!(!rules(&w)?.contains(&r#"Folder("/srv/data")"#.to_owned()));
    assert!(focus(&w, "take-back-2")?, "its row stays, to take that back");
    w.keys("enter")?;
    w.pass(100);
    assert!(rules(&w)?.contains(&r#"Folder("/srv/data")"#.to_owned()));
    drop(files);
    let (w, _) = with_rules(Some("the disk is full"))?;
    add(&w)?;
    w.pass(100);
    assert_eq!(w.look(|w, _, _| w.prefs.allowed.not_added().map(str::to_owned))?.as_deref(), Some("the disk is full"));
    Ok(())
}

#[test]
fn undo_gives_back_the_folder_that_was_removed_and_its_old_row_goes() -> Result<()> {
    let (w, _) = with_rules(None)?;
    let gone = |w: &Tried| w.look(|w, _, _| format!("{:?}", w.prefs.allowed.gone()));
    w.look(|w, _, cx| w.allow_folder("/w/repo".into(), "shared".into(), cx))?;
    w.pass(100);
    assert!(focus(&w, "take-back-2")?);
    w.keys("enter")?;
    w.pass(100);
    assert_eq!(gone(&w)?, r#"[Folder("shared")]"#);
    w.keys("enter")?;
    w.pass(100);
    assert!(rules(&w)?.contains(&r#"Folder("/w/shared")"#.to_owned()), "the one it was");
    assert_eq!(gone(&w)?, "[]", "no row says removed any more");
    Ok(())
}

#[test]
fn another_folder_is_picked_to_see_what_is_allowed_there() -> Result<()> {
    let (w, files) = with_rules(None)?;
    let of = || files.reads.lock().unwrap_or_else(PoisonError::into_inner).last().map(|(folder, _)| folder.clone());
    assert!(focus(&w, "folder-of-tab")?);
    w.keys("enter down enter")?;
    w.pass(100);
    let picked = of().unwrap_or_default();
    assert_ne!(picked, "/w/repo");
    at(&w, Page::About)?;
    at(&w, Page::Permissions)?;
    assert_eq!(of().as_deref(), Some("/w/repo"), "the open chat's again on another visit");
    Ok(())
}

#[test]
fn what_is_allowed_is_read_when_the_page_opens_and_not_with_every_frame() -> Result<()> {
    let (w, files) = with_rules(None)?;
    for _ in 0..20 {
        w.look(|_, _, cx| cx.notify())?;
        w.pass(50);
    }
    let reads = || files.reads.lock().unwrap_or_else(PoisonError::into_inner).clone();
    assert_eq!(reads().len(), 1);
    let (folder, others) = reads().remove(0);
    assert_eq!(folder, "/w/repo");
    let listed: Vec<String> = w.saved.rows(false).into_iter().map(|r| r.folder).filter(|f| *f != folder).collect();
    assert!(!others.is_empty() && listed.iter().all(|f| others.contains(f)), "{others:?} of {listed:?}");
    at(&w, Page::NewChats)?;
    at(&w, Page::Permissions)?;
    assert_eq!(reads().len(), 2, "read again on the next visit");
    Ok(())
}

#[test]
fn every_key_that_is_bound_shows_under_shortcuts() -> Result<()> {
    let w = Tried::with(some())?;
    w.look(|_, _, cx| crate::shortcuts::tests::check(&cx.key_bindings().borrow()))
}

#[test]
fn the_code_size_is_picked_with_the_keyboard_alone() -> Result<()> {
    let open = |w: &Tried| w.look(|w, _, _| w.menu == Some(Menu::Setting(Drop::Code)));
    let w = Tried::with(some())?;
    at(&w, Page::Appearance)?;
    for opens in ["enter", "space", "down"] {
        assert!(focus(&w, "code-size-tab")?);
        w.keys(opens)?;
        assert!(open(&w)?, "{opens} opens it");
        w.keys("escape")?;
        assert!(!open(&w)?, "Esc shuts it");
        assert_eq!(w.look(|w, _, _| w.centre)?, Centre::Settings, "and only it");
        assert!(focused(&w, "code-size-tab")?);
    }
    w.keys("enter down down down up enter")?;
    assert_eq!((look(&w)?.code, open(&w)?), (Some(TextSize::Default), false));
    assert!(focused(&w, "code-size-tab")?, "the keyboard stays on the button");
    w.keys("space end enter")?;
    assert_eq!(look(&w)?.code, Some(TextSize::Larger));
    w.keys("space home enter")?;
    assert_eq!(look(&w)?.code, None);
    w.keys("enter tab")?;
    assert_eq!((open(&w)?, focused(&w, "code-size-tab")?), (false, false), "Tab goes on");
    Ok(())
}

#[test]
fn the_code_size_menu_drops_inside_the_window_and_a_second_press_shuts_it() -> Result<()> {
    let places = |w: &Tried| w.look(|w, _, _| w.prefs.drop.places(Drop::Code));
    let open = |w: &Tried| w.look(|w, _, _| w.menu == Some(Menu::Setting(Drop::Code)));
    let w = Tried::with(some())?;
    at(&w, Page::Appearance)?;
    let (button, _) = places(&w)?;
    w.click(button.center());
    assert!(open(&w)?);
    let (button, menu) = places(&w)?;
    assert!(menu.top() >= button.bottom(), "under its button: {menu:?} {button:?}");
    assert!(menu.right() <= button.right() + px(1.0) && menu.left() > px(0.0));
    w.click(button.center());
    assert!(!open(&w)?, "a second press shuts it");
    w.click(button.center());
    w.click(point(menu.center().x, menu.bottom() - px(12.0)));
    assert_eq!((look(&w)?.code, open(&w)?), (Some(TextSize::Larger), false));
    assert!(focused(&w, "code-size-tab")?);
    w.click(button.center());
    w.click(point(button.left() - px(200.0), button.top()));
    assert!(!open(&w)?, "a press beside it shuts it too");
    w.keys("ctrl-,")?;
    assert!(w.look(|w, _, _| w.menu.is_none())?);
    Ok(())
}

#[test]
fn the_code_size_menu_is_whole_in_the_lowest_window() -> Result<()> {
    let w = Tried::with(some())?;
    let (wide, tall) = crate::window::LEAST;
    w.screen.resizes(wide, tall);
    w.look(|w, _, cx| w.set_look(Type { size: TextSize::Larger, ..Workspace::t(cx) }, cx))?;
    at(&w, Page::Appearance)?;
    for _ in 0..3 {
        assert!(focus(&w, "code-size-tab")?);
        w.keys("enter")?;
        let (button, menu) = w.look(|w, _, _| w.prefs.drop.places(Drop::Code))?;
        assert!(menu.size.height > px(150.0), "{menu:?}");
        assert!(menu.top() >= px(0.0) && menu.bottom() <= px(tall), "{menu:?} by {button:?}");
        assert!(menu.left() >= px(0.0) && menu.right() <= px(wide), "{menu:?} by {button:?}");
        w.keys("escape pagedown")?;
    }
    Ok(())
}

#[test]
fn code_in_a_sentence_has_the_size_that_was_picked() -> Result<()> {
    let w = Tried::with(some())?;
    let face = |code, size| {
        w.look(|w, _, cx| w.set_look(Type { code, size, ..Workspace::t(cx) }, cx))?;
        w.settle();
        w.look(|_, _, _| crate::theme::code_face().to_string())
    };
    let own = face(None, TextSize::Default)?;
    let larger = face(Some(TextSize::Larger), TextSize::Default)?;
    let smaller = face(Some(TextSize::Small), TextSize::Default)?;
    assert!(own != larger && larger != smaller, "{own} {larger} {smaller}");
    assert_eq!(face(None, TextSize::Larger)?, own, "as the text again");
    Ok(())
}

#[test]
fn each_page_opens_at_its_top_and_says_when_there_is_more() -> Result<()> {
    let w = Tried::with(some())?;
    let scrolled = |w: &Tried| w.look(|w, _, _| w.settings_scroll.offset().y);
    let more = |w: &Tried| w.look(|w, _, _| beyond(&w.settings_scroll, w.prefs.hold.room()));
    at(&w, Page::Shortcuts)?;
    assert_eq!(more(&w)?, (false, true));
    w.keys("pagedown")?;
    assert_eq!(more(&w)?, (true, true));
    at(&w, Page::About)?;
    assert_eq!(scrolled(&w)?, px(0.0), "not where the page before was");
    w.keys("pagedown")?;
    assert!(scrolled(&w)? < px(0.0));
    w.keys("ctrl-, ctrl-,")?;
    assert_eq!(scrolled(&w)?, px(0.0), "nor where it was left");
    at(&w, Page::Models)?;
    assert_eq!(more(&w)?, (false, false));
    Ok(())
}

#[test]
fn a_page_is_no_wider_than_it_can_be_read() -> Result<()> {
    for (wide, most) in [(2560.0, 700.0), (1280.0, 700.0), (800.0, 580.0), (640.0, 480.0)] {
        let w = Tried::with(some())?;
        w.screen.widen(wide);
        at(&w, Page::Appearance)?;
        let sizes = w.look(|w, _, _| w.prefs.hold.drawn())?;
        assert!(sizes.size.width <= px(most) && sizes.size.width > px(300.0), "{wide}: {sizes:?}");
        assert!(sizes.right() <= px(wide), "{wide}: {sizes:?}");
    }
    Ok(())
}

#[test]
fn the_text_size_that_is_picked_stays_under_the_pointer() -> Result<()> {
    let sizes = |w: &Tried| w.look(|w, _, _| w.prefs.hold.drawn());
    let w = Tried::with(some())?;
    at(&w, Page::Appearance)?;
    let first = sizes(&w)?;
    for share in [0.2, 0.5, 0.8] {
        let y = first.top() + first.size.height * share;
        for pick in [3, 0, 3, 1, 2, 0, 1] {
            let quarter = first.size.width / 4.0;
            let press = point(first.left() + quarter * (pick as f32 + 0.5), y);
            w.click(press);
            assert_eq!(look(&w)?.size, TextSize::ALL[pick], "the press lands on it");
            let now = sizes(&w)?;
            assert_eq!((now.left(), now.size.width), (first.left(), first.size.width));
            let over = (y - now.top()) / now.size.height;
            assert!((over - share).abs() < 0.03, "{pick} at {share}: {over}");
            w.pass(100);
            let later = sizes(&w)?;
            assert!((later.top() - now.top()).abs() <= px(1.0), "and doesn't move after");
        }
    }
    Ok(())
}
