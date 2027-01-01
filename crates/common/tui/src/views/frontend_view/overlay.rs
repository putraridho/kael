//! An open sheet drawn over the full screen: a centred box on the panel colour, opened by a
//! bright top rule, over the screen dimmed to the empty ink (blanked with colour off, so the
//! box still reads apart). The box ends with the keys it answers to: `[esc] close`, and
//! `[↑↓] scroll` with where you are when the sheet is taller than the room.
//!
//! ```text
//!   …dimmed chat…  ━━ COST THIS SESSION ─────────────  …dimmed…
//!   …dimmed chat…  model        turns   tokens         …dimmed…
//!   …dimmed chat…  [esc] close                         …dimmed…
//! ```

use kael_shared::domain::kbd::cap;
use crate::app::screen_state::OpenSheet;
use crate::render::motion::{Edge, Reveal};
use crate::render::look::{self, Look};
use crate::render::width::{pad_to_width, spread};
use crate::render::{char_width, display_width, strip_ansi, truncate_to_width};

/// Rows of the screen left dimmed above and below the box, when the screen has them to spare.
const MARGIN: usize = 1;
/// The narrowest the box is drawn (inside its padding), however narrow the sheet.
const MIN_INNER: usize = 20;

/// Whether the sheet opens under its own bright rule; if not, the box draws one.
fn has_top_rule(sheet: &OpenSheet) -> bool {
    sheet.rows.first().is_some_and(|r| strip_ansi(r).starts_with(look::MENU_EDGE))
}

/// The rows the box has besides the sheet's own: the drawn top rule (if any) and the keys.
fn chrome(sheet: &OpenSheet) -> usize {
    usize::from(!has_top_rule(sheet)) + 1
}

/// The rows of the sheet a screen `height` rows tall shows at once.
pub fn page(sheet: &OpenSheet, height: usize) -> usize {
    let room = if height > 2 * MARGIN + chrome(sheet) + 2 { height - 2 * MARGIN } else { height };
    room.saturating_sub(chrome(sheet)).max(1).min(sheet.rows.len().max(1))
}

/// The columns `from..to` of a plain row; a wide character cut by either edge becomes spaces.
fn columns(plain: &str, from: usize, to: usize) -> String {
    let mut out = String::new();
    let mut at = 0;
    for c in plain.chars() {
        let cw = char_width(c);
        let end = at + cw;
        if at >= to {
            break;
        }
        if at >= from && end <= to {
            out.push(c);
        } else if end > from {
            out.push_str(&" ".repeat(end.min(to) - at.max(from)));
        }
        at = end;
    }
    out
}

/// A screen row out of sight behind the box, dimmed as far as the box's opening has gone.
fn dim(plain: &str, open: &Reveal, lk: &Look) -> String {
    if lk.style.enabled {
        lk.paint(open.scrim(), plain)
    } else {
        " ".repeat(display_width(plain))
    }
}

/// Draw `sheet` over `rows` (the whole screen, each row at most `width` columns).
pub fn draw(rows: &mut [String], sheet: &OpenSheet, width: usize, open: &Reveal, lk: &Look) {
    draw_keyed(rows, sheet, &[(cap::ESC, "close")], width, open, lk);
}

/// [`draw`] with the sheet's own keys on its last row instead of `esc close` (a menu whose
/// keys do something else).
pub fn draw_keyed(rows: &mut [String], sheet: &OpenSheet, own: &[(&str, &str)], width: usize, open: &Reveal, lk: &Look) {
    let height = rows.len();
    let shown = page(sheet, height);
    let scroll = sheet.scroll.min(sheet.rows.len().saturating_sub(shown));
    let taller = sheet.rows.len() > shown;
    let mut keys = own.to_vec();
    if taller {
        keys.push((cap::UP_DOWN, "scroll"));
    }
    let at = if taller { lk.faint(&format!("{}-{} of {}", scroll + 1, scroll + shown, sheet.rows.len())) } else { String::new() };
    let keys_w = display_width(&look::keys(&keys, usize::MAX, lk)) + if at.is_empty() { 0 } else { display_width(&at) + 2 };
    let widest = sheet.rows.iter().map(|r| display_width(r)).max().unwrap_or(0);
    let inner = widest.max(keys_w).max(MIN_INNER).min(width.saturating_sub(2)).max(1);

    let mut body: Vec<String> = Vec::with_capacity(shown + 2);
    if !has_top_rule(sheet) {
        body.push(lk.ink(&look::MENU_EDGE.to_string().repeat(inner)));
    }
    body.extend(sheet.rows.iter().skip(scroll).take(shown).cloned());
    body.push(spread(&look::keys(&keys, inner, lk), &at, inner));
    draw_box(rows, &body, inner, width, open, lk);
}

