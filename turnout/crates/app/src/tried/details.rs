//! The panel on the right, tried: what it says of the AIs, the room it leaves the chat, and the
//! buttons of the changes view that are greyed out.

use gpui::{point, px, Pixels, Point, Result};
use turnout_core::application::{Command, PlanRow, Provider, Update};
use turnout_core::domain::asks::Approval;
use turnout_core::domain::diff::FileDiff;
use turnout_core::domain::plan::{Plan, PlanStep};
use turnout_core::domain::motion::Motion;
use turnout_core::domain::team::{Worker, WorkerState};
use turnout_core::domain::transcript::{Edit, Step, StepState, Turn, TurnEnd, TurnEvent};
use turnout_core::infrastructure::diff::Diffs;
use turnout_core::infrastructure::engine::now_ms;

use super::platform::WIDE;
use super::{chat, turns, Tried};
use crate::theme::TextSize;
use crate::window::{Centre, Workspace};

/// Which of these `engine` was told to do.
fn told(w: &Tried, engine: usize, wanted: impl Fn(&Command) -> bool) -> usize {
    let engines = w.engines.borrow();
    engines.get(engine).map_or(0, |e| e.told.iter().filter(|c| wanted(c)).count())
}

/// Presses all over the top of the changes view, where its buttons are, with the files in `diffs`
/// each time: a press that starts a turn has it end.
fn press_the_buttons(w: &Tried, engine: usize, diffs: &Diffs) -> Result<()> {
    for x in (280..980).step_by(28) {
        w.click(point(px(x as f32), px(140.0)));
        if w.look(|w, _, _| w.session.busy())? {
            w.says(engine, Update::Turn(TurnEvent::Ended(TurnEnd::Done)));
        }
        w.look(|w, _, cx| {
            w.centre = Centre::Changes;
            w.diffs = Some(diffs.clone());
            w.session.undoable = true;
            cx.notify();
        })?;
        w.settle();
    }
    Ok(())
}

/// A chat in the changes view, with a turn to undo.
fn changes() -> Result<(Tried, usize)> {
    let w = Tried::with(vec![chat("One", "/w/repo", 5, turns(1, "done"))])?;
    w.click(w.row("One")?);
    let engine = w.newest_engine();
    w.says(engine, Update::Ready { came: Vec::new(), context: None });
    w.says(engine, Update::Undoable(true));
    w.look(|w, _, cx| w.show_changes(cx))?;
    w.settle();
    Ok((w, engine))
}

#[test]
fn a_grey_button_does_nothing() -> Result<()> {
    let undo = |c: &Command| matches!(c, Command::Undo);
    let commit = |c: &Command| matches!(c, Command::Canned { ask: turnout_core::application::Canned::Commit, .. });
    // Nothing changed: Undo and Commit are both grey.
    let none = Diffs::Files { changed: vec![], outside: vec![] };
    let (w, engine) = changes()?;
    w.look(|w, _, _| w.diffs = Some(none.clone()))?;
    press_the_buttons(&w, engine, &none)?;
    assert_eq!((told(&w, engine, undo), told(&w, engine, commit)), (0, 0));
    // The same presses with a file to put back and commit do both.
    let file = FileDiff { path: "a.txt".into(), added: 1, ..FileDiff::default() };
    let one = Diffs::Files { changed: vec![file], outside: vec![] };
    let (w, engine) = changes()?;
    press_the_buttons(&w, engine, &one)?;
    assert!(told(&w, engine, undo) > 0 && told(&w, engine, commit) > 0);
    Ok(())
}

#[test]
fn a_commit_counts_and_takes_only_what_is_in_the_repository() -> Result<()> {
    let commit = |c: &Command| matches!(c, Command::Canned { ask: turnout_core::application::Canned::Commit, .. });
    let undo = |c: &Command| matches!(c, Command::Undo);
    let edited = |path: &str| Step {
        edit: Some(Edit { path: path.into(), added: 1, removed: 0 }),
        state: StepState::Done,
        label: "Edit".into(),
        output: String::new(),
    };
    let (note, file) = ("/home/me/note.md", FileDiff { path: "a.txt".into(), added: 1, ..FileDiff::default() });
    let with = |diffs: &Diffs| -> Result<_> {
        let (w, engine) = changes()?;
        w.look(|w, _, _| {
            let mut turn = turns(1, "done").remove(0);
            turn.steps = vec![edited("a.txt"), edited(note)];
            w.session.turns.push(turn);
            w.diffs = Some(diffs.clone());
        })?;
        let paths = |all: Vec<Edit>| all.into_iter().map(|e| e.path).collect::<Vec<_>>();
        let listed = w.look(|w, _, _| (paths(w.changed_files()), paths(w.outside_files())))?;
        press_the_buttons(&w, engine, diffs)?;
        Ok((listed, told(&w, engine, commit) > 0, told(&w, engine, undo) > 0))
    };
    let (a, out) = (|| "a.txt".to_owned(), || note.to_owned());
    let both = Diffs::Files { changed: vec![file], outside: vec![out()] };
    assert_eq!(with(&both)?, ((vec![a(), out()], vec![out()]), true, true));
    // The note alone is nothing to commit, and git may not be able to say.
    let only = Diffs::Files { changed: vec![], outside: vec![out()] };
    assert_eq!(with(&only)?, ((vec![out()], vec![out()]), false, true));
    assert_eq!(with(&Diffs::Unread)?, ((vec![a(), out()], vec![]), false, true));
    Ok(())
}

