//! Files more than one worker touched, drawn under an amber rule: the person decides.

use std::collections::BTreeMap;

use super::{conflict_rule, WorkerInfo, WorkerState};
use crate::render::look::{marker, Look, GUTTER};
use crate::render::{display_width, strip_ansi, truncate_to_width, Style};
use crate::views::agent_render::{clamp_width, clean, fit};

/// Two or more workers touching one file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conflict {
    pub path: String,
    pub workers: Vec<String>,
}

/// The files more than one worker changed, in path order. Cancelled workers do not count.
pub fn file_conflicts(workers: &[WorkerInfo]) -> Vec<Conflict> {
    let mut by_file: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    for w in workers.iter().filter(|w| w.state != WorkerState::Cancelled) {
        for f in &w.files {
            let ids = by_file.entry(f.as_str()).or_default();
            if !ids.contains(&w.id) {
                ids.push(w.id.clone());
            }
        }
    }
    by_file.into_iter().filter(|(_, ids)| ids.len() > 1).map(|(p, ids)| Conflict { path: p.into(), workers: ids }).collect()
}

/// `SAME FILE, TWO WORKERS` (or `SAME FILE, 3 WORKERS`).
fn conflict_title(workers: usize) -> String {
    match workers {
        2 => "same file, two workers".to_string(),
        n => format!("same file, {n} workers"),
    }
}

/// A warning block for [`file_conflicts`], one amber rule per file with the path on it;
/// `None` when the workers do not overlap.
pub fn conflict_warning(conflicts: &[Conflict], style: Style) -> Option<String> {
    if conflicts.is_empty() {
        return None;
    }
    let lk = Look::new(style);
    let mut out = Vec::new();
    for c in conflicts {
        let (title, path) = (conflict_title(c.workers.len()), clean(&c.path));
        let w = display_width(&title) + display_width(&path) + 7;
        out.push(format!("  {}", conflict_rule(&title, &path, w, &lk)));
        out.push(format!("     {}", lk.secondary(&format!("{} changed it; merging the second will conflict", c.workers.join(", ")))));
    }
    Some(out.join("\n"))
}

/// One worker's side of a conflict: who, what it did, and its hunk (`+`/`-` lines).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConflictSide {
    pub worker: String,
    /// `codex`: the provider as named.
    pub who: String,
    /// `added an example`.
    pub what: String,
    pub hunk: Vec<String>,
}

/// The full conflict sheet: the file, both sides, the planner's suggestion and the choice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConflictCard {
    pub path: String,
    pub sides: Vec<ConflictSide>,
    /// The planner's name for the speaker column and the merge option: `opus`.
    pub planner: String,
    /// What the planner would do: `keep both: w2's section, w1's example`.
    pub suggestion: Option<String>,
    /// Which option is selected, counting from the planner's merge.
    pub selected: usize,
}

/// Each column of a side-by-side card needs at least this many columns.
const COLUMN: usize = 34;

/// The conflict sheet: an amber `── SAME FILE, TWO WORKERS ──── docs/a.md` rule, the hunks
/// side by side (stacked when narrow) with added lines green and removed lines rust on their
/// tints, the planner's suggestion in its speaker column, then the options with `▸` on the
/// selected one: `[m] let opus merge   [1] keep w1   [2] keep w2   [o] open both`.
pub fn conflict_card(c: &ConflictCard, width: usize, style: Style) -> String {
    let width = clamp_width(width);
    let lk = Look::new(style);
    let mut out = vec![conflict_rule(&conflict_title(c.sides.len()), &clean(&c.path), width, &lk)];
    let columns: Vec<Vec<String>> = c.sides.iter().map(|s| side_rows(s, &lk)).collect();
    let side_by_side = c.sides.len() == 2 && width >= 2 * COLUMN + 7;
    if side_by_side {
        let col = (width - 7) / 2;
        let tall = columns.iter().map(Vec::len).max().unwrap_or(0);
        for i in 0..tall {
            let cell = |k: usize| columns[k].get(i).map(|r| truncate_to_width(r, col)).unwrap_or_default();
            let left = cell(0);
            let gap = " ".repeat(col.saturating_sub(display_width(&left)));
            out.push(format!("  {left}{gap} {} {}", lk.rule_ink("┆"), cell(1)));
        }
    } else {
        for (k, rows) in columns.iter().enumerate() {
            if k > 0 {
                out.push(String::new());
            }
            out.extend(rows.iter().map(|r| truncate_to_width(&format!("  {r}"), width)));
        }
    }
    out.push(String::new());
    if let Some(s) = &c.suggestion {
        let who = truncate_to_width(&clean(&c.planner), GUTTER - 1);
        let pad = " ".repeat(GUTTER - display_width(&who));
        out.push(format!("  {}{pad}{}", lk.faint(&who), lk.ink(&fit(s, width.saturating_sub(GUTTER + 2)))));
        out.push(String::new());
    }
    out.extend(options(c, width.saturating_sub(2), &lk).into_iter().map(|r| truncate_to_width(&format!("  {r}"), width)));
    out.join("\n")
}

/// A side's rows: `w1 codex · added an example`, then its hunk.
fn side_rows(s: &ConflictSide, lk: &Look) -> Vec<String> {
    let mut rows = vec![lk.faint(&clean(&format!("{} {} · {}", s.worker, s.who, s.what)))];
    rows.extend(s.hunk.iter().map(|l| {
        let l: String = strip_ansi(l).chars().map(|ch| if ch.is_control() { ' ' } else { ch }).collect();
        match l.chars().next() {
            Some('+') => lk.add_line(&l),
            Some('-') => lk.del_line(&l),
            _ => lk.secondary(&l),
        }
    }));
    rows
}

/// The choices, as many to a row as fit in `width` (never split); the selected one gets `▸`
/// and full ink.
fn options(c: &ConflictCard, width: usize, lk: &Look) -> Vec<String> {
    let mut choices = vec![("m".to_string(), format!("let {} merge", clean(&c.planner)))];
    for (i, s) in c.sides.iter().enumerate().take(9) {
        choices.push(((i + 1).to_string(), format!("keep {}", clean(&s.worker))));
    }
    choices.push(("o".to_string(), if c.sides.len() == 2 { "open both".to_string() } else { "open all".to_string() }));
    choices
        .iter()
        .enumerate()
        .map(|(i, (key, label))| {
            let on = i == c.selected;
            let label = if on { lk.ink(label) } else { lk.secondary(label) };
            format!("{}{} {label}", marker(on), lk.keycap(key))
        })
        .fold(Vec::<String>::new(), |mut rows, piece| {
            match rows.last_mut() {
                Some(row) if display_width(&strip_ansi(row)) + 1 + display_width(&strip_ansi(&piece)) <= width => {
                    row.push(' ');
                    row.push_str(&piece);
                }
                _ => rows.push(piece),
            }
            rows
        })
}
