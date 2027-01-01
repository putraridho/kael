//! A worker watched in the chat pane's place: who it is and how long it has run, then every
//! step it has logged (tool calls, what they returned, its reasoning and what it wrote).

use kael_shared::domain::kbd::{cap, text};
use kael_orchestration::domain::worker_step::WorkerStep;
use kael_orchestration::domain::worker_pilot::PilotQuestion;

use crate::app::screen_state::{App, QuestionRoom, WorkerView};
use crate::render::look::{gutter, keys, titled, Line, Look, GUTTER};
use crate::render::wrap::wrap_to_width;
use crate::render::{clean, display_width, strip_ansi, truncate_to_width, Style};
use crate::views::agent_view::Row;
use crate::views::agent_workers::step_row;

use super::layout::spread;

/// What happens to a worker's question that nobody answers.
const REFUSED: &str = "its rules would refuse it";
/// Rows of a tool's output shown under its call.
const RESULT_ROWS: usize = 6;
/// The most rows one line of reasoning wraps to; the last row shown ends with `…`.
const THOUGHT_LINE_ROWS: usize = crate::render::THOUGHT_LINE_ROWS;
/// Where a step's argument (and what the tool returned) starts: the arrow, then the
/// seven-column tool word of [`step_row`].
const ARG: usize = 9;

/// Exactly `height` rows for the pane: the title row set into a rule with the neighbouring
/// workers on the right, a secondary status line, then the newest steps that fit (or older
/// ones as far as the view is scrolled back).
pub(super) fn worker_rows(app: &App, view: &WorkerView, width: usize, height: usize, style: Style) -> Vec<String> {
    rows(app, view, true, None, width, height, style)
}

/// [`worker_rows`] beside the `/agents` list: without the keys and the neighbours, which are the
/// list's.
pub(super) fn peek_rows(app: &App, view: &WorkerView, row: Option<&Row>, width: usize, height: usize, style: Style) -> Vec<String> {
    rows(app, view, false, row, width, height, style)
}

/// The rows a question takes in `width`, with its title and the keys that answer it.
pub(super) fn question_height(q: &PilotQuestion, width: usize) -> usize {
    question_lines(q, width).len() + 2
}

fn question_lines(q: &PilotQuestion, width: usize) -> Vec<String> {
    wrap_to_width(&clean(&q.summary()), width.saturating_sub(2).max(10))
}

fn rows(app: &App, view: &WorkerView, open: bool, row: Option<&Row>, width: usize, height: usize, style: Style) -> Vec<String> {
    let lk = Look::new(style);
    let at = app.workers.iter().position(|w| w.id == view.id);
    let chip = at.map(|i| &app.workers[i]);
    let past = app.agent_view.as_ref().map(|v| v.listed(&app.workers)).unwrap_or_default();
    let row = row.or_else(|| past.iter().find(|r| r.id == view.id));
    let who = chip.map(|c| format!("{} {}", c.provider, c.model)).or_else(|| row.map(|r| r.who.clone())).map(|who| clean(&who).trim().to_string()).filter(|who| !who.is_empty());
    let who = who.map_or(String::new(), |who| format!(" · {who}"));
    let calls = view.steps.iter().filter(|s| matches!(s, WorkerStep::Tool(_))).count();
    let status = match (chip, row) {
        (None, Some(r)) => format!("{} · {} · {}", r.says, r.title, crate::render::text::plural(calls, "call", "calls")),
        _ => status_line(chip, calls),
    };
    let back = keys(&if open { worker_keys(app, at) } else { Vec::new() }, width.saturating_sub(display_width(&status) + 2), &lk);
    let status = lk.secondary(&status);
    let short = row.map_or_else(|| app.worker_name(&view.id), |r| r.name.clone());
    let head = vec![title_row(&format!("{short}{who}"), &if open { neighbours(app, at) } else { String::new() }, width, &lk), truncate_to_width(&spread(&status, &back, width), width), String::new()];

    let body = step_lines(&short, &view.steps, width, &lk);
    let card = view.question.as_ref().map(|q| question_rows(app, &short, view, q, open, (width, height), &lk)).unwrap_or_default();
    let mut out: Vec<String> = head.into_iter().take(if card.is_empty() { usize::MAX } else { height.saturating_sub(card.len()) }).collect();
    let room = height.saturating_sub(out.len() + card.len() + usize::from(!open && !card.is_empty()));
    let scrolled = view.scroll.min(body.len().saturating_sub(room));
    let end = body.len() - scrolled;
    let start = end.saturating_sub(room);
    if body.is_empty() && out.len() + card.len() < height {
        out.extend(crate::render::wrap_to_width(if chip.is_some_and(|c| c.running) { "No steps yet." } else { "Its steps are not kept any more." }, width.max(1)).iter().take(height - out.len() - card.len()).map(|l| lk.faint(l)));
    }
    out.extend(body[start..end].iter().cloned());
    if !open && !card.is_empty() && out.len() + card.len() < height {
        out.push(String::new());
    }
    while open && out.len() + card.len() < height && !card.is_empty() {
        out.push(String::new());
    }
    out.extend(card);
    out.truncate(height);
    while out.len() < height {
        out.push(String::new());
    }
    out
}

