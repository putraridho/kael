//! What must not get lost, tried: a command that is run again, a summary, and the files a chat
//! changed.

use gpui::Result;
use turnout_core::application::{Canned, Command, Update};
use turnout_core::domain::diff::{DiffLine, FileDiff, LineKind};
use turnout_core::domain::transcript::{Changed, Edit, Ran, Step, StepState, Turn, TurnEnd, TurnEvent};
use turnout_core::infrastructure::diff::Diffs;

use super::{chat, turns, Tried};
use crate::window::Centre;

/// A chat with two answers, and its engine.
fn one(last: impl FnOnce(&mut Turn)) -> Result<(Tried, usize)> {
    let mut held = turns(2, "done");
    held.last_mut().map(last);
    let w = Tried::with(vec![chat("One", "/w/repo", 5, held)])?;
    w.click(w.row("One")?);
    let engine = w.newest_engine();
    w.says(engine, Update::Ready { came: Vec::new(), context: None });
    Ok((w, engine))
}

/// The last thing `engine` was told that starts a turn.
fn asked(w: &Tried, engine: usize) -> Option<Command> {
    let starts = |c: &&Command| matches!(c, Command::Send { .. } | Command::Canned { .. } | Command::Compact { .. } | Command::Shell { .. });
    w.engines.borrow().get(engine)?.told.iter().rfind(starts).cloned()
}

fn ends(w: &Tried, engine: usize, end: TurnEnd) {
    w.says(engine, Update::Turn(TurnEvent::Ended(end)));
}

fn failed() -> TurnEnd {
    TurnEnd::Failed("It broke.".into())
}

#[test]
fn try_again_runs_the_command_again() -> Result<()> {
    let (w, engine) = one(|_| {})?;
    let words = || Some("only a.txt".to_owned());
    for (ask, words) in [(Canned::Commit, words()), (Canned::Commit, None), (Canned::PullRequest, None)] {
        w.look(|w, _, cx| w.ask_canned(ask, words.clone(), cx))?;
        let first = asked(&w, engine);
        ends(&w, engine, failed());
        let before = w.look(|w, _, _| w.session.turns.count())?;
        w.look(|w, _, cx| w.retry(cx))?;
        assert_eq!(w.look(|w, _, _| w.session.turns.count())?, before + 1);
        assert!(matches!(&first, Some(Command::Canned { .. })));
        assert_eq!(asked(&w, engine), first, "the same again");
        assert_eq!(w.engines.borrow()[engine].told.iter().filter(|c| Some(*c) == first.as_ref()).count(), 2);
        ends(&w, engine, TurnEnd::Done);
    }
    w.look(|w, _, cx| w.compact(Some("the API".into()), cx))?;
    ends(&w, engine, TurnEnd::Stopped);
    w.look(|w, _, cx| w.retry(cx))?;
    assert_eq!(asked(&w, engine), Some(Command::Compact { focus: Some("the API".into()) }));
    assert!(w.look(|w, _, _| w.session.turns.last().is_some_and(Turn::sums_up))?);
    Ok(())
}

#[test]
fn try_again_knows_a_command_in_a_chat_opened_again() -> Result<()> {
    let (w, engine) = one(|t| {
        t.prompt = "Commit the changes: only a.txt".into();
        t.ran = Some(Ran::Git(Canned::Commit, Some("only a.txt".into())));
        t.end = Some(failed());
    })?;
    w.look(|w, _, cx| w.retry(cx))?;
    assert!(matches!(asked(&w, engine), Some(Command::Canned { ask: Canned::Commit, words: Some(w), .. }) if w == "only a.txt"));
    // The same words from the person are a message.
    let (w, engine) = one(|t| {
        t.prompt = "Commit the changes".into();
        t.end = Some(failed());
    })?;
    w.look(|w, _, cx| w.retry(cx))?;
    assert!(matches!(asked(&w, engine), Some(Command::Send { text, .. }) if text == "Commit the changes"));
    Ok(())
}