/// The widest a sheet's rows can be and still show whole in the box on a screen `cols`
/// wide: the frame's columns less the box's padding. Sheets are laid out at most this wide.
pub fn sheet_room(cols: usize) -> usize {
    cols.saturating_sub(1).max(20).saturating_sub(2).max(1)
}

/// The rows an open picker may take on a screen `height` rows tall: all but a margin.
pub fn picker_room(height: usize) -> usize {
    if height > 2 * MARGIN + 4 {
        height - 2 * MARGIN
    } else {
        height
    }
}

/// Draw `body`, rows already laid out with their own keys (an open picker), as the centred
/// box over `rows`.
pub fn draw_rows(rows: &mut [String], body: &[String], width: usize, open: &Reveal, lk: &Look) {
    let widest = body.iter().map(|r| display_width(r)).max().unwrap_or(0);
    let inner = widest.max(MIN_INNER).min(width.saturating_sub(2)).max(1);
    draw_box(rows, body, inner, width, open, lk);
}

/// The room an interactive view gets on a screen `width` by `height`: inside the box's
/// padding, with a dimmed row above and below when the screen has them.
pub fn view_room(width: usize, height: usize) -> (usize, usize) {
    let h = if height > 2 * MARGIN + 6 { height - 2 * MARGIN } else { height };
    (width.saturating_sub(2).max(1), h.max(1))
}

/// Draw an interactive view over `rows` (the whole screen): the same box as a sheet, as
/// wide as the view's widest row. Returns where the text cursor goes on the screen, if the
/// view has one.
pub fn draw_view(rows: &mut [String], view: &crate::views::interactive::Drawn, width: usize, open: &Reveal, lk: &Look) -> Option<(usize, usize)> {
    let room = width.saturating_sub(2).max(1);
    let inner = view.rows.iter().map(|r| display_width(r)).max().unwrap_or(0).clamp(MIN_INNER.min(room), room);
    let (top, left) = draw_box(rows, &view.rows, inner, width, open, lk);
    view.cursor.filter(|(r, _)| *r < rows.len().saturating_sub(top)).map(|(r, c)| (top + r, left + 1 + c.min(inner)))
}