/// `w1 · codex gpt-6.1-terra ──────────── ‹ chat   w2 ›`: the name in strong ink, a faint
/// rule, and the neighbours (faint) flush right.
fn title_row(name: &str, nav: &str, width: usize, lk: &Look) -> String {
    if display_width(name) + 2 + if nav.is_empty() { 0 } else { display_width(nav) + 1 } > width {
        return truncate_to_width(&lk.strong(name), width);
    }
    titled(&lk.strong(name), &lk.faint(nav), Line::SECTION, width, lk)
}

/// `‹ w1   w3 ›`: the worker before this one (or the chat) and the one after it.
fn neighbours(app: &App, at: Option<usize>) -> String {
    let Some(i) = at else { return String::new() };
    let before = if i == 0 { "chat".to_string() } else { app.worker_name(&app.workers[i - 1].id) };
    match app.workers.get(i + 1) {
        Some(next) => format!("‹ {before}   {} ›", app.worker_name(&next.id)),
        None => format!("‹ {before}"),
    }
}

/// `running 0:51 · tests · 4 calls`: the worker's state, its part and the calls it made.
fn status_line(chip: Option<&crate::app::screen_state::WorkerChip>, calls: usize) -> String {
    use kael_orchestration::domain::worker_part::WorkerState;
    let calls = format!("{calls} {}", if calls == 1 { "call" } else { "calls" });
    let Some(c) = chip else { return format!("finished · {calls}") };
    let state = match c.status() {
        WorkerState::Running if c.grilling => format!("grilling {}", clock(c.age_ms)),
        WorkerState::Running => format!("running {}", clock(c.age_ms)),
        WorkerState::Starting => format!("starting its {} session", c.provider),
        WorkerState::Done if c.collected => format!("done in {}", clock(c.age_ms)),
        WorkerState::Done => "done, waiting for the planner to review".to_string(),
        WorkerState::Failed => match &c.failure {
            Some(why) => format!("failed after {}: {why}", clock(c.age_ms)),
            None => format!("failed after {}", clock(c.age_ms)),
        },
        WorkerState::Stopped => "stopped: its turn ended while it ran".to_string(),
    };
    let mut parts = vec![state];
    parts.extend(Some(c.part.title.clone()).filter(|t| !t.is_empty()));
    parts.extend(crate::views::team::took_over_line(c));
    parts.push(calls);
    parts.join(" · ")
}

/// The view's keys: `←→ other worker` only when there is another worker to go to.
fn worker_keys(app: &App, at: Option<usize>) -> Vec<(&'static str, &'static str)> {
    let mut k = Vec::new();
    if at.is_some() && app.workers.len() > 1 {
        k.push((cap::LEFT_RIGHT, "other worker"));
    }
    k.push((cap::ESC, "back"));
    if at.is_some_and(|i| app.workers[i].running) {
        k.push((cap::ENTER, "message it"));
    }
    k
}

