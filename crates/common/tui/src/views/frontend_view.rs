//! What the screen looks like around the conversation: the header row (where you are, what the
//! router has), the working row, queued messages, the `/` menu, the input box (or an approval
//! card in its place) and the key hints under it, as rows of styled text and the cursor's
//! place. Pure: every screen is a snapshot test at any width, with and without colour.
//!
//! The look follows one rule: only the input box is boxed. Everything else is a row of text,
//! set apart by space, weight and a shaded band, so the conversation keeps the room.
//!
//! Every row is cut to `width - 1` columns, so no row ever wraps (the screen erases the live
//! area by counting rows).

mod activity;
mod agent_screen;
mod approval;
mod arrive;
mod asking;
mod elicitation;
mod chat;
mod header;
mod input_box;
mod layout;
mod menu;
mod overlay;
mod plan_panel;
mod side_panel;
mod squeeze;
mod theme;
mod worker_view;
#[cfg(test)]
mod tests;

use kael_shared::domain::kbd::{cap, text};
use std::time::Instant;

use crate::app::screen_state::App;
use crate::render::look::Look;
use crate::render::motion::Edge;
use crate::render::{truncate_to_width, Notice, Style};
use approval::{approval_card, confirm_rows};
use chat::chat_rows;
use header::header_row;
use input_box::{footer, input_box};
use menu::menu_rows;
use theme::Theme;
pub use activity::{doing, working_line};
pub use chat::AnswerPreview;
pub use worker_view::worker_log_text;
pub use side_panel::{chat_width, has_panel, panel_width};
pub use overlay::page as sheet_page;
pub use overlay::sheet_room;
use activity::{sub_agents_rows, working_row, workers_rows};

/// The most rows of typed text the box shows; longer text scrolls with the cursor.
pub const INPUT_ROWS: usize = 8;
/// The most rows of a tool's input the approval card shows at once.
pub const CARD_INPUT_ROWS: usize = 12;

/// One drawn live area.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub rows: Vec<String>,
    /// Row and column of the text cursor; `None` hides it.
    pub cursor: Option<(usize, usize)>,
    /// The panes standing side by side in `rows` (the chat and the side panel), for the mouse:
    /// a selection stays inside one. Empty when the rows are one column of text.
    pub panes: Vec<crate::views::screen_selection::Pane>,
    /// How the question fits that a worker asks beside the `/agents` list or in its own view.
    pub question: crate::app::screen_state::QuestionRoom,
}

/// Where the live area is drawn.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Place {
    /// Under the conversation in the terminal's own scrollback: the header rides on top of it.
    Inline,
    /// Full screen: the header is pinned to the top row instead.
    Full,
}

/// Draw the live area for `width` terminal columns at time `now`, as tall as it needs.
pub fn render(app: &App, width: usize, now: Instant, style: Style) -> Frame {
    live(app, width, usize::MAX, now, style, Place::Inline)
}

/// Rows of a terminal the inline live area leaves to the scrollback above it, so the whole
/// area stays on screen and the next draw can erase it by counting rows.
pub const INLINE_MARGIN: usize = 2;

/// The inline live area on a terminal `width` by `height`: never taller than the terminal
/// less [`INLINE_MARGIN`] (cards and the menu squeeze, the header goes first), so it never
/// scrolls off the top.
pub fn render_within(app: &App, width: usize, height: usize, now: Instant, style: Style) -> Frame {
    let budget = height.saturating_sub(INLINE_MARGIN).max(1);
    let mut frame = live(app, width, budget, now, style, Place::Inline);
    keep_bottom(&mut frame, budget);
    frame
}

/// The fewest rows a card or menu is given before the rows above it give way.
const CARD_FLOOR: usize = 6;

/// Cut a frame taller than `height` from the top: only the rows above the card or the box
/// are left there once the card has squeezed.
fn keep_bottom(frame: &mut Frame, height: usize) {
    if frame.rows.len() > height {
        let cut = frame.rows.len() - height;
        frame.rows.drain(..cut);
        frame.cursor = frame.cursor.and_then(|(r, c)| r.checked_sub(cut).map(|r| (r, c)));
    }
}

/// The last row while something else stands where a question would.
fn question_waits(w: usize, style: Style) -> String {
    truncate_to_width(&crate::render::notice(Notice::NeedsYou, text!("Kael waits for an answer from you: ", cap::ESC, " closes this and shows it"), style), w)
}

/// The footer while a question of Kael's own waits behind a message that is being written.
fn desk_waits(app: &App, w: usize, style: Style) -> String {
    let how = if app.in_a_list() { "Kael has a question: leave this list to see it" } else { "Kael has a question: send or clear your message to see it" };
    let waits = crate::render::notice(Notice::NeedsYou, how, style);
    truncate_to_width(&format!("{}   {}", Theme::new(style).mode(app.mode), waits.trim_start()), w)
}

