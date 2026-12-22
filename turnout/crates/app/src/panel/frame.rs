//! What the panel works out before each frame: which lines there are, where each one is, and
//! where the list is scrolled to. Rows have known heights, so only the ones in view are drawn
//! and a change further up never moves what the person is looking at.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use gpui::{point, px, Context, Focusable, Window};
use turnout_core::domain::live::ChatId;
use turnout_core::domain::motion::Pace;
use turnout_core::domain::session::SessionRow;
use turnout_core::domain::sidebar::find::{found, found_archived, from_near, Found, Words};
use turnout_core::domain::sidebar::moves::{blend, Step};
use turnout_core::domain::sidebar::{arrange, folder, gather, hold, keys, refold, Line, LineId};
use turnout_core::infrastructure::engine::now_ms;

use super::list::{BOX, TEXT};
use super::rows::room_for_title;
use super::tip::width_of;
use super::{Pane, Spot, View};
use crate::theme::Type;
use crate::window::{clamp_panel_width, PanelSide, Workspace};

/// How long the list keeps its places after the pointer last moved on it, if it doesn't leave:
/// long enough to be done there, short of leaving Active out of date all day.
const REST: Duration = Duration::from_secs(10);

/// How far outside the view rows are drawn, so a scroll never shows a gap.
pub(super) const BEYOND: f32 = 240.0;

/// The space between a line and `over`, the one above it (none over the first), and its own
/// height. Closed folders stand close together.
fn measures(line: &Line, over: Option<&Line>, t: Type) -> (f32, f32) {
    let len = |at: f32| f32::from(t.len(at));
    if matches!(line, Line::Matches(_)) {
        // On its own it comes under the words that say nothing was found.
        return (len(if over.is_none() { 60.0 } else { 12.0 }), len(30.0));
    }
    let first = over.is_none();
    let closed = matches!((over, line), (Some(Line::Folder(_)), Line::Folder(f)) if !f.open);
    let (over, height) = match line {
        Line::Folder(_) if closed => (len(2.0), len(28.0)),
        Line::Heading(_) | Line::Folder(_) => (len(12.0), len(28.0)),
        Line::Chat { tall: true, .. } => (0.0, len(48.0)),
        Line::Chat { .. } => (0.0, len(30.0)),
        Line::More { .. } => (0.0, len(28.0)),
        Line::Archived | Line::Matches(_) => (len(12.0), len(30.0)),
    };
    (if first { 0.0 } else { over }, height)
}

/// The space over the first line and under the last, with room for the keyboard's ring.
const EDGE: f32 = 4.0;

impl Pane {
    /// Whether the lines have to be put in their places again.
    fn due(&mut self, t: Type) -> bool {
        let due = self.laid != Some(t);
        self.laid = Some(t);
        due
    }

    /// Other lines, to be put in their places with this frame.
    fn set(&mut self, lines: Vec<Line>) -> Vec<Line> {
        self.laid = None;
        std::mem::replace(&mut self.lines, lines)
    }

    /// Puts `lines` where they go, top to bottom, `shows` saying how much of each there is. Lines
    /// next to each other that come or go do it as one piece, uncovered from the top.
    fn lay_out(&mut self, lines: Vec<(Line, Step, f32)>, t: Type) {
        let old = std::mem::take(&mut self.spots);
        let mut top = EDGE;
        let mut lines = lines.into_iter().peekable();
        while let Some((line, step, shows)) = lines.next() {
            let mut piece = vec![line];
            let moves = shows < 1.0;
            while let Some((line, ..)) =
                lines.next_if(|(_, s, f)| moves && (*s, *f) == (step, shows))
            {
                piece.push(line);
            }
            let (from, mut down) = (self.spots.len(), top);
            for line in piece {
                let over = self.spots.last().map(|s| &s.line);
                let (over, full) = measures(&line, over, t);
                self.spots.push(Spot {
                    line,
                    step,
                    top: down + over,
                    height: full,
                    full,
                    shows,
                });
                down += over + full;
            }
            top += (down - top) * shows;
            for spot in &mut self.spots[from..] {
                spot.height = (top - spot.top).clamp(0.0, spot.full);
            }
        }
        self.tall = top + EDGE;
        self.stay(&old);
    }