/// The tool call a running worker asks the person about, above the input box: what it wants
/// to run and the two answers. While something is typed in the box, y and n type, so the card
/// says to empty it first.
///
/// Where it does not fit in `height` rows, the answers wait: beside the list until the worker is
/// `open`, and there until the person has scrolled to its end. No is never held back there.
fn question_rows(app: &App, short: &str, view: &WorkerView, q: &PilotQuestion, open: bool, (width, height): (usize, usize), lk: &Look) -> Vec<String> {
    let lines = question_lines(q, width);
    let room = question_room(app, view, open, width, height);
    let asks = app.asking_worker.as_ref().filter(|a| a.worker == view.id);
    let (from, to) = (room.from, (room.from + room.page).min(lines.len()));
    let place = if room.cut && open { format!("rows {}-{to} of {}", from + 1, lines.len()) } else { String::new() };
    let mut out = vec![titled(&lk.decide(&format!("{short} asks to run")), &lk.faint(&place), Line::SECTION, width, lk)];
    out.extend(lines[from..to].iter().map(|l| format!("  {}", lk.ink(l))));
    let keys = if room.cut && !open {
        lk.faint(text!(cap::ENTER, " opens the worker, to read all of it before you answer"))
    } else if !app.editor.is_empty() {
        lk.faint("empty the box to answer with y or n; its rules would refuse it")
    } else if room.cut && !asks.is_some_and(|a| a.read) {
        format!("{} read on, then y allows   {} refuse", lk.keycap(cap::DOWN), lk.keycap("n"))
    } else {
        format!("{} allow   {} refuse", lk.keycap("y"), lk.keycap("n"))
    };
    let answers = (open || !room.cut) && app.editor.is_empty();
    let why = if answers && display_width(&keys) + display_width(REFUSED) + 5 <= width { format!("   {}", lk.faint(REFUSED)) } else { String::new() };
    out.push(truncate_to_width(&format!("  {keys}{why}"), width));
    out
}

/// How the question of `view` fits in `height` rows: the part from where the person scrolled to, or
/// its start when the width changed before it was read.
pub(super) fn question_room(app: &App, view: &WorkerView, open: bool, width: usize, height: usize) -> QuestionRoom {
    let Some(q) = &view.question else { return QuestionRoom::default() };
    let (all, page) = (question_lines(q, width).len(), height.saturating_sub(2).max(1));
    let cut = all + 2 > height;
    let asks = app.asking_worker.as_ref().filter(|a| cut && open && a.worker == view.id && (a.read || a.width == width));
    QuestionRoom { cut, all, width, from: asks.map_or(0, |a| a.from).min(all.saturating_sub(page)), page, covered: false }
}

/// `room` as the finished screen `rows` have it: covered unless every row of the question of `view`
/// that should show is there, to its end.
pub(super) fn drawn_room(view: &WorkerView, room: QuestionRoom, rows: &[String]) -> QuestionRoom {
    let Some(q) = &view.question else { return room };
    let rows: Vec<String> = rows.iter().map(|r| strip_ansi(r)).collect();
    let shows = |line: &String| rows.iter().any(|r| r.contains(line.trim_end()));
    let covered = !question_lines(q, room.width).iter().skip(room.from).take(room.page).all(shows);
    QuestionRoom { covered, ..room }
}

/// A worker's steps as printed text (`/agents w1` outside the full screen), under the name
/// the person typed.
pub fn worker_log_text(id: &str, steps: &[WorkerStep], width: usize, style: Style) -> String {
    let lk = Look::new(style);
    let width = width.saturating_sub(1).max(20);
    let mut out = vec![title_row(id, "", width, &lk)];
    let body = step_lines(id, steps, width, &lk);
    if body.is_empty() {
        out.push(lk.faint("No steps logged."));
    }
    out.extend(body);
    out.join("\n")
}