#[test]
fn a_summary_is_not_summed_up_again() -> Result<()> {
    let (w, engine) = one(|_| {})?;
    let compacts = |w: &Tried| w.engines.borrow()[engine].told.iter().filter(|c| matches!(c, Command::Compact { .. })).count();
    w.look(|w, _, cx| w.compact(None, cx))?;
    w.says(engine, Update::Compacted { turns: 2 });
    ends(&w, engine, TurnEnd::Done);
    assert_eq!(w.look(|w, _, _| w.session.turns.count())?, 1);
    w.look(|w, _, _| w.session.turns.last_mut().map(|t| t.answer = "A summary.".into()))?;
    w.look(|w, _, cx| w.compact(None, cx))?;
    assert_eq!(compacts(&w), 1);
    // What a command of the person's printed waits for the next message as well.
    w.look(|w, _, _| w.session.turns.push(Turn { end: Some(TurnEnd::Done), ..Turn::new("!ls", vec![], 9) }))?;
    assert!(!w.look(|w, _, _| w.can_compact())?);
    w.look(|w, _, _| w.session.turns.push(Turn { answer: "Done.".into(), end: Some(TurnEnd::Done), ..Turn::new("go on", vec![], 10) }))?;
    w.look(|w, _, cx| w.compact(None, cx))?;
    assert_eq!(compacts(&w), 2);
    Ok(())
}

#[test]
fn a_message_that_waited_for_the_summary_follows_it() -> Result<()> {
    let (w, engine) = one(|_| {})?;
    w.look(|w, _, cx| w.compact(None, cx))?;
    w.look(|w, window, cx| {
        w.composer.update(cx, |a, cx| a.set_text("and now", cx));
        w.submit(window, cx);
    })?;
    w.says(engine, Update::Compacted { turns: 2 });
    ends(&w, engine, TurnEnd::Done);
    let shown: Vec<String> = w.look(|w, _, _| w.session.turns.iter().map(|t| t.prompt.clone()).collect())?;
    assert_eq!(shown, ["Compact the chat", "and now"]);
    Ok(())
}

#[test]
fn files_that_commands_changed_are_the_chats_too() -> Result<()> {
    let (w, engine) = one(|_| {})?;
    let diff_can = |w: &Tried| w.look(|w, _, cx| w.state_now(cx).changed);
    let paths = |w: &Tried| -> Result<Vec<String>> { w.look(|w, _, _| w.edited_files().into_iter().map(|e| e.path).collect()) };
    assert!(!diff_can(&w)?);
    w.look(|w, window, cx| {
        w.composer.update(cx, |a, cx| a.set_text("format it", cx));
        w.submit(window, cx);
    })?;
    let files = vec![Edit { path: "/w/repo/a.rs".into(), added: 2, removed: 0 }];
    w.says(engine, Update::Turn(TurnEvent::Changed(Changed { folder: "/w/repo".into(), files, more: 7, shared: false })));
    ends(&w, engine, TurnEnd::Done);
    assert!(diff_can(&w)?);
    assert_eq!(paths(&w)?, ["/w/repo/a.rs"]);
    // Committed since, they can still be looked at: that says so, and reads git again.
    let none = Diffs::Files { changed: vec![], outside: vec![] };
    w.look(|w, _, _| w.diffs = Some(none))?;
    assert!(diff_can(&w)?);
    // A summary in place of the chat leaves the files as changed as they were.
    w.look(|w, _, cx| w.compact(None, cx))?;
    w.says(engine, Update::Compacted { turns: 3 });
    ends(&w, engine, TurnEnd::Done);
    assert_eq!(paths(&w)?, ["/w/repo/a.rs"]);
    Ok(())
}