/// The last row of Kael's own card. It may stand there for long while everything else goes on,
/// so the mode stays in view, and what a key did over the card is said.
fn desk_footer(app: &App, card: &crate::app::screen_state::Asking, w: usize, now: Instant, th: &Theme) -> String {
    let mode = th.mode(app.mode);
    let room = w.saturating_sub(crate::render::display_width(&mode) + 3);
    let said = app.notice.as_ref().filter(|(_, at)| now.duration_since(*at) < crate::app::screen_state::NOTICE_FOR);
    let rest = said.map_or_else(|| asking::desk_keys(card, room, &th.look()), |(text, _)| truncate_to_width(&th.warning(text), room));
    truncate_to_width(&format!("{mode}   {rest}"), w)
}

/// The live area for `width` columns in at most `budget` rows (as far as squeezing goes).
fn live(app: &App, width: usize, budget: usize, now: Instant, style: Style, place: Place) -> Frame {
    let th = Theme::new(style);
    let w = width.saturating_sub(1).max(1);
    let mut rows: Vec<String> = Vec::new();
    let mut cursor = None;
    if place == Place::Inline {
        rows.push(header_row(app, w, &th, false));
    }

    if place == Place::Inline && app.working.is_some() {
        rows.extend(app.run_rows.iter().map(|r| truncate_to_width(r, w)));
    }
    if let Some(work) = app.working.as_ref().filter(|_| app.command_over_card || !app.question_up()) {
        rows.push(working_row(work, now.duration_since(work.started), app.worker_view.is_some(), w, style));
    }
    if place == Place::Inline {
        rows.extend(workers_rows(app, w, now, style));
    }
    if place == Place::Inline {
        rows.extend(sub_agents_rows(app, w, style));
    }
    let (plan, plan_cursor) = plan_panel::plan_rows(app, w, budget, &th);
    let plan_cursor = plan_cursor.map(|(r, c)| (rows.len() + r, c));
    rows.extend(plan);
    for (i, queued) in app.queue.iter().take(3).enumerate() {
        let first = queued.lines().next().unwrap_or_default();
        let more = if queued.lines().count() > 1 { " …" } else { "" };
        rows.push(truncate_to_width(&format!("  {} {first}{more}", th.muted(&format!("#{}", i + 1))), w));
    }
    if app.queue.len() > 3 {
        rows.push(th.muted(&format!("  … and {} more queued", app.queue.len() - 3)));
    }

    let room = budget.saturating_sub(rows.len()).max(budget.min(CARD_FLOOR));
    let opening = app.reveal("card", now);
    let lk = th.look();
    let open = |mut card: Vec<String>, edge| {
        opening.rows(&mut card, w, edge, &lk);
        card
    };
    let up = !app.command_over_card;
    if let Some(e) = app.elicitation.as_ref().filter(|_| up) {
        let (card, at) = elicitation::card(e, w, room, &th);
        cursor = at.map(|(r, c)| (rows.len() + r, c));
        rows.extend(open(card, Edge::Left));
    } else if let Some(a) = app.asking.as_ref().filter(|_| up) {
        let (card, at) = asking::card(a, w, room, &th);
        cursor = at.map(|(r, c)| (rows.len() + r, c));
        rows.extend(open(card, Edge::Left));
    } else if let Some(c) = &app.confirm {
        rows.extend(open(confirm_rows(&c.question, c.selected, app.mode, w, room, &th), Edge::Left));
    } else if let Some(a) = app.approval.as_ref().filter(|_| up) {
        rows.extend(open(approval_card(a, app.mode, w, room, &th), Edge::Left));
    } else if let Some(a) = app.desk_card().filter(|_| up) {
        let mut card = asking::card(a, w, room.saturating_sub(1).max(1), &th).0;
        card.push(desk_footer(app, a, w, now, &th));
        rows.extend(open(card, Edge::Left));
    } else if place == Place::Full && app.agents_have_keys() {
        rows.extend(agent_screen::footer(app, w, now, &th));
    } else {
        let (box_rows, at) = input_box(app, w, now, &th);
        if let Some(m) = &app.menu {
            rows.extend(open(menu_rows(m, w, room.saturating_sub(box_rows.len() + 1), &th), Edge::Centre));
        }
        cursor = plan_cursor.or(Some((rows.len() + at.0, at.1)));
        rows.extend(box_rows);
        rows.push(if app.question_up() || app.desk_card().is_some() { question_waits(w, style) } else if app.desk_waits() { desk_waits(app, w, style) } else { footer(app, w, now, &th) });
    }
    Frame { rows, cursor, panes: Vec::new(), question: Default::default() }
}