/// Every step laid out in rows of `width`: `→` rows for tool calls, what they returned under
/// the argument (failures in alert), reasoning in faint italics, and what the worker wrote
/// under its own id in the speaker column.
fn step_lines(id: &str, steps: &[WorkerStep], width: usize, lk: &Look) -> Vec<String> {
    let thought_w = width.saturating_sub(2).max(10);
    let said_w = width.saturating_sub(GUTTER).max(10);
    let indent = " ".repeat(ARG);
    let mut out = Vec::new();
    for step in steps {
        match step {
            WorkerStep::Tool(t) => out.push(step_row(t, width, lk)),
            WorkerStep::Result { ok, text } => {
                let text = clean(text);
                let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
                for l in lines.iter().take(RESULT_ROWS) {
                    let shown = truncate_to_width(l, width.saturating_sub(ARG));
                    out.push(format!("{indent}{}", if *ok { lk.secondary(&shown) } else { lk.alert(&shown) }));
                }
                if lines.len() > RESULT_ROWS {
                    out.push(format!("{indent}{}", lk.faint(&format!("… {} more lines", lines.len() - RESULT_ROWS))));
                }
            }
            WorkerStep::Thought(t) => {
                for l in clean(t).trim().lines().filter(|l| !l.trim().is_empty()) {
                    let mut rows = wrap_to_width(l.trim(), thought_w);
                    if rows.len() > THOUGHT_LINE_ROWS {
                        rows.truncate(THOUGHT_LINE_ROWS);
                        if let Some(last) = rows.last_mut() {
                            *last = truncate_to_width(&format!("{last}…"), thought_w);
                        }
                    }
                    for l in rows {
                        out.push(truncate_to_width(&format!("  {}", lk.faint(&lk.style.italic(&l))), width));
                    }
                }
            }
            WorkerStep::Said(t) => {
                let lines: Vec<String> = clean(t).trim().lines().flat_map(|l| wrap_to_width(l, said_w)).map(|l| lk.ink(&l)).collect();
                out.push(String::new());
                out.extend(gutter(id, &lines, width, lk));
                out.push(String::new());
            }
            WorkerStep::You(t) => {
                let lines: Vec<String> = clean(t).trim().lines().flat_map(|l| wrap_to_width(l, said_w)).map(|l| lk.strong(&l)).collect();
                out.push(String::new());
                out.extend(gutter("you", &lines, width, lk));
                out.push(String::new());
            }
            WorkerStep::Note(t) => {
                for l in wrap_to_width(clean(t).trim(), thought_w) {
                    out.push(truncate_to_width(&format!("  {}", lk.secondary(&format!("· {l}"))), width));
                }
            }
        }
    }
    out
}