    /// Scrolls along with the first line in view when something over it came or went. At the top
    /// of the list it stays at the top, where new things show.
    fn stay(&mut self, old: &[Spot]) {
        let offset = self.scroll.offset();
        let y = -f32::from(offset.y);
        if y <= 0.5 {
            return;
        }
        let moved = old
            .iter()
            .filter(|s| s.step != Step::Goes && s.top >= y - 1.0)
            .take(40)
            .find_map(|was| {
                let id = was.line.id();
                let now = self.spots.iter().find(|s| s.line.id() == id)?;
                Some(now.top - was.top)
            })
            .unwrap_or(0.0);
        if moved.abs() > 0.1 {
            let to = (y + moved).max(0.0);
            self.scroll.set_offset(point(offset.x, px(-to)));
        }
    }

    /// Brings the wanted line into view, by no more than it takes.
    fn show_wanted(&mut self) {
        let view = f32::from(self.scroll.bounds().size.height);
        if view <= 0.0 {
            return;
        }
        let Some(wanted) = self.reveal.take() else {
            return;
        };
        let Some(i) = self.spots.iter().position(|s| s.line.id() == wanted) else {
            return;
        };
        // The heading over the first line of a group comes along.
        let from = match i.checked_sub(1).and_then(|over| self.spots.get(over)) {
            Some(over) if matches!(over.line, Line::Heading(_) | Line::Folder(_)) => over.top,
            _ => self.spots[i].top,
        };
        let to = self.spots[i].top + self.spots[i].height;
        let room = 6.0;
        let offset = self.scroll.offset();
        let y = -f32::from(offset.y);
        let new = if from - room < y {
            (from - room).max(0.0)
        } else if to + room > y + view {
            to + room - view
        } else {
            return;
        };
        self.scroll.set_offset(point(offset.x, px(-new)));
    }

    /// Whether the line at `i` is in view, or near it.
    pub(super) fn near(&self, spot: &Spot) -> bool {
        let y = -f32::from(self.scroll.offset().y);
        let view = f32::from(self.scroll.bounds().size.height);
        let view = if view <= 0.0 { 1200.0 } else { view };
        spot.top + spot.height > y - BEYOND && spot.top < y + view + BEYOND
    }
}

impl Workspace {
    /// Brings the panel up to date before a frame.
    pub(crate) fn panel_frame(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let t = Self::t(cx);
        self.panel.width = clamp_panel_width(
            PanelSide::Left,
            self.left_shown(t),
            f32::from(window.viewport_size().width),
        );
        self.fit_path(t, window);
        self.keep_panel(cx);
        self.keep_rename(window, cx);
        self.take_changes(cx);
        self.open_waited(window, cx);
        self.keyboard_place(window, cx);
        let still = crate::theme::still();
        let p = &mut self.panel;
        if still && p.turning.take().is_some() {
            p.chats.laid = None;
        }
        let chats = match &p.turning {
            Some((since, lines)) => {
                let gone = u64::try_from(since.elapsed().as_millis()).unwrap_or(u64::MAX);
                let far = Pace::OPEN.at(gone);
                let lines: Vec<(Line, Step, f32)> = lines
                    .iter()
                    .filter(|(_, step)| *step != Step::Goes || far < 1.0)
                    .map(|(line, step)| {
                        let shows = match step {
                            Step::Stays => 1.0,
                            Step::Comes => far,
                            Step::Goes => 1.0 - far,
                        };
                        (line.clone(), *step, shows)
                    })
                    .collect();
                p.chats.laid = None;
                if Pace::OPEN.over(gone) {
                    p.turning = None;
                } else {
                    window.request_animation_frame();
                }
                Some(lines)
            }
            None => p.chats.due(t).then(|| settled(&p.chats.lines)),
        };
        if let Some(chats) = chats {
            p.chats.lay_out(chats, t);
        }
        if p.view == View::Found && (p.found.laid != Some(t) || p.starts_for != p.width) {
            p.starts_for = p.width;
            p.starts = starts(&p.found.lines, &p.words, p.width, t, window);
        }
        for pane in [&mut p.found, &mut p.archived] {
            if pane.due(t) {
                let lines = settled(&pane.lines);
                pane.lay_out(lines, t);
            }
        }
        p.pane_mut().show_wanted();
    }