#[test]
fn files_of_another_chat_in_the_folder_are_not_this_ones() -> Result<()> {
    let started = |prompt: &str| Turn::new(prompt, vec![], 1_000);
    let edit = |path: &str| Edit { path: path.into(), added: 1, removed: 0 };
    let changed = |shared| Changed {
        folder: "/w/repo".into(),
        files: vec![edit("/w/repo/a.rs"), edit("/w/repo/b.rs")],
        more: 0,
        shared,
    };
    let step = |w: &Tried, engine, path: &str| {
        w.says(engine, Update::Turn(TurnEvent::StepStarted("Edit".into())));
        w.says(engine, Update::Turn(TurnEvent::Edited(edit(path))));
        w.says(engine, Update::Turn(TurnEvent::StepFinished { ok: true, output: String::new() }));
    };
    let open = |w: &Tried, title: &str, folder: &str| -> Result<usize> {
        w.click(w.row(title)?);
        let engine = w.newest_engine();
        w.says(engine, Update::Ready { came: Vec::new(), context: None });
        w.look(|w, _, _| {
            assert_eq!(w.session.folder, folder);
            w.session.turns.push(started("go"));
        })?;
        Ok(engine)
    };
    let w = Tried::with(vec![
        chat("One", "/w/repo", 5, turns(1, "done")),
        chat("Two", "/w/repo", 4, turns(1, "done")),
        chat("Three", "/w/else", 3, turns(1, "done")),
    ])?;
    let one = open(&w, "One", "/w/repo")?;
    step(&w, one, "a.rs");
    let three = open(&w, "Three", "/w/else")?;
    step(&w, three, "/w/repo/b.rs");
    let two = open(&w, "Two", "/w/repo")?;
    // What it did before is no news to the others.
    w.look(|w, _, _| {
        let step = Step { label: "Edit b.rs".into(), state: StepState::Done, output: String::new(), edit: Some(edit("b.rs")) };
        let before = Turn { steps: vec![step], end: Some(TurnEnd::Done), took_ms: Some(5), ..Turn::new("before", vec![], 100) };
        if let Some(last) = w.session.turns.last_mut() {
            *last = before;
        }
        w.session.turns.push(started("go"));
    })?;
    // The one on screen, with the other behind it.
    w.says(two, Update::Turn(TurnEvent::Changed(changed(false))));
    let last = |w: &Tried| w.look(|w, _, _| w.session.turns.last().cloned().unwrap_or_default());
    let turn = last(&w)?;
    assert_eq!(turn.files(), [edit("/w/repo/b.rs")]);
    assert!(turn.changed_shared && !turn.can_put_back());
    ends(&w, two, TurnEnd::Done);
    // And the one behind, with the other on screen: nothing there says it edited these.
    w.says(one, Update::Turn(TurnEvent::Changed(changed(false))));
    ends(&w, one, TurnEnd::Done);
    w.click(w.row("One")?);
    let turn = last(&w)?;
    assert_eq!(turn.files().iter().map(|f| f.path.as_str()).collect::<Vec<_>>(), ["a.rs", "/w/repo/b.rs"]);
    assert!(!turn.changed_shared, "the other ran no step");
    Ok(())
}

#[test]
fn hundreds_of_changed_files_are_named_in_few_words() -> Result<()> {
    let (w, engine) = one(|_| {})?;
    w.look(|w, _, _| w.session.turns.push(Turn::new("format it", vec![], 9)))?;
    let paths: Vec<String> = (0..200).map(|i| format!("src/{i}.rs")).collect();
    let files = paths.iter().map(|p| Edit { path: p.clone(), added: 1, removed: 0 }).collect();
    w.says(engine, Update::Turn(TurnEvent::Changed(Changed { folder: "/w/repo".into(), files, more: 30, shared: false })));
    ends(&w, engine, TurnEnd::Done);
    assert_eq!(w.look(|w, _, _| w.how_many(w.changed_files().len()))?, "200+ files");
    let line = |i: u32| DiffLine { kind: LineKind::Added, old: None, new: Some(i), text: "x".into() };
    let one = |p: &String| FileDiff { path: p.clone(), added: 3, lines: (1..4).map(line).collect(), ..FileDiff::default() };
    let changed: Vec<FileDiff> = paths.iter().map(one).collect();
    let tall = |w: &Tried, at| w.look(|w, _, _| w.changes_scroll.bounds_for_item(at).map_or(0.0, |b| f32::from(b.size.height)));
    w.look(|w, _, cx| {
        w.centre = Centre::Changes;
        w.diffs = Some(Diffs::Files { changed, outside: vec![] });
        cx.notify();
    })?;
    w.settle();
    let folded = tall(&w, 150)?;
    assert!(folded > 0.0 && folded < tall(&w, 0)?, "only its name shows: {folded}");
    // One of the later ones opens when it is asked for.
    w.look(|w, _, cx| {
        w.diff_open.insert("src/150.rs".into());
        cx.notify();
    })?;
    w.settle();
    assert!(tall(&w, 150)? > folded + 20.0, "{folded}");
    // Committed, and one of them changed again.
    let again = FileDiff { path: "src/1.rs".into(), added: 1, ..FileDiff::default() };
    w.look(|w, _, _| w.diffs = Some(Diffs::Files { changed: vec![again], outside: vec![] }))?;
    assert_eq!(w.look(|w, _, _| w.how_many(w.changed_files().len()))?, "1 file");
    Ok(())
}