use crate::render::text::elapsed_clock as clock;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::screen_state::tests_support::app_for_view;

    fn chip(id: &str) -> crate::app::screen_state::WorkerChip {
        crate::app::screen_state::WorkerChip { id: id.into(), provider: "codex".into(), model: "gpt-6.1-terra".into(), running: true, age_ms: 44_000, tools: 0, activity: None, ..Default::default() }
    }

    #[test]
    fn what_the_person_sent_and_a_waiting_question_show_in_the_view() {
        let mut app = app_for_view();
        app.workers = vec![chip("w1")];
        let steps = vec![WorkerStep::You("use the old parser".into()), WorkerStep::Note("it has your message".into())];
        let question = Some(kael_orchestration::domain::worker_pilot::PilotQuestion { number: 1, tool: "Bash".into(), detail: "rm -rf target".into() });
        let view = WorkerView { id: "w1".into(), steps, scroll: 0, question, stop_asked: None };
        let rows = worker_rows(&app, &view, 70, 14, Style::off());
        assert_eq!(rows.len(), 14);
        assert!(rows.iter().any(|r| r.starts_with("you") && r.contains("use the old parser")), "{rows:#?}");
        assert!(rows.iter().any(|r| r == "  · it has your message"), "{rows:#?}");
        assert!(rows[11].starts_with("w1 asks to run") && rows[12] == "  Bash rm -rf target" && rows[13].contains("allow") && rows[13].contains("refuse"), "{rows:#?}");
        assert!(rows[1].ends_with("[enter] message it"), "{}", rows[1]);

        let mut long = view.clone();
        long.question.as_mut().unwrap().detail = format!("echo {}&& rm -rf ~", "word ".repeat(400));
        let rows = worker_rows(&app, &long, 70, 14, Style::off());
        assert_eq!(rows.len(), 14);
        assert!(rows[0].starts_with("w1 asks to run") && rows[0].ends_with("rows 1-12 of 32") && rows[1].contains("Bash echo word"), "{rows:#?}");
        assert!(!rows[13].contains("allow   ") && rows[13].contains("read on") && rows[13].contains("[n] refuse"), "{rows:#?}");

        app.editor.set("y");
        let rows = worker_rows(&app, &view, 70, 14, Style::off());
        assert!(rows[13].contains("empty the box to answer"), "y and n type while the box has text: {rows:#?}");
    }

    #[test]
    fn the_title_names_the_worker_and_its_neighbours_and_steps_read_as_arrows() {
        let mut app = app_for_view();
        app.workers = vec![chip("w1"), chip("w2")];
        let steps = vec![
            WorkerStep::Tool("Read src/importer.rs".into()),
            WorkerStep::Thought("empty input should return Ok".into()),
            WorkerStep::Tool("Bash cargo test importer".into()),
            WorkerStep::Result { ok: false, text: "importer::empty FAILED".into() },
            WorkerStep::Result { ok: true, text: "14 passed".into() },
            WorkerStep::Said("Tests pass.".into()),
        ];
        let view = WorkerView { id: "w1".into(), steps, scroll: 0, question: None, stop_asked: None };
        let rows = worker_rows(&app, &view, 60, 14, Style::off());
        assert!(rows[0].starts_with("w1 · codex gpt-6.1-terra ─") && rows[0].ends_with("─ ‹ chat   w2 ›"), "{}", rows[0]);
        assert_eq!(crate::render::display_width(&rows[0]), 60);
        assert!(rows[1].starts_with("running 0:44 · 2 calls") && rows[1].ends_with("[←→] other worker   [esc] back"), "{}", rows[1]);
        assert_eq!(&rows[3..9], ["→ read   src/importer.rs", "  empty input should return Ok", "→ bash   cargo test importer", "         importer::empty FAILED", "         14 passed", ""]);
        assert_eq!(rows[9], "w1     Tests pass.");
        let last = WorkerView { id: "w2".into(), steps: vec![], scroll: 0, question: None, stop_asked: None };
        assert!(worker_rows(&app, &last, 60, 5, Style::off())[0].ends_with("─ ‹ w1"));
    }

    #[test]
    fn colour_only_adds_escapes_and_failures_are_alert() {
        let steps = vec![WorkerStep::Tool("Edit a.rs".into()), WorkerStep::Result { ok: false, text: "boom".into() }];
        let on = worker_log_text("w1", &steps, 60, Style::on());
        assert_eq!(crate::render::strip_ansi(&on), worker_log_text("w1", &steps, 60, Style::off()));
        assert!(on.contains('\x1b'));
    }

    #[test]
    fn a_long_line_of_thought_is_cut_at_its_fifth_row_and_shorter_ones_are_not() {
        let steps = vec![WorkerStep::Thought(format!("{}\nstill shows", "word ".repeat(100)))];
        let text = worker_log_text("w1", &steps, 60, Style::off());
        let rows: Vec<&str> = text.lines().skip(1).collect();
        assert_eq!(rows.len(), THOUGHT_LINE_ROWS + 1, "{text}");
        assert!(rows[THOUGHT_LINE_ROWS - 1].ends_with('…'), "{text}");
        assert!(rows.last().is_some_and(|l| l.ends_with("still shows")), "the next line is untouched: {text}");
    }

    #[test]
    fn the_view_shows_the_newest_steps_and_scrolls_back() {
        let app = app_for_view();
        let mut steps = vec![WorkerStep::Tool("Read src/lib.rs".into()), WorkerStep::Result { ok: false, text: "error: nope".into() }];
        steps.extend((0..30).map(|i| WorkerStep::Tool(format!("Bash step {i}"))));
        steps.push(WorkerStep::Said("All done.".into()));
        let mut view = WorkerView { id: "w1-1".into(), steps, scroll: 0, question: None, stop_asked: None };
        let rows = worker_rows(&app, &view, 80, 10, Style::off());
        assert_eq!(rows.len(), 10);
        assert!(rows[0].starts_with("w1 ─"), "{}", rows[0]);
        assert!(rows[1].contains("finished · 31 calls") && rows[1].ends_with("[esc] back"), "{}", rows[1]);
        assert!(rows.iter().any(|r| r.starts_with("w1 ") && r.contains("All done.")), "{rows:?}");
        assert!(!rows[1].contains("other worker"), "no other worker to go to: no ←→ key");
        view.scroll = 1000;
        let top = worker_rows(&app, &view, 80, 10, Style::off());
        assert_eq!(top[3], "→ read   src/lib.rs");
        assert_eq!(top[4], "         error: nope");
    }
}
