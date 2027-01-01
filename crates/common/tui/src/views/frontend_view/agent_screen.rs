//! `/agents` on the full screen: the list of workers, and beside it (under it on a narrow
//! terminal) what the selected one does. Pure rows, like the rest of the frame.

use kael_shared::domain::kbd::{cap, text};
use std::time::Instant;

use super::{desk_waits, question_waits, side_panel, theme::Theme, worker_view};
use crate::app::screen_state::{App, QuestionRoom};
use crate::render::look::{dashed, menu_top, rule, Look};
use crate::render::truncate_to_width;
use crate::views::agent_view::{self, At, Row, State};
use crate::views::screen_selection::Pane;

/// From this many columns the details stand beside the list, else under it.
const BESIDE_MIN: usize = 116;
/// The widest and narrowest the list gets beside the details.
const LIST_W: std::ops::RangeInclusive<usize> = 48..=78;
/// The fewest rows the details get under the list; with fewer the list has them all.
const DETAILS_MIN: usize = 6;
/// The fewest rows the list keeps when a question needs the rest: the switch, the worker, and how
/// many more there are.
const LIST_MIN: usize = 5;

/// What the selected worker does (its steps, and its question at the bottom), or what the switch
/// does: at most `height` rows.
fn details(app: &App, view: &State, row: Option<&Row>, width: usize, height: usize, style: crate::render::Style) -> Vec<String> {
    let lk = Look::new(style);
    match (&view.at, &view.peek) {
        (At::Nothing, _) if view.find.is_empty() => vec![lk.faint(text!(cap::UP_DOWN, " choose a worker."))],
        (At::Switch, _) => agent_view::switch_rows(app.orchestrate, app.team_rule.as_ref(), width, &lk).into_iter().take(height).collect(),
        (At::Worker(id), Some(peek)) if peek.id == *id => worker_view::peek_rows(app, peek, row, width, height, style),
        _ => Vec::new(),
    }
}

/// The body of the screen (`h` rows from row `top`, `cols` wide) while the list is open, with the
/// panes the mouse selects within, the list first, and how the selected worker's question fits.
pub(super) fn body(app: &App, cols: usize, top: usize, h: usize, style: crate::render::Style) -> Option<(Vec<String>, Vec<Pane>, QuestionRoom)> {
    let view = app.agent_view.as_ref().filter(|_| app.agents_listed())?;
    let lk = Look::new(style);
    let rows = view.listed(&app.workers);
    let everyone = agent_view::rows(&app.workers, &[]);
    let mut out = vec![String::new(), menu_top("agents", &agent_view::summary(&everyone), cols, &lk), String::new()];
    out.truncate(h);
    let (from, room) = (top + out.len(), h - out.len());
    let row = view.current(&rows);
    let asks = view.peek.as_ref().filter(|p| row.is_some_and(|r| r.id == p.id)).and_then(|p| p.question.as_ref());
    let fits = |width: usize, room: usize| match view.peek.as_ref().filter(|_| asks.is_some()) {
        Some(peek) => worker_view::question_room(app, peek, false, width, room),
        None => QuestionRoom::default(),
    };
    let card = |width: usize| asks.map_or(0, |q| worker_view::question_height(q, width));
    if cols >= BESIDE_MIN {
        let list_w = (cols * 9 / 20).clamp(*LIST_W.start(), *LIST_W.end());
        let list = agent_view::list_rows(&rows, view, app.orchestrate, list_w, room, &lk);
        let side_w = cols.saturating_sub(list_w + side_panel::GAP);
        let side = details(app, view, row, side_w, room, style);
        out.extend(side_panel::beside(list, &side, list_w, &lk));
        return Some((out, side_panel::panes(from, room, list_w).into(), fits(side_w, room)));
    }
    let shared = agent_view::list_height(&rows, view).min(room * 3 / 5);
    let card = card(cols);
    let list_h = if card > 0 {
        shared.min(room.saturating_sub(1 + card + 3)).max(LIST_MIN.min(room))
    } else if room < shared + 1 + DETAILS_MIN {
        room
    } else {
        shared
    };
    let question = fits(cols, room.saturating_sub(list_h + 1));
    out.extend(agent_view::list_rows(&rows, view, app.orchestrate, cols, list_h, &lk));
    let mut panes = vec![Pane { top: from, bottom: from + list_h, left: 0, right: usize::MAX }];
    if list_h < room {
        out.push(dashed(cols, &lk));
        let mut under = details(app, view, row, cols, room - list_h - 1, style);
        under.resize(room - list_h - 1, String::new());
        out.extend(under);
        panes.push(Pane { top: from + list_h + 1, bottom: from + room, left: 0, right: usize::MAX });
    }
    Some((out, panes, question))
}

/// The two rows under the list, where the box stands otherwise: a rule (or that Kael has a
/// question), then the keys that work here, or for a moment what the last one did.
pub(super) fn footer(app: &App, w: usize, now: Instant, th: &Theme) -> Vec<String> {
    let lk = th.look();
    let style = lk.style;
    let over = if app.question_up() {
        question_waits(w, style)
    } else if app.desk_waits() {
        desk_waits(app, w, style)
    } else {
        lk.empty(&rule(w))
    };
    let said = app.notice.as_ref().filter(|(_, at)| now.duration_since(*at) < crate::app::screen_state::NOTICE_FOR);
    let last = match (said, app.agent_view.as_ref()) {
        (Some((text, _)), _) => crate::views::screen_selection::paint_copy_notice(text, &lk).unwrap_or_else(|| truncate_to_width(&th.warning(text), w)),
        (None, Some(view)) => {
            let question = app.asking_worker.as_ref().filter(|a| view.at == At::Worker(a.worker.clone())).map(|_| !app.question_room.cut);
            agent_view::keys_row(view, &view.listed(&app.workers), app.orchestrate, question, w, &lk)
        },
        _ => String::new(),
    };
    vec![over, last]
}