#[test]
fn a_press_a_button_went_grey_under_is_over() -> Result<()> {
    let undo = |c: &Command| matches!(c, Command::Undo);
    let one = Diffs::Files { changed: vec![FileDiff { path: "a.txt".into(), added: 1, ..FileDiff::default() }], outside: vec![] };
    let (w, engine) = changes()?;
    w.look(|w, _, _| w.diffs = Some(one.clone()))?;
    w.settle();
    let again = |w: &Tried| {
        w.look(|w, _, cx| {
            w.centre = Centre::Changes;
            w.diffs = Some(one.clone());
            w.session.undoable = true;
            cx.notify();
        })
    };
    let mut at = point(px(0.0), px(0.0));
    for x in (280..980).step_by(14) {
        at = point(px(x as f32), px(140.0));
        w.click(at);
        if told(&w, engine, undo) > 0 {
            break;
        }
        again(&w)?;
        w.settle();
    }
    assert_eq!(told(&w, engine, undo), 1, "a press reaches Undo");
    w.holds_down(at);
    let mut running = turns(1, "").remove(0);
    running.end = None;
    w.look(|w, _, cx| {
        w.session.turns.push(running);
        cx.notify();
    })?;
    w.settle();
    assert!(w.look(|w, _, _| w.session.busy())?);
    w.lets_up(at);
    w.says(engine, Update::Turn(TurnEvent::Ended(TurnEnd::Done)));
    again(&w)?;
    w.settle();
    assert_eq!(told(&w, engine, undo), 1);
    // A press that began elsewhere does nothing, and a whole one does.
    w.drags(point(px(600.0), px(600.0)), at);
    assert_eq!(told(&w, engine, undo), 1);
    w.click(at);
    assert_eq!(told(&w, engine, undo), 2);
    Ok(())
}

/// Claude, past its limit until `back_ms`, and an AI that needs a key first.
fn two(back_ms: Option<u64>) -> Vec<Provider> {
    let ai = |id: &str, name: &str, ready, detail: &str, back_ms| Provider {
        id: id.into(),
        name: name.into(),
        ready,
        detail: detail.into(),
        back_ms,
        guess: false,
        set_up: ready,
        off: false,
        sign_in: None,
    };
    vec![
        ai("claude", "Claude", true, "max", back_ms),
        ai("deepseek", "DeepSeek", false, "set DEEPSEEK_API_KEY", None),
    ]
}

#[test]
fn usage_says_that_a_limit_was_reached_and_until_when() -> Result<()> {
    let reading = |used| PlanRow {
        provider: "Claude".into(),
        window: "five_hour".into(),
        used,
        resets_ms: Some(now_ms() + 3_600_000),
        other: None,
    };
    let w = Tried::with(vec![])?;
    let engine = w.newest_engine();
    let shown = |w: &Tried| {
        w.look(|w, _, _| {
            let rows = w.plan_rows(now_ms()).into_iter();
            rows.map(|r| (r.name, r.windows.first().map(|w| w.used), r.limit.is_some())).collect::<Vec<_>>()
        })
    };
    w.says(engine, Update::Plans(vec![reading(84)]));
    w.says(engine, Update::Providers(two(None)));
    assert_eq!(shown(&w)?, [("Claude".to_owned(), Some(84), false)]);
    // A reading from before the limit no longer holds; one that has it does.
    w.says(engine, Update::Providers(two(Some(now_ms() + 7_200_000))));
    assert_eq!(shown(&w)?, [("Claude".to_owned(), None, true)]);
    w.says(engine, Update::Plans(vec![reading(100)]));
    assert_eq!(shown(&w)?, [("Claude".to_owned(), Some(100), true)]);
    // With no reading at all, the limit still shows, until it's over.
    w.says(engine, Update::Plans(vec![]));
    assert_eq!(shown(&w)?, [("Claude".to_owned(), None, true)]);
    w.says(engine, Update::Providers(two(Some(now_ms() - 1))));
    assert_eq!(shown(&w)?, []);
    // One that is turned off as well is still past it.
    let mut off = two(Some(now_ms() + 7_200_000));
    off[0].ready = false;
    w.says(engine, Update::Providers(off));
    assert_eq!(shown(&w)?, [("Claude".to_owned(), None, true)]);
    Ok(())
}

