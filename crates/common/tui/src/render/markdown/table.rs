//! GitHub pipe tables drawn as aligned columns.

use crate::render::look::Look;
use crate::render::markdown::inline::{parse_inline, render_words, to_words};
use crate::render::wrap::{word_width, wrap_words, Span, Word};

/// The narrowest a column is squeezed to before the table is stacked instead.
const MIN_COLUMN: usize = 8;

/// How a table column is aligned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Align {
    Left,
    Right,
    Center,
}

/// The cells of a `| a | b |` row, trimmed. A `\|` is part of a cell, and a `|` inside a
/// backtick code span is too, so `` `a|b` `` stays one cell.
fn split_row(line: &str) -> Vec<String> {
    let t = line.trim();
    let t = t.strip_prefix('|').unwrap_or(t);
    let t = if t.ends_with("\\|") { t } else { t.strip_suffix('|').unwrap_or(t) };
    let chars: Vec<char> = t.chars().collect();
    let (mut cells, mut cur, mut escaped) = (Vec::new(), String::new(), false);
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '`' {
            if let Some(end) = code_span_end(&chars, i) {
                cur.extend(&chars[i..end]);
                i = end;
                escaped = false;
                continue;
            }
        }
        let c = chars[i];
        if c == '|' && !escaped {
            cells.push(std::mem::take(&mut cur).trim().to_string());
        } else {
            cur.push(c);
        }
        escaped = c == '\\' && !escaped;
        i += 1;
    }
    cells.push(cur.trim().to_string());
    cells
}

/// One past the closing backtick run that matches the run opening at `at`, or `None` when it
/// is unclosed.
fn code_span_end(chars: &[char], at: usize) -> Option<usize> {
    let run = chars[at..].iter().take_while(|c| **c == '`').count();
    let mut j = at + run;
    while j < chars.len() {
        if chars[j] == '`' {
            let m = chars[j..].iter().take_while(|c| **c == '`').count();
            if m == run {
                return Some(j + m);
            }
            j += m;
        } else {
            j += 1;
        }
    }
    None
}

/// The alignment a separator cell (`---`, `:--`, `--:`, `:-:`) asks for.
fn parse_align(cell: &str) -> Option<Align> {
    let dashes = cell.trim_matches(':');
    if dashes.is_empty() || !dashes.chars().all(|c| c == '-') {
        return None;
    }
    Some(match (cell.starts_with(':'), cell.ends_with(':')) {
        (true, true) => Align::Center,
        (false, true) => Align::Right,
        _ => Align::Left,
    })
}

/// The columns `words` take on one line.
fn line_width(words: &[Word]) -> usize {
    words.iter().map(word_width).sum::<usize>() + words.len().saturating_sub(1)
}

/// One drawn line of a cell padded with spaces to `width` columns by `align`.
fn pad_cell(line: &[Word], width: usize, align: Align, lk: &Look) -> String {
    let gap = width.saturating_sub(line_width(line));
    let (left, right) = match align {
        Align::Left => (0, gap),
        Align::Right => (gap, 0),
        Align::Center => (gap / 2, gap - gap / 2),
    };
    format!("{}{}{}", " ".repeat(left), render_words(line, lk), " ".repeat(right))
}

/// A table row drawn in columns, each cell wrapped to its column, with no trailing spaces.
fn draw_row(cells: &[Vec<Word>], widths: &[usize], aligns: &[Align], lk: &Look) -> Vec<String> {
    let wrapped: Vec<Vec<Vec<Word>>> =
        widths.iter().enumerate().map(|(i, w)| cells.get(i).map_or_else(Vec::new, |c| wrap_words(c, *w))).collect();
    let height = wrapped.iter().map(Vec::len).max().unwrap_or(0).max(1);
    (0..height)
        .map(|n| {
            let drawn: Vec<String> = (0..widths.len())
                .map(|i| pad_cell(wrapped[i].get(n).map_or(&[][..], Vec::as_slice), widths[i], aligns[i], lk))
                .collect();
            drawn.join("  ").trim_end().to_string()
        })
        .collect()
}

/// Narrow the widest columns, one at a time, until the table fits in `width`. `None` when
/// that would squeeze a column below [`MIN_COLUMN`].
fn fit_widths(mut widths: Vec<usize>, width: usize) -> Option<Vec<usize>> {
    let room = width.saturating_sub(2 * widths.len().saturating_sub(1));
    let mut total: usize = widths.iter().sum();
    while total > room {
        let (i, widest) = widths.iter().copied().enumerate().max_by_key(|(_, w)| *w)?;
        if widest <= MIN_COLUMN {
            return None;
        }
        widths[i] -= 1;
        total -= 1;
    }
    Some(widths)
}

/// A table too narrow for columns: each row as `header: value` lines, a blank line between.
fn stacked(header: &[Vec<Word>], rows: &[Vec<Vec<Word>>], lk: &Look, width: usize) -> Vec<String> {
    let mut out = Vec::new();
    for (n, row) in rows.iter().enumerate() {
        if n > 0 {
            out.push(String::new());
        }
        for (name, cell) in header.iter().zip(row) {
            let mut words = name.clone();
            if let Some(tok) = words.last_mut().and_then(|w| w.last_mut()) {
                tok.text.push(':');
            }
            words.extend(cell.iter().cloned());
            out.extend(wrap_words(&words, width).iter().map(|l| render_words(l, lk)));
        }
    }
    out
}

/// A GitHub pipe table (header, separator, rows) drawn as aligned columns with a faint
/// rule under the header. In a narrow window cells wrap inside their columns, with a rule
/// between rows, and a table with too many columns for that is stacked. `None` when the
/// lines are not a table (no separator, or a header/body row whose cells do not line up), so
/// the caller can lay them out as ordinary prose instead.
pub(super) fn render_table(lines: &[String], lk: &Look, width: usize) -> Option<Vec<String>> {
    let as_written = || lines.iter().map(|l| l.trim_end().to_string()).collect();
    let rows: Vec<Vec<String>> = lines.iter().map(|l| split_row(l)).collect();
    let aligns = rows.get(1).and_then(|r| r.iter().map(|c| parse_align(c)).collect::<Option<Vec<Align>>>())?;
    let columns = aligns.len();
    if rows[0].len() != columns || rows.iter().skip(2).any(|r| r.len() > columns) {
        return None;
    }
    let words = |row: &[String], base: Span| -> Vec<Vec<Word>> {
        row.iter().map(|c| to_words(&parse_inline(&c.replace("\\|", "|"), base))).collect()
    };
    let header = words(&rows[0], Span::Bold);
    let body: Vec<Vec<Vec<Word>>> = rows.iter().skip(2).map(|r| words(r, Span::Plain)).collect();
    let natural: Vec<usize> = (0..columns)
        .map(|i| std::iter::once(&header).chain(&body).filter_map(|r| r.get(i)).map(|c| line_width(c)).max().unwrap_or(0).max(1))
        .collect();
    let Some(widths) = fit_widths(natural.clone(), width) else {
        return Some(if body.is_empty() { as_written() } else { stacked(&header, &body, lk, width) });
    };
    let rule = lk.rule_ink(&widths.iter().map(|w| "─".repeat(*w)).collect::<Vec<_>>().join("  "));
    let mut out = draw_row(&header, &widths, &aligns, lk);
    out.push(rule.clone());
    for (n, row) in body.iter().enumerate() {
        if n > 0 && widths != natural {
            out.push(rule.clone());
        }
        out.extend(draw_row(row, &widths, &aligns, lk));
    }
    Some(out)
}
