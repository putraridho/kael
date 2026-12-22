//! Cmd-K while it is typed in, tried: how tall it is, and what shows while the store looks.

use gpui::{px, Result};
use turnout_core::domain::session::NEW_CHAT;

use super::palette::{finds, some};
use super::Tried;

/// How tall it is, field and all.
fn tall(w: &Tried) -> Result<f32> {
    w.settle();
    w.look(|w, _, _| w.palette.as_ref().map_or(0.0, |p| f32::from(p.tall(px(34.0)))))
}

/// Opens it, types `text` with `ms` from letter to letter, and gives every height it had from the
/// first letter on, each once until it changed.
fn heights(w: &Tried, text: &str, ms: u64) -> Result<Vec<f32>> {
    w.keys("ctrl-k")?;
    let mut all = vec![tall(w)?];
    let mut looks = |for_ms: u64| -> Result<()> {
        for _ in 0..for_ms.div_ceil(50) {
            w.pass(50);
            let now = tall(w)?;
            if all.last() != Some(&now) {
                all.push(now);
            }
        }
        Ok(())
    };
    for letter in text.chars() {
        w.types(&letter.to_string());
        looks(ms)?;
    }
    looks(1000)?;
    w.keys("escape")?;
    Ok(all)
}

#[test]
fn it_gets_smaller_once_when_the_typing_is_over() -> Result<()> {
    let mut chats = some();
    chats[0].turns[0].answer = "invoice zebra7 jumps".into();
    let w = Tried::with(chats)?;
    for ms in [100, 200, 250] {
        for word in ["zebra7", "invoice pdf quotes", "gate", "striped", "jumps", "xqzz", "the no"] {
            let all = heights(&w, word, ms)?;
            assert!(all.len() <= 2, "{word:?}, a letter each {ms} ms: {all:?}");
            assert!(all.len() < 2 || all[1] < all[0], "{word:?}: {all:?}");
        }
    }
    assert!(heights(&w, "gate", 100)?[1] < 130.0, "as tall as its one row");
    Ok(())
}

#[test]
fn nothing_blinks_while_the_store_looks_for_what_is_nowhere() -> Result<()> {
    let w = Tried::with(some())?;
    w.keys("ctrl-k")?;
    w.types("xqzz");
    w.pass(600);
    let was = (tall(&w)?, finds(&w)?);
    assert!(was.1.is_empty());
    for letter in ["a", "b", "c", "d"] {
        w.types(letter);
        for _ in 0..5 {
            assert_eq!((tall(&w)?, finds(&w)?), was);
            assert!(!w.look(|w, _, _| w.palette.as_ref().is_some_and(|p| p.late()))?);
            w.pass(50);
        }
    }
    Ok(())
}

#[test]
fn a_store_that_takes_its_time_is_said_to_and_moves_nothing() -> Result<()> {
    let w = Tried::with(some())?;
    let late = |w: &Tried| w.look(|w, _, _| w.palette.as_ref().is_some_and(|p| p.late()));
    w.keys("ctrl-k")?;
    w.types("gate");
    w.pass(600);
    let rows = finds(&w)?;
    w.time.stalls(true);
    w.types("z");
    let was = tall(&w)?;
    w.pass(300);
    assert_eq!((finds(&w)?, late(&w)?), (rows.clone(), false), "what was there stays");
    w.pass(200);
    assert_eq!((finds(&w)?, late(&w)?, tall(&w)?), (rows.clone(), true, was));
    // It goes on being said while more is typed.
    w.types("z");
    assert_eq!((late(&w)?, tall(&w)?), (true, was));
    w.time.stalls(false);
    w.pass(300);
    assert_eq!((finds(&w)?.len(), late(&w)?), (0, false));
    Ok(())
}

#[test]
fn an_enter_that_waits_is_taken_back_by_any_other_key() -> Result<()> {
    let w = Tried::with(some())?;
    for key in ["ctrl-k", "ctrl-a", "left", "shift-home", "down"] {
        w.time.stalls(true);
        w.keys("ctrl-k")?;
        w.types("striped");
        w.keys("enter")?;
        w.keys(key)?;
        assert!(w.finds()?.is_some(), "{key}: it stays open");
        w.time.stalls(false);
        w.pass(300);
        // Whatever is typed on is typed here, in place of the words or beside them.
        w.types("gate");
        assert_eq!((w.keyboard_on()?, w.typed()?.as_str()), ("search", ""), "{key}");
        assert_eq!(w.on_screen()?, NEW_CHAT, "{key}");
        if key == "ctrl-k" {
            assert_eq!(finds(&w)?, ["> Port the gateway"], "the words were selected");
        }
        w.keys("escape")?;
    }
    Ok(())
}