#[test]
fn check_models_opens_the_list_of_ais_and_goes_to_it() -> Result<()> {
    let w = Tried::with(vec![chat("One", "/w/repo", 5, turns(1, "done"))])?;
    w.click(w.row("One")?);
    let engine = w.newest_engine();
    w.says(engine, Update::Ready { came: Vec::new(), context: None });
    w.says(engine, Update::Providers(two(None)));
    w.look(|w, _, cx| {
        let mut turn = Turn::new("hello", vec![], now_ms());
        turn.apply(TurnEvent::Ended(TurnEnd::NoRoute("[error] Nothing can take this turn.".into())), now_ms());
        w.session.turns.push(turn);
        cx.notify();
    })?;
    // Usage fills a low window, so the list is far under its edge.
    let reading = |i: usize| PlanRow {
        provider: format!("AI {i}"),
        window: "five_hour".into(),
        used: 10,
        resets_ms: None,
        other: None,
    };
    w.says(engine, Update::Plans((0..12).map(reading).collect()));
    w.screen.resizes(1280.0, 600.0);
    w.pass(400);
    let listed = |w: &Tried| {
        w.look(|w, _, _| {
            let list = w.details_scroll.bounds_for_item(w.models_item()).unwrap_or_default();
            let top = f32::from(list.top() + w.details_scroll.offset().y);
            let open = w.details_shown() && w.folds.contains(crate::details::MODELS);
            (open, list.size.height > px(60.0), top < 520.0)
        })
    };
    assert_eq!(listed(&w)?, (false, false, false));
    w.look(|w, _, _| w.right_open = false)?;
    w.pass(400);
    w.look(|w, _, cx| w.check_models(cx))?;
    w.settle();
    assert_eq!(listed(&w)?, (true, true, true));
    // A second press leaves it open.
    w.look(|w, _, cx| w.check_models(cx))?;
    w.settle();
    assert_eq!(listed(&w)?, (true, true, true));
    Ok(())
}

/// Where a press stops the turn `engine` runs, of the places a grid over the window's lower
/// part has.
fn stop_is_at(w: &Tried, engine: usize, wide: f32, tall: f32) -> Option<Point<Pixels>> {
    let stops = |w: &Tried| told(w, engine, |c| matches!(c, Command::Stop));
    let before = stops(w);
    for up in (20..100).step_by(10) {
        for x in (wide as i32 * 2 / 5..wide as i32 - 20).rev().step_by(12) {
            let at = point(px(x as f32), px(tall - up as f32));
            w.click(at);
            if stops(w) > before {
                return Some(at);
            }
        }
    }
    None
}

#[test]
fn what_is_over_the_buttons_never_pushes_stop_out() -> Result<()> {
    let default = TextSize::Default;
    for (wide, tall, size, lines, queued, files) in [
        (1280.0, 720.0, default, 1, 0, 0),
        (1280.0, 600.0, default, 1, 0, 0),
        (1280.0, 720.0, default, 12, 8, 0),
        (640.0, 600.0, default, 12, 8, 0),
        (640.0, 600.0, TextSize::Larger, 12, 0, 0),
        (640.0, 600.0, TextSize::Larger, 12, 8, 0),
        (640.0, 600.0, default, 5, 0, 6),
        (640.0, 600.0, TextSize::Larger, 9, 7, 2),
        (1000.0, 660.0, TextSize::Larger, 9, 7, 1),
        (1280.0, 720.0, TextSize::Larger, 5, 0, 4),
    ] {
        let w = Tried::with(vec![])?;
        let engine = w.newest_engine();
        w.says(engine, Update::Ready { came: Vec::new(), context: None });
        w.types("go");
        w.keys("enter")?;
        let step = |id| PlanStep { id, text: format!("step {id}"), ..PlanStep::default() };
        w.says(engine, Update::Plan(Plan { title: "Export".into(), steps: (1..9).map(step).collect(), removed: vec![] }));
        let worker = |n: usize| Worker {
            id: n.to_string(),
            role: format!("Part {n}"),
            provider: "claude".into(),
            state: WorkerState::Running,
            doing: "Reading a.txt".into(),
            age_ms: 1_000,
            took_over_from: None,
            files: vec![],
        };
        w.says(engine, Update::Workers((0..14).map(worker).collect()));
        for i in 0..queued {
            w.types(&format!("later {i}"));
            w.keys("enter")?;
        }
        w.look(|w, _, cx| {
            let t = Workspace::t(cx);
            cx.set_global(crate::theme::Type { size, ..t });
            w.attachments = (0..files).map(|i| format!("/w/repo/picture-{i}.png")).collect();
            let text = vec!["a line"; lines].join("\n");
            w.composer.update(cx, |a, cx| a.set_text(&text, cx));
            cx.notify();
        })?;
        w.screen.resizes(wide, tall);
        w.pass(600);
        let case = format!("{wide} by {tall}, {size:?}, {lines} lines, {queued} queued, {files} files");
        assert_eq!(w.look(|w, _, _| w.session.queue.len())?, queued, "{case}");
        let chat = w.look(|w, _, _| f32::from(w.scroll.bounds().size.height))?;
        assert!(tall < 700.0 || queued > 0 || files > 0 || chat > 40.0, "{case}: the chat has {chat}");
        assert!(stop_is_at(&w, engine, wide, tall).is_some(), "{case}: Stop is out of reach");
    }
    Ok(())
}

