//! Fitting a card or menu into the rows the screen has. A card that is taller than the room
//! never loses its top (the title and the start of what it asks) or its choices: it gives up,
//! in this order, its blank spacer rows, then its asides (notes, descriptions, hints) down to
//! one row, then its scrolled body down to one row, then its key hints, then the asides.
//!
//! Each card draws itself for a [`Tight`] (how much it may show) and [`tightest`] picks the
//! loosest one that fits.

/// How much of itself a card may show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Tight {
    /// Blank rows between the parts.
    pub spaced: bool,
    /// The most rows each aside (a note, a description, a hint) takes; `None` is no cap.
    pub aside: Option<usize>,
    /// The most rows of the scrolled body (the command, the question, the menu's items).
    pub body: usize,
    /// The key hints row.
    pub keys: bool,
}

impl Tight {
    /// Everything shown.
    pub const LOOSE: Tight = Tight { spaced: true, aside: None, body: usize::MAX, keys: true };

    /// `rows` with at most [`Tight::aside`] of them; a cut one ends with `…`, within `width`.
    pub fn aside(&self, mut rows: Vec<String>, width: usize) -> Vec<String> {
        if let Some(cap) = self.aside.filter(|cap| rows.len() > *cap) {
            rows.truncate(cap);
            if let Some(last) = rows.last_mut() {
                *last = crate::render::truncate_to_width(&format!("{last} …"), width);
            }
        }
        rows
    }
}

/// The steps from showing everything to showing the least, loosest first.
fn steps(body_max: usize) -> impl Iterator<Item = Tight> {
    let loose = Tight::LOOSE;
    let close = Tight { spaced: false, ..loose };
    let one_aside = Tight { aside: Some(1), ..close };
    let bodies = (1..=body_max).rev().map(move |body| Tight { body, ..one_aside });
    let no_keys = Tight { body: 1, keys: false, ..one_aside };
    let bare = Tight { aside: Some(0), ..no_keys };
    [loose, close, one_aside].into_iter().chain(bodies).chain([no_keys, bare])
}

/// What `draw` gives for the loosest [`Tight`] whose rows (`rows_of`) fit in `budget`, or for
/// the tightest when none fits. `body_max` is the most body rows the card ever shows.
pub(super) fn tightest<T>(budget: usize, body_max: usize, draw: impl Fn(Tight) -> T, rows_of: impl Fn(&T) -> usize) -> T {
    let mut last = None;
    for t in steps(body_max) {
        let drawn = draw(t);
        if rows_of(&drawn) <= budget {
            return drawn;
        }
        last = Some(drawn);
    }
    last.unwrap_or_else(|| draw(Tight::LOOSE))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A card: a title, a blank, `body` rows (cut to the tight body), an aside of 3 rows,
    /// the choices and the keys.
    fn card(t: Tight, body: usize) -> Vec<String> {
        let mut rows = vec!["TITLE".to_string()];
        if t.spaced {
            rows.push(String::new());
        }
        rows.extend((0..body.min(t.body)).map(|i| format!("body {i}")));
        rows.extend(t.aside(vec!["note a".into(), "note b".into(), "note c".into()], 40));
        rows.push("CHOICES".into());
        if t.keys {
            rows.push("keys".into());
        }
        rows
    }

    #[test]
    fn a_card_that_fits_shows_everything() {
        let rows = tightest(100, 12, |t| card(t, 5), Vec::len);
        assert_eq!(rows.len(), 12);
    }

    #[test]
    fn a_tall_card_keeps_its_title_and_choices_and_gives_up_the_rest_in_order() {
        let rows = tightest(9, 12, |t| card(t, 10), Vec::len);
        assert_eq!(rows[0], "TITLE");
        assert!(rows.contains(&"CHOICES".to_string()) && rows.contains(&"keys".to_string()), "{rows:?}");
        assert!(rows.contains(&"note a …".to_string()), "asides first shrink to one row: {rows:?}");
        assert_eq!(rows.len(), 9);
        assert_eq!(rows[1], "body 0", "no blank, the body from its top: {rows:?}");
        let tiny = tightest(3, 12, |t| card(t, 10), Vec::len);
        assert_eq!(tiny, vec!["TITLE", "body 0", "CHOICES"]);
        let none = tightest(1, 12, |t| card(t, 10), Vec::len);
        assert_eq!(none[0], "TITLE", "the tightest when nothing fits");
    }
}