    /// Shortens the folder's path to what the box at the foot has room for.
    fn fit_path(&mut self, t: Type, window: &Window) {
        let p = &mut self.panel;
        let of = (self.session.folder.clone(), p.width, t.body());
        if p.path.0 == of {
            return;
        }
        let around = t.len(2.0 * (BOX + TEXT) + 16.0) + t.icon() * 2.0 + px(3.0);
        let room = px(p.width) - around;
        let whole = crate::sessions::tilde(&of.0);
        let fits = |s: &str| width_of(&s.to_owned().into(), t.small(), window) <= room;
        p.path = (of, folder::shortened(&whole, fits));
    }

    /// Lays the lists out again when a chat, a fold or the search changed.
    fn take_changes(&mut self, cx: &mut Context<Self>) {
        let (live, unsent) = (self.panel_chats(), self.unsent());
        let p = &mut self.panel;
        let resting = p.over.is_none_or(|since| since.elapsed() >= REST);
        // A message just sent is the person's own doing, though their pointer may still be here.
        let sent = live.iter().find(|c| c.on_screen).is_some_and(|now| {
            let was = p.live.iter().find(|c| c.id == now.id);
            now.status == turnout_core::domain::session::Status::Working
                && was.is_none_or(|w| w.on_screen && w.status != now.status)
        });
        let same = live == p.live && unsent == p.unsent;
        if !p.stale && same && !(p.waits.is_some() && resting) {
            return;
        }
        p.live = live;
        p.unsent = unsent;
        p.shelf.note(&p.live);
        p.recent.note(&self.saved, now_ms());
        p.all = gather(&self.saved, &p.live);
        for chat in &mut p.all {
            let kept = chat.key.as_ref().is_some_and(|k| p.unsent.0.contains(k));
            let other = chat.live.is_some_and(|id| p.unsent.1.contains(&id));
            chat.unsent = !chat.open && (kept || other);
        }
        p.names = folder::labels(
            p.all
                .iter()
                .map(|c| c.folder.as_str())
                .chain(p.archived_rows.iter().map(|r| r.folder.as_str())),
        );
        let archived = p.any_archived.then_some(Line::Archived);
        let mut lines = arrange(&p.all, &p.live, &p.shelf, &p.recent, &p.fold);
        lines.extend(archived.clone());
        let by_hand = std::mem::take(&mut p.by_hand);
        p.stale = false;
        let shown = &p.chats.lines;
        let held = if resting || sent {
            None
        } else if by_hand {
            // What is under the pointer stays there: what is over the folders changes later.
            let lines = refold(shown, &p.all, &p.live, &p.shelf, &p.recent, &p.fold);
            lines.map(|lines| lines.into_iter().chain(archived).collect())
        } else {
            hold(shown, &p.all)
        };
        match held {
            Some(held) if ids(&held) != ids(&lines) => {
                lines = held;
                p.wait(cx);
            }
            _ => p.waits = None,
        }
        let old = p.chats.set(lines);
        if by_hand && !crate::theme::still() && p.view == View::Chats && !old.is_empty() {
            p.turning = Some((Instant::now(), blend(&old, &p.chats.lines)));
        } else if ids(&old) != ids(&p.chats.lines) {
            p.turning = None;
        } else if let Some((_, moving)) = &mut p.turning {
            // Only words changed: the rows on their way keep going.
            for (line, _) in moving.iter_mut() {
                let id = line.id();
                if let Some(now) = p.chats.lines.iter().find(|l| l.id() == id) {
                    line.clone_from(now);
                }
            }
        }
        p.chats.at = p
            .chats
            .at
            .take()
            .and_then(|at| keys::keep(&old, &p.chats.lines, &at));
        // Another chat on screen, or the one there gone into Active or out of it: its row stays
        // in view.
        let open = p.chats.lines.iter().find_map(|l| match l {
            Line::Chat { chat, tall } if chat.open => Some((chat.id.clone(), *tall)),
            _ => None,
        });
        if open != p.open_at {
            if let Some((id, _)) = &open {
                p.chats.reveal = Some(id.clone());
            }
            p.open_at = open;
        }
        let all = &p.all;
        p.picked.retain(|k| {
            all.iter().any(|c| c.key.as_deref() == Some(k))
                || p.archived_rows.iter().any(|r| r.key == k)
                || p.search.said().iter().any(|h| h.row.key == k)
                || p.search.archived().iter().any(|h| h.row.key == k)
        });
        self.panel.saved_now();
        self.lay_found(false);
        self.lay_archived();
    }

