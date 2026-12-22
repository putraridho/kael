//! Chats on screen and behind it, tried.

use gpui::{point, px, Result};
use turnout_core::application::Update;
use turnout_core::domain::elsewhere::Place;
use turnout_core::domain::motion::Motion;
use turnout_core::domain::transcript::{Turn, TurnEnd, TurnEvent};

use super::{chat, turns, Tried};

fn table(rows: usize) -> String {
    let mut table = "| File | Before | After |\n|---|---|---|\n".to_owned();
    for i in 0..rows {
        table.push_str(&format!("| file{i}.rs | fails | reads |\n"));
    }
    table
}

#[test]
fn a_press_anywhere_in_a_long_table_only_presses() -> Result<()> {
    let long = chat("Tables", "/w/repo", 5, turns(1, &table(60)));
    let w = Tried::with(vec![long])?;
    w.click(w.row("Tables")?);
    w.pass(200);
    for _ in 0..12 {
        for y in (150..640).step_by(35) {
            w.click(point(px(450.0), px(y as f32)));
        }
        w.wheel(w.middle(), -150.0);
    }
    assert_eq!(w.on_screen()?, "Tables");
    Ok(())
}

/// A chat of prose, code and tables, whose heights are guessed at before they are laid out.
fn mixed(n: usize) -> Vec<Turn> {
    let prose = "A paragraph that takes a few lines in the window, one after the other. ".repeat(6);
    let code = format!("```rust\n{}```", "let row = parse(line)?;\n".repeat(30));
    let answers = [prose.clone(), format!("{prose}\n\n{code}"), table(12), format!("- one\n- two\n\n{prose}")];
    let mut mixed = turns(n, "");
    for (i, turn) in mixed.iter_mut().enumerate() {
        turn.answer.clone_from(&answers[i % answers.len()]);
    }
    mixed
}

/// How far the view is from the end of the chat.
fn left(w: &Tried) -> Result<f64> {
    w.look(|w, _, _| w.scroll.most() + w.scroll.y())
}

#[test]
fn end_goes_to_the_true_end_of_turns_that_came_in_behind() -> Result<()> {
    let w = Tried::moving(vec![chat("Long", "/w/repo", 5, mixed(60))], Motion::Full)?;
    w.click(w.row("Long")?);
    w.pass(200);
    for _ in 0..6 {
        w.wheel(w.middle(), -700.0);
    }
    // Another window adds a long answer.
    let mut came = mixed(70).split_off(60);
    for turn in &mut came {
        turn.answer = [mixed(4)[1].answer.as_str(), &table(40), &mixed(4)[3].answer].join("\n\n");
    }
    w.says(w.newest_engine(), Update::Followed {
        turns: came,
        place: Place::Terminal,
    });
    assert!(left(&w)? > 100.0, "the view stayed where it was");
    w.keys("end")?;
    w.rest();
    assert!(left(&w)? < 1.0, "{} px are left", left(&w)?);
    Ok(())
}

#[test]
fn end_goes_to_the_true_end_after_the_text_got_smaller() -> Result<()> {
    let w = Tried::moving(vec![chat("Long", "/w/repo", 5, mixed(80))], Motion::Full)?;
    w.click(w.row("Long")?);
    w.pass(200);
    for keys in ["ctrl--", "ctrl-=", "ctrl--"] {
        for _ in 0..6 {
            w.wheel(w.middle(), -700.0);
        }
        w.keys(keys)?;
        w.keys("end")?;
        w.rest();
        assert!(left(&w)? < 1.0, "{} px are left after {keys}", left(&w)?);
    }
    Ok(())
}

#[test]
fn what_an_engine_says_goes_to_its_own_chat() -> Result<()> {
    let w = Tried::with(vec![
        chat("One", "/w/repo", 5, turns(1, "first")),
        chat("Two", "/w/repo", 6, turns(1, "second")),
    ])?;
    w.click(w.row("One")?);
    let one = w.newest_engine();
    w.says(one, Update::Ready { came: Vec::new(), context: None });
    w.types("go");
    w.keys("enter")?;
    w.says(one, Update::Turn(TurnEvent::Text("for the first".into())));
    w.click(w.row("Two")?);
    w.says(one, Update::Turn(TurnEvent::Text(", behind".into())));
    w.says(one, Update::Turn(TurnEvent::Ended(TurnEnd::Done)));
    let last = |w: &Tried| w.look(|w, _, _| w.session.turns.last().map(|t| t.answer.clone()));
    assert_eq!((w.on_screen()?.as_str(), last(&w)?.as_deref()), ("Two", Some("second")));
    w.click(w.row("One")?);
    assert_eq!(last(&w)?.as_deref(), Some("for the first, behind"));
    Ok(())
}

#[test]
fn a_find_opens_at_its_turn_though_that_was_not_read_yet() -> Result<()> {
    let w = Tried::with(vec![chat("Long", "/w/repo", 5, turns(200, "an answer"))])?;
    w.keys("ctrl-f")?;
    w.types("37");
    w.pass(300);
    w.keys("enter")?;
    w.pass(300);
    assert_eq!(w.on_screen()?, "Long");
    let top = w.look(|w, _, _| w.scroll.at_top().map(|(key, _)| key.turn))?;
    assert!(top.is_some_and(|turn| (30..=37).contains(&turn)), "{top:?}");
    w.keys("end")?;
    w.pass(300);
    let top = w.look(|w, _, _| w.scroll.at_top().map(|(key, _)| key.turn))?;
    assert!(top.is_some_and(|turn| turn > 180), "{top:?}");
    Ok(())
}
