//! Moving to a worker without the mouse, as in Claude Code: `←` on an empty box selects a
//! worker in the list of workers (the side panel's TEAM, or the team strip on a narrow
//! terminal), `↑` and `↓` move the selection, Enter or `→` opens the worker, and Esc (or `←`)
//! goes back to the box. Esc in a worker opened from the list comes back to the list. The
//! status line says `← workers` whenever there is one to go to. A click anywhere on a
//! worker's row opens it too ([`App::worker_row_at`]).

use super::*;
use crate::views::screen_selection as sel;

/// The marks a worker's row starts with in the panel and the strip, before its name: its state
/// ([`crate::views::team::mark`]), a question for the person, or the selection.
const MARKS: [&str; 7] = ["◌", "▶", "◆", "✗", "■", "?", crate::views::team::SELECTED];

impl App {
    /// Whether `k` moves from the box to the list of workers: a plain `←` on the full screen,
    /// with nothing typed, at least one worker, and no worker or `/agents` open.
    pub(super) fn may_enter_team(&self, k: &KeyEvent) -> bool {
        self.fullscreen && k.code == KeyCode::Left && k.modifiers.is_empty() && self.editor.is_empty() && !self.workers.is_empty() && self.worker_view.is_none() && self.agent_view.is_none()
    }

    /// Select a worker in the list: the first that needs the person, else the newest running
    /// one, else the newest.
    pub(super) fn enter_team(&mut self) {
        let needs = self.needs_you().first().map(|n| n.worker().id.clone());
        self.team_focus = needs.or_else(|| self.workers.iter().rev().find(|w| w.running).map(|w| w.id.clone())).or_else(|| self.workers.last().map(|w| w.id.clone()));
    }

    /// The worker the list has selected, while no worker is watched: the one to draw marked.
    pub fn team_selected(&self) -> Option<&str> {
        self.team_focus.as_deref().filter(|_| self.worker_view.is_none())
    }

    /// A key while the list of workers has the selection: `↑` `↓` `Home` `End` move it, Enter
    /// or `→` opens the worker, Esc or `←` goes back to the box. Any other key leaves the list
    /// and does what it does in the box. `None` when the list does not have the selection.
    pub(super) fn team_key(&mut self, k: &KeyEvent) -> Option<Vec<Action>> {
        let id = self.team_selected()?.to_string();
        let Some(at) = self.workers.iter().position(|w| w.id == id) else {
            self.team_focus = None;
            return None;
        };
        if !k.modifiers.is_empty() {
            self.team_focus = None;
            return None;
        }
        let last = self.workers.len() - 1;
        let to = match k.code {
            KeyCode::Up => at.saturating_sub(1),
            KeyCode::Down => (at + 1).min(last),
            KeyCode::Home => 0,
            KeyCode::End => last,
            KeyCode::Enter | KeyCode::Right => {
                self.open_worker(&id);
                return Some(Vec::new());
            }
            KeyCode::Char('d' | 'x') if !self.workers[at].running => {
                self.dismissed_workers.insert(id);
                self.workers.remove(at);
                self.team_focus = self.workers.get(at).or_else(|| self.workers.last()).map(|w| w.id.clone());
                return Some(Vec::new());
            }
            KeyCode::Esc | KeyCode::Left => {
                self.team_focus = None;
                return Some(Vec::new());
            }
            _ => {
                self.team_focus = None;
                return None;
            }
        };
        self.team_focus = Some(self.workers[to].id.clone());
        Some(Vec::new())
    }

    /// Close the worker view: back to the list with that worker selected when the view was
    /// opened from the list, else back to the chat.
    pub(super) fn leave_worker_view(&mut self) {
        let Some(view) = self.worker_view.take() else { return };
        if let Some(list) = self.agent_view.as_mut() {
            list.at = crate::views::agent_view::At::Worker(view.id.clone());
        }
        if self.team_focus.is_some() {
            self.team_focus = Some(view.id);
        }
    }

    /// The open worker that `name` (its whole id, or the short id the rows show) names.
    pub(super) fn worker_named(&self, name: &str) -> Option<String> {
        self.workers.iter().find(|x| x.id == name || x.short_id() == name).map(|x| x.id.clone())
    }

    /// The worker whose row is at `cell`: a worker row of the side panel (TEAM or NEEDS YOU)
    /// or the line under one (`└ cargo test`), or a worker's piece of the team strip
    /// (`▶ w1 0:42`) when the screen is one column.
    pub(super) fn worker_row_at(&self, (r, c): (usize, usize)) -> Option<String> {
        let row = self.screen_rows.get(r)?;
        match sel::pane_at(&self.screen_panes, (r, c)).filter(|p| p.left > 0) {
            Some(panel) => {
                let text_of = |i: usize| self.screen_rows.get(i).map(|row| sel::text_between(row, panel.left, panel.right));
                for i in (panel.top..=r).rev() {
                    let text = text_of(i)?;
                    let text = text.trim_start();
                    if text.starts_with('└') && i > panel.top {
                        continue;
                    }
                    return self.worker_named(&name_after_mark(text)?);
                }
                None
            }
            None if self.screen_panes.is_empty() => {
                let text = sel::text_between(row, 0, usize::MAX);
                let piece = piece_at(&text, c)?;
                self.worker_named(&name_after_mark(&piece)?)
            }
            None => None,
        }
    }
}

/// The name after a row's mark: `w2` in `▶ w2 codex  0:42`. `None` when the row does not
/// start with a mark.
fn name_after_mark(text: &str) -> Option<String> {
    let mut words = text.split_whitespace();
    let mark = words.next()?;
    MARKS.contains(&mark).then(|| words.next().map(str::to_string)).flatten()
}

/// The piece of a strip row (pieces are three or more spaces apart) that column `col` is in.
fn piece_at(text: &str, col: usize) -> Option<String> {
    let chars: Vec<char> = text.chars().collect();
    let gap_at = |i: usize| i + 3 <= chars.len() && chars[i..i + 3].iter().all(|c| *c == ' ');
    let col = col.min(chars.len().checked_sub(1)?);
    if chars[col] == ' ' && (gap_at(col) || col.checked_sub(1).is_some_and(gap_at) || col.checked_sub(2).is_some_and(gap_at)) {
        return None;
    }
    let mut start = col;
    while start > 0 && !(start >= 3 && gap_at(start - 3)) {
        start -= 1;
    }
    let mut end = col;
    while end < chars.len() && !gap_at(end) {
        end += 1;
    }
    Some(chars[start..end].iter().collect::<String>().trim().to_string())
}