    /// The search's list. `anew`: the words changed, or their finds came in, so the first find
    /// is picked.
    pub(super) fn lay_found(&mut self, anew: bool) {
        let p = &mut self.panel;
        let words = Words::of(p.search.text());
        // The empty chat on screen has no row, so it isn't found either.
        let rowless: Vec<ChatId> = p
            .live
            .iter()
            .filter(|c| !p.shelf.has_row(c))
            .map(|c| c.id)
            .collect();
        let chats = p.all.iter().filter(|c| !c.live.is_some_and(|id| rowless.contains(&id)));
        let hits = found(&words, chats, &p.names, p.search.said());
        // Nothing yet, but the store is still looking: what shows stays until it has answered.
        p.held = hits.is_empty() && p.search.waiting();
        if p.held {
            return;
        }
        let row = |hit: &Found| Line::Chat {
            chat: hit.chat.clone(),
            tall: true,
        };
        let mut lines: Vec<Line> = hits.iter().map(row).collect();
        let archived = found_archived(&words, p.search.archived());
        if !archived.is_empty() {
            lines.push(Line::Matches(archived.len()));
        }
        let hits = hits.into_iter().chain(archived);
        p.hits = hits.map(|h| (h.chat.id.clone(), h)).collect();
        p.words = words;
        let old = p.found.set(lines);
        p.found.at = if anew {
            None
        } else {
            let at = p.found.at.take();
            at.and_then(|at| keys::keep(&old, &p.found.lines, &at))
        }
        // Not the archived ones on its own: Enter opens a chat, or nothing.
        .or_else(|| p.found.lines.iter().find(|l| l.chat().is_some()).map(Line::id));
    }

    pub(super) fn lay_archived(&mut self) {
        let p = &mut self.panel;
        let rows: Vec<&SessionRow> = if p.only_found {
            p.search.archived().iter().map(|h| &h.row).collect()
        } else {
            p.archived_rows.iter().collect()
        };
        let lines: Vec<Line> = rows
            .into_iter()
            .map(|r| {
                let mut chat = turnout_core::domain::sidebar::ChatLine::saved(r);
                if let Some(open) = p.all.iter().find(|c| c.id == chat.id) {
                    chat = open.clone();
                }
                Line::Chat { chat, tall: true }
            })
            .collect();
        let old = p.archived.set(lines);
        let at = p.archived.at.take();
        p.archived.at = at.and_then(|at| keys::keep(&old, &p.archived.lines, &at));
    }

    /// With the keyboard on the list, there is always a line it is on: the open chat's to begin
    /// with.
    fn keyboard_place(&mut self, window: &Window, cx: &Context<Self>) {
        let p = &mut self.panel;
        p.keyed = p.list.is_focused(window) && window.last_input_was_keyboard();
        p.searching = p.field.read(cx).focus_handle(cx).is_focused(window);
        p.on_undo = p.undo.is_focused(window);
        p.bar_held = window.is_window_hovered()
            && p.foot.bounds().contains(&window.mouse_position());
        let pane = p.pane_mut();
        let room = pane.scroll.bounds().size.height;
        let shrank = std::mem::replace(&mut pane.room, room) > room;
        if !p.keyed {
            return;
        }
        let pane = p.pane_mut();
        if pane.at.is_some() {
            // What the panel says at its foot must not cover the line the keyboard is on.
            if shrank {
                pane.reveal.clone_from(&pane.at);
            }
            return;
        }
        let open = pane.lines.iter().find(|l| l.chat().is_some_and(|c| c.open));
        pane.at = open
            .map(Line::id)
            .or_else(|| keys::step(&pane.lines, None, keys::Go::First));
        pane.reveal.clone_from(&pane.at);
    }

    /// The pointer came onto the list, moved on it, or left.
    pub(super) fn pointer_on_list(&mut self, over: bool, cx: &mut Context<Self>) {
        let p = &mut self.panel;
        p.over = over.then(Instant::now);
        if !over && p.waits.is_some() {
            cx.notify();
        }
    }
}