/// The whole terminal, `cols` by `height`: the header pinned on top, the chat under it, and
/// the input box with its key hints at the bottom. From [`side_panel::MIN_COLS`] columns the
/// side panel stands to the right of the chat; under that the team and the plans fold into
/// one-line strips above the chat and above the input, and as the terminal crosses that width
/// the panel folds into them (or unfolds) in four steps. Returns the frame (exactly `height`
/// rows) and how many rows the chat pane has.
pub fn render_full(app: &App, cols: usize, height: usize, now: Instant, style: Style) -> (Frame, usize) {
    let w = cols.saturating_sub(1).max(1);
    let lk = Look::new(style);
    let mut live = live(app, cols, height, now, style, Place::Full);
    keep_bottom(&mut live, height);
    let header = usize::from(height > live.rows.len());
    let room = height - live.rows.len() - header;
    let wide = side_panel::has_panel(cols);
    let (mut team, mut plans) = if wide || room < STRIPS_MIN_CHAT || app.agents_listed() {
        (Vec::new(), Vec::new())
    } else {
        (side_panel::team_strip(app, now, w, &lk), side_panel::plans_strip(app, now, w, &lk))
    };
    arrive::strips(app, &mut team, now, &lk);
    arrive::strips(app, &mut plans, now, &lk);
    let pw = side_panel::panel_width(cols);
    let fold = arrive::panel_fold(app, pw, now);
    let chat_h = room - team.len() - plans.len();
    let cw = side_panel::chat_width(cols);
    let mut rows = Vec::with_capacity(height);
    if header == 1 {
        rows.push(arrive::header(app, header_row(app, w, &Theme::new(style), wide), w, now));
    }
    rows.extend(team);
    let draw_chat = |width: usize| match &app.worker_view {
        Some(view) => worker_view::worker_rows(app, view, width, chat_h, style),
        None => chat_rows(app, width, chat_h, now, style),
    };
    let mut panes = Vec::new();
    let mut question = app.worker_view.as_ref().map(|v| worker_view::question_room(app, v, true, cw, chat_h)).unwrap_or_default();
    if let Some((body, body_panes, room)) = agent_screen::body(app, w, rows.len(), chat_h, style) {
        rows.extend(body);
        (panes, question) = (body_panes, room);
    } else if wide || fold.is_some() {
        let mut chat = draw_chat(cw);
        chat.resize(chat_h, String::new());
        let panel = side_panel::panel_rows(app, now, chat_h, pw, &lk);
        let chat_cols = fold.map_or(cw, |shown| side_panel::folding_chat_width(shown, w));
        panes.extend(side_panel::panes(rows.len(), chat_h, chat_cols));
        rows.extend(match fold {
            Some(shown) => side_panel::folding(chat, &panel, shown, w, &lk),
            None => side_panel::beside(chat, &panel, cw, &lk),
        });
    } else {
        rows.extend(draw_chat(cw));
    }
    rows.extend(plans);
    let top = rows.len();
    rows.extend(live.rows);
    let mut cursor = live.cursor.map(|(r, c)| (r + top, c));
    let opening = app.reveal_sheet(now);
    let open = if app.picker.is_none() && app.view.is_none() { opening } else { crate::render::motion::Reveal::OPEN };
    if let Some(sheet) = &app.sheet {
        overlay::draw(&mut rows, sheet, w, &open, &lk);
        cursor = None;
    } else if let Some(selected) = app.stop_menu {
        use crate::views::agent_orch::stop::{keys, stop_menu_text};
        let planner = app.working.is_some().then(|| side_panel::planner(app));
        let text = stop_menu_text(selected, planner.as_deref(), app.workers_outlive_turns, app.running_workers(), w, style);
        overlay::draw_keyed(&mut rows, &crate::app::screen_state::OpenSheet::new(&text), &keys(planner.is_some()), w, &open, &lk);
        cursor = None;
    }
    if let Some((view, _)) = &app.view {
        let (vw, vh) = overlay::view_room(w, rows.len());
        let drawn = view.0.draw(vw, vh, &lk);
        let open = if app.picker.is_none() { opening } else { crate::render::motion::Reveal::OPEN };
        cursor = overlay::draw_view(&mut rows, &drawn, w, &open, &lk);
    }
    if let Some(picker) = &app.picker {
        let body = picker.rows(crate::render::sheet::sheet_width(w.saturating_sub(2)), overlay::picker_room(height), &lk);
        overlay::draw_rows(&mut rows, &body, w, &opening, &lk);
        cursor = None;
    }
    if (app.view.is_some() || app.picker.is_some()) && app.waiting_since().is_some() {
        if let Some(last) = rows.last_mut() {
            *last = question_waits(w, style);
        }
    }
    if app.sheet.is_some() || app.stop_menu.is_some() || app.view.is_some() || app.picker.is_some() {
        panes.clear();
    }
    let asks = app.worker_view.as_ref().or_else(|| app.agent_view.as_ref().and_then(|v| v.peek.as_ref()));
    if let Some(view) = asks.filter(|_| question.all > 0) {
        question = worker_view::drawn_room(view, question, &rows);
    }
    (Frame { rows, cursor, panes, question }, chat_h)
}

/// The fewest chat rows that leave room for the narrow terminal's strips.
const STRIPS_MIN_CHAT: usize = 10;