#[test]
fn a_dragged_edge_starts_from_where_it_shows() -> Result<()> {
    let w = Tried::with(vec![])?;
    w.look(|w, _, cx| {
        (w.left_width, w.right_width) = (560.0, 600.0);
        cx.notify();
    })?;
    w.settle();
    let shown = |w: &Tried| w.look(|w, _, cx| w.side_widths(Workspace::t(cx), WIDE));
    assert_eq!(shown(&w)?, (560.0, 300.0));
    // Details' edge goes with the pointer, not from the 600 it was left at.
    w.drags(point(px(980.0), px(400.0)), point(px(1000.0), px(400.0)));
    assert_eq!(shown(&w)?, (560.0, 280.0));
    // It gives way first, and gets back first what Sessions gives up.
    w.look(|w, _, _| w.right_width = 600.0)?;
    w.settle();
    w.drags(point(px(560.0), px(400.0)), point(px(360.0), px(400.0)));
    assert_eq!(shown(&w)?, (360.0, 500.0));
    // Dragged with Details hidden, Sessions leaves its width alone.
    w.look(|w, _, _| w.right_open = false)?;
    w.pass(400);
    w.drags(point(px(360.0), px(400.0)), point(px(300.0), px(400.0)));
    assert_eq!(w.look(|w, _, _| (w.left_width, w.right_width))?, (300.0, 600.0));
    Ok(())
}

#[test]
fn a_panel_on_its_way_out_leaves_the_chat_in_view() -> Result<()> {
    for hidden in [true, false] {
        let w = Tried::moving(vec![], Motion::Full)?;
        w.screen.resizes(1100.0, 800.0);
        w.look(|w, _, cx| {
            (w.left_width, w.right_width) = (560.0, 600.0);
            cx.notify();
        })?;
        w.rest();
        w.look(|w, _, cx| {
            if hidden { w.right_open = false } else { w.left_open = false }
            cx.notify();
        })?;
        let mut least = f32::MAX;
        for _ in 0..80 {
            std::thread::sleep(std::time::Duration::from_millis(5));
            w.settle();
            let chat = w.look(|w, _, cx| {
                let (left, right) = w.side_widths(Workspace::t(cx), 1100.0);
                1100.0 - left * w.sliding.0.get() - right * w.sliding.1.get()
            })?;
            least = least.min(chat);
        }
        assert!(least > 380.0, "the chat went down to {least}");
        // At rest the one left has its own width, as if alone.
        let alone = w.look(|w, _, cx| w.side_widths(Workspace::t(cx), 1100.0))?;
        assert_eq!(if hidden { alone.0 } else { alone.1 }, if hidden { 560.0 } else { 600.0 });
    }
    Ok(())
}

#[test]
fn the_plan_and_workers_step_aside_for_a_card_in_a_low_window() -> Result<()> {
    let w = Tried::with(vec![])?;
    let engine = w.newest_engine();
    w.says(engine, Update::Ready { came: Vec::new(), context: None });
    w.types("go");
    w.keys("enter")?;
    let fits = |w: &Tried| w.look(|w, _, cx| w.cards_fit(Workspace::t(cx)));
    w.screen.resizes(640.0, 500.0);
    w.pass(100);
    assert!(fits(&w)?, "nothing waits");
    w.look(|w, _, _| w.attachments = vec!["/w/repo/a.png".into(); 5])?;
    w.look(|w, _, _| w.window_height = px(280.0))?;
    assert!(!fits(&w)?, "files need the room");
    w.look(|w, _, _| w.attachments.clear())?;
    w.pass(100);
    w.says(engine, Update::Approval(Approval { id: 1, tool: "Bash".into(), summary: "ls".into(), ..Approval::default() }));
    assert!(!fits(&w)?);
    w.screen.resizes(640.0, 700.0);
    w.pass(100);
    assert!(fits(&w)?, "a higher window has room for all");
    Ok(())
}