impl super::Panel {
    /// Looks again once the pointer has rested on the list, for the layout that waits for it.
    fn wait(&mut self, cx: &mut Context<Workspace>) {
        if self.waits.is_some() {
            return;
        }
        self.waits = Some(cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(REST).await;
            let moving = this.update(cx, |this, cx| {
                let still = this.panel.over.is_none_or(|since| since.elapsed() >= REST);
                if still {
                    cx.notify();
                }
                !still
            });
            if !moving.unwrap_or(false) {
                break;
            }
        }));
    }
}

/// The titles whose found word would be cut off, starting near that word instead.
fn starts(
    lines: &[Line],
    words: &Words,
    width: f32,
    t: Type,
    window: &Window,
) -> HashMap<LineId, String> {
    let mut starts = HashMap::new();
    for chat in lines.iter().filter_map(Line::chat) {
        let marks = words.marks(&chat.title);
        let Some(first) = marks.first() else {
            continue;
        };
        let room = room_for_title(chat, width, t);
        let wide = |s: &str| width_of(&s.to_owned().into(), t.body(), window);
        // With room for the dots that end it when more follows.
        let fits = |s: &str| wide(s) + wide("\u{2026}") <= room;
        if wide(&chat.title) > room && !fits(&chat.title[..first.end]) {
            starts.insert(chat.id.clone(), from_near(&chat.title, first, fits));
        }
    }
    starts
}

fn settled(lines: &[Line]) -> Vec<(Line, Step, f32)> {
    lines
        .iter()
        .map(|l| (l.clone(), Step::Stays, 1.0))
        .collect()
}

/// What decides whether two lists look the same but for the words in them.
fn ids(lines: &[Line]) -> Vec<(LineId, bool)> {
    lines
        .iter()
        .map(|l| (l.id(), matches!(l, Line::Chat { tall: true, .. })))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use turnout_core::domain::sidebar::ChatLine;

    fn lines(n: std::ops::Range<usize>) -> Vec<(Line, Step, f32)> {
        n.map(|i| {
            let row = SessionRow {
                key: format!("k{i}"),
                title: String::new(),
                folder: "/w".into(),
                saved_ms: 1,
                turns: 1,
                pinned: false,
                tags: Vec::new(),
                also_open: None,
                runs_in: None,
            };
            let chat = ChatLine::saved(&row);
            (Line::Chat { chat, tall: false }, Step::Stays, 1.0)
        })
        .collect()
    }

    fn y(pane: &Pane) -> f32 {
        -f32::from(pane.scroll.offset().y)
    }

    #[test]
    fn rows_that_come_above_the_view_do_not_move_it() {
        let t = Type::default();
        let mut pane = Pane::default();
        pane.lay_out(lines(10..40), t);
        assert_eq!(pane.tall, 908.0);
        pane.scroll.set_offset(point(px(0.0), px(-95.0)));
        pane.lay_out(lines(8..40), t);
        assert_eq!(y(&pane), 155.0, "two rows of 30 more above");
        pane.lay_out(lines(10..40), t);
        assert_eq!(y(&pane), 95.0);
    }

    #[test]
    fn at_the_top_new_rows_show() {
        let t = Type::default();
        let mut pane = Pane::default();
        pane.lay_out(lines(10..40), t);
        pane.lay_out(lines(8..40), t);
        assert_eq!(y(&pane), 0.0);
    }

    #[test]
    fn a_row_on_its_way_takes_part_of_its_height() {
        let mut pane = Pane::default();
        let mut some = lines(0..3);
        some[1].2 = 0.5;
        pane.lay_out(some, Type::default());
        assert_eq!(pane.spots[1].height, 15.0);
        assert_eq!(pane.spots[2].top, 49.0);
        assert_eq!(pane.tall, 83.0);
    }

    #[test]
    fn rows_that_come_together_are_uncovered_from_the_first_on() {
        let mut pane = Pane::default();
        let mut some = lines(0..4);
        for row in &mut some[1..3] {
            row.1 = Step::Comes;
            row.2 = 0.75;
        }
        pane.lay_out(some, Type::default());
        let heights: Vec<f32> = pane.spots.iter().map(|s| s.height).collect();
        assert_eq!(heights, [30.0, 30.0, 15.0, 30.0]);
        assert_eq!(pane.spots[3].top, 4.0 + 30.0 + 45.0);
    }
}