/// Draw `body` (rows at most `inner` wide) in a centred box on the panel colour over `rows`,
/// the rest of the screen dimmed. While it opens (`open`), the screen dims in steps, the top
/// rule draws out from the centre and the rows ink in. Returns the box's top row and left column.
fn draw_box(rows: &mut [String], body: &[String], inner: usize, width: usize, open: &Reveal, lk: &Look) -> (usize, usize) {
    let height = rows.len();
    let boxw = (inner + 2).min(width);
    let mut body = body[..body.len().min(height)].to_vec();
    open.rows(&mut body, inner, Edge::Centre, lk);
    let body = &body;
    let top = (height - body.len()) / 2;
    let left = (width - boxw) / 2;
    for (i, row) in rows.iter_mut().enumerate() {
        let plain = strip_ansi(row);
        let Some(line) = i.checked_sub(top).and_then(|j| body.get(j)) else {
            *row = dim(&columns(&plain, 0, width), open, lk);
            continue;
        };
        let inside = pad_to_width(&truncate_to_width(line, inner), inner);
        let boxed = lk.on_panel(&truncate_to_width(&format!(" {inside} "), boxw));
        let right = columns(&plain, left + boxw, width);
        *row = format!("{}{boxed}{}", dim(&pad_to_width(&columns(&plain, 0, left), left), open, lk), dim(right.trim_end(), open, lk));
    }
    (top, left)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::Style;

    fn sheet(rows: &[&str]) -> OpenSheet {
        OpenSheet::new(&rows.join("\n"))
    }

    #[test]
    fn a_sheet_laid_out_at_the_sheet_room_shows_whole_in_the_box() {
        let lk = Look::new(Style::off());
        for cols in [60usize, 80, 100, 109] {
            let w = cols - 1;
            let room = sheet_room(cols);
            let top = look::menu_top("cost this session", "1 turn · 250ms", room, &lk);
            let mut rows = vec![String::new(); 10];
            draw(&mut rows, &sheet(&[top.as_str(), "x"]), w, &Reveal::OPEN, &lk);
            let shown = rows.iter().find(|r| r.contains("COST")).unwrap();
            assert!(shown.contains("1 turn · 250ms"), "{cols}: the meta is cut: {shown:?}");
        }
    }

    #[test]
    fn columns_cut_wide_characters_into_spaces() {
        assert_eq!(columns("abcdef", 2, 4), "cd");
        assert_eq!(columns("a日本", 2, 5), " 本");
        assert_eq!(columns("ab", 1, 9), "b");
    }

    #[test]
    fn the_box_is_centred_with_its_keys_and_the_screen_blanked_with_colour_off() {
        let lk = Look::new(Style::off());
        let mut rows: Vec<String> = (0..10).map(|i| format!("chat row {i} {}", "x".repeat(50))).collect();
        draw(&mut rows, &sheet(&["━━ COST ───────────────────", "model   turns", "┄┄┄┄"]), 60, &Reveal::OPEN, &lk);
        let at = rows.iter().position(|r| r.contains("━━ COST")).expect("the sheet is drawn");
        assert_eq!(at, 3, "centred: {rows:#?}");
        assert!(rows[at + 3].trim().starts_with("[esc] close"), "{rows:#?}");
        assert!(rows.iter().all(|r| !r.contains("chat row")), "the screen behind is blanked: {rows:#?}");
        assert!(rows.iter().all(|r| display_width(r) <= 60));
        let lead = rows[at].find('━').unwrap();
        assert!(lead > 10, "the box sits in the middle: {}", rows[at]);
    }

    #[test]
    fn with_colour_the_screen_behind_is_dimmed_not_lost() {
        let lk = Look::with(Style::on(), crate::render::ColorDepth::TrueColor, look::DARK);
        let mut rows: Vec<String> = (0..12).map(|i| format!("chat row {i}")).collect();
        draw(&mut rows, &sheet(&["━━ WHY ────", "routed to codex"]), 80, &Reveal::OPEN, &lk);
        assert_eq!(rows[0], lk.empty("chat row 0"));
        assert!(rows.iter().any(|r| strip_ansi(r).contains("routed to codex")));
        assert!(rows.iter().any(|r| r.contains("\x1b[48;")), "the box is on the panel colour");
    }

    #[test]
    fn a_sheet_without_its_own_rule_gets_one_and_a_tall_sheet_scrolls() {
        let lk = Look::new(Style::off());
        let long: Vec<String> = (0..40).map(|i| format!("line {i}")).collect();
        let mut s = OpenSheet::new(&long.join("\n"));
        s.page = page(&s, 12);
        assert_eq!(s.page, 8, "12 rows less a margin above and below, the rule and the keys");
        s.scroll_by(100);
        let mut rows = vec![String::new(); 12];
        draw(&mut rows, &s, 60, &Reveal::OPEN, &lk);
        assert!(rows[1].trim().starts_with("━━━━"), "{rows:#?}");
        assert!(rows.iter().any(|r| r.contains("line 39")), "scrolled to the end: {rows:#?}");
        assert!(!rows.iter().any(|r| r.contains("line 31 ")));
        assert!(rows[10].contains("[esc] close   [↑↓] scroll") && rows[10].trim_end().ends_with("33-40 of 40"), "{rows:#?}");
    }

    #[test]
    fn a_tiny_screen_still_shows_the_top_of_the_sheet() {
        let lk = Look::new(Style::off());
        let mut rows = vec![String::new(); 3];
        draw(&mut rows, &sheet(&["━━ CONFIG ──", "a", "b", "c", "d"]), 30, &Reveal::OPEN, &lk);
        assert!(rows[0].contains("CONFIG"), "{rows:#?}");
        assert!(rows[2].contains("[esc] close"), "{rows:#?}");
    }
}