#[test]
fn a_command_waits_for_a_turn_that_runs_in_the_terminal() -> Result<()> {
    use turnout_core::domain::elsewhere::{Elsewhere, Place, RunningThere};
    let (w, engine) = one(|_| {})?;
    let there = RunningThere { place: Place::Terminal, prompt: "hi".into(), doing: String::new(), started_ms: 1, by: String::new() };
    w.says(engine, Update::Elsewhere(Elsewhere { turn: Some(there), ..Elsewhere::default() }));
    w.look(|w, _, cx| {
        w.compact(None, cx);
        w.ask_canned(Canned::Commit, None, cx);
    })?;
    assert_eq!(asked(&w, engine), None);
    assert!(w.look(|w, _, _| w.notice.clone())?.is_some_and(|n| n.contains("in the terminal")));
    w.says(engine, Update::Elsewhere(Elsewhere::default()));
    w.look(|w, _, cx| w.compact(None, cx))?;
    assert!(asked(&w, engine).is_some());
    // The terminal has the chat from before the summary: this one is open here alone.
    w.look(|w, _, _| w.session.elsewhere.open_in = Some(Place::Terminal))?;
    w.says(engine, Update::Compacted { turns: 2 });
    assert_eq!(w.look(|w, _, _| w.session.elsewhere.place())?, None);
    Ok(())
}

#[test]
fn a_message_that_no_model_took_has_nothing_to_sum_up() -> Result<()> {
    let w = Tried::with(vec![chat("One", "/w/repo", 5, vec![Turn { end: Some(TurnEnd::NoRoute("Limits.".into())), ..Turn::new("hi", vec![], 1) }])])?;
    w.click(w.row("One")?);
    assert!(!w.look(|w, _, _| w.can_compact())?);
    Ok(())
}

#[test]
fn a_long_line_of_a_diff_takes_the_rows_it_needs() -> Result<()> {
    let (w, _) = one(|_| {})?;
    let height = |text: String| -> Result<f32> {
        let line = |text: String| DiffLine { kind: LineKind::Added, old: None, new: Some(1), text };
        let file = FileDiff { path: "a.txt".into(), added: 1, lines: vec![line(text)], ..FileDiff::default() };
        w.look(|w, _, cx| {
            w.centre = Centre::Changes;
            w.session.turns.push(Turn {
                end: Some(TurnEnd::Done),
                changed: vec![Edit { path: "a.txt".into(), added: 1, removed: 0 }],
                ..Turn::default()
            });
            w.diffs = Some(Diffs::Files { changed: vec![file], outside: vec![] });
            cx.notify();
        })?;
        w.settle();
        w.look(|w, _, _| w.changes_scroll.bounds_for_item(0).map_or(0.0, |b| f32::from(b.size.height)))
    };
    let short = height("one".into())?;
    assert!(short > 0.0);
    assert!(height("word ".repeat(80))? > short + 20.0);
    // One word with no place to break, as in a minified file.
    assert!(height("x".repeat(400))? > short + 20.0);
    assert!(height("x".repeat(500_000))? < 4_000.0, "but no more than a person reads");
    Ok(())
}
