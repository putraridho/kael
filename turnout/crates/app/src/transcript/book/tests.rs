use super::*;

const VIEW: f64 = 600.0;

/// A made-up chat: each turn has a head, some answer parts and a foot, of heights that come from
/// their numbers, and a guess that is well off.
struct Fake {
    grown: HashMap<Key, f64>,
    laid_out: Vec<Key>,
    running: Option<usize>,
    answers: usize,
    wide: f64,
}

impl Fake {
    fn new() -> Self {
        Self {
            grown: HashMap::new(),
            laid_out: Vec::new(),
            running: None,
            answers: 3,
            wide: 1.0,
        }
    }

    fn px(&self, key: Key) -> f64 {
        if key == Key::AFTER {
            return 24.0 + self.grown.get(&key).unwrap_or(&0.0);
        }
        let mix = (key.turn * 7919 + key.part * 104_729) % 271;
        (20.0 + mix as f64) * self.wide + self.grown.get(&key).unwrap_or(&0.0)
    }

    fn all(&self, turns: std::ops::Range<usize>) -> f64 {
        let turn = |turn| (0..self.answers + 2).map(move |part| self.px(Key { turn, part }));
        turns.flat_map(turn).sum::<f64>() + self.px(Key::AFTER)
    }
}

impl Parts for Fake {
    fn count(&mut self, _: usize) -> usize {
        self.answers + 2
    }
    fn guess(&mut self, turn: usize) -> f64 {
        [40.0, 900.0, 2500.0][turn % 3]
    }
    fn measure(&mut self, key: Key) -> f64 {
        self.laid_out.push(key);
        self.px(key)
    }
    fn rests(&mut self, turn: usize) -> bool {
        self.running != Some(turn)
    }
}

fn opened(turns: std::ops::Range<usize>) -> (Book, Fake) {
    let (mut book, mut fake) = (Book::default(), Fake::new());
    book.fit(turns.start, turns.end, &mut fake);
    (book, fake)
}

/// The parts follow each other with no gap and fill the view.
fn whole(shown: &[(Key, f64)], fake: &Fake) {
    for pair in shown.windows(2) {
        assert!((pair[0].1 + fake.px(pair[0].0) - pair[1].1).abs() < 0.01, "{pair:?}");
    }
    let last = shown.last().map(|(k, y)| y + fake.px(*k));
    assert!(shown[0].1 <= 0.01, "nothing missing at the top: {shown:?}");
    assert!(last.is_some_and(|end| end >= VIEW - 0.01), "nor at the end: {shown:?}");
}

#[test]
fn a_long_chat_opens_at_its_end_with_only_that_laid_out() {
    let (mut book, mut fake) = opened(0..3000);
    let shown = book.settle(VIEW, 0.0, &mut fake);
    whole(&shown, &fake);
    assert_eq!(shown.last(), Some(&(Key::AFTER, VIEW - 24.0)));
    assert!(fake.laid_out.len() < 20, "{} parts", fake.laid_out.len());
    assert_eq!(book.offset(), -book.most());
}

#[test]
fn a_short_chat_starts_at_the_top() {
    let (mut book, mut fake) = opened(0..1);
    fake.answers = 0;
    let shown = book.settle(2000.0, 0.0, &mut fake);
    assert_eq!((shown[0].1, book.offset(), book.most()), (0.0, 0.0, 0.0));
    assert!(!book.scroll(40.0) && !book.scroll(-40.0), "nowhere to go");
    let (mut none, mut fake) = opened(0..0);
    assert_eq!(none.settle(VIEW, 0.0, &mut fake), [(Key::AFTER, 0.0)]);
}

/// Scrolls all the way up and back by steps of `by`, and checks at every one that whatever was in
/// view moved by exactly that.
fn scrolls_true(by: f64, ahead: usize) {
    let (mut book, mut fake) = opened(5..125);
    let mut shown = book.settle(VIEW, 0.0, &mut fake);
    for by in [by, -by] {
        let mut steps = 0;
        while book.scroll(by) {
            let now = book.settle(VIEW, 0.0, &mut fake);
            whole(&now, &fake);
            let moved = |(key, y): &(Key, f64)| {
                now.iter().find(|(k, _)| k == key).map(|(_, at)| at - y)
            };
            let moves: Vec<f64> = shown.iter().filter_map(moved).collect();
            for m in &moves {
                let at_an_end = m.abs() < by.abs() && (book.offset() == 0.0 || book.offset() == -book.most());
                assert!((m - by).abs() < 0.05 || at_an_end, "moved {m}, not {by}");
            }
            let mut left = ahead;
            book.ahead(900.0, &mut fake, || {
                left = left.saturating_sub(1);
                left > 0
            });
            shown = now;
            steps += 1;
            assert!(steps < 200_000, "it ends");
        }
    }
    assert!((book.most() - (fake.all(5..125) - VIEW)).abs() < 1.0, "every height is known now");
}

#[test]
fn what_is_read_moves_only_by_what_is_scrolled_whatever_the_guesses_were() {
    scrolls_true(37.0, 0);
    scrolls_true(120.0, 3);
    scrolls_true(528.0, 1);
    scrolls_true(1900.0, 0);
}

#[test]
fn older_turns_come_in_over_the_view_without_moving_it() {
    let (mut book, mut fake) = opened(2960..3000);
    book.settle(VIEW, 0.0, &mut fake);
    book.scroll(700.0);
    let before = book.settle(VIEW, 0.0, &mut fake);
    let was = book.offset();
    book.take_corrected();
    book.fit(3, 3000, &mut fake);
    let after = book.settle(VIEW, 0.0, &mut fake);
    assert_eq!(before, after);
    let corrected = book.take_corrected();
    assert!((book.offset() - was - corrected).abs() < 1.0, "it says how the scroll changed");
    assert!(corrected < -100_000.0);
}

#[test]
fn a_far_jump_lands_in_the_middle_with_the_view_full() {
    let (mut book, mut fake) = opened(0..3000);
    book.settle(VIEW, 0.0, &mut fake);
    book.scroll(book.most() / 2.0);
    fake.laid_out.clear();
    whole(&book.settle(VIEW, 0.0, &mut fake), &fake);
    assert!(fake.laid_out.len() < 20);
    book.show_start();
    let shown = book.settle(VIEW, 0.0, &mut fake);
    assert_eq!(shown[0], (Key { turn: 0, part: 0 }, 0.0));
    assert_eq!(book.offset(), 0.0);
    book.show_end(0.0);
    whole(&book.settle(VIEW, 0.0, &mut fake), &fake);
    assert_eq!(book.offset(), -book.most());
}

#[test]
fn a_place_noted_can_be_shown_again_in_another_book() {
    let (mut book, mut fake) = opened(0..300);
    book.settle(VIEW, 0.0, &mut fake);
    for _ in 0..40 {
        book.scroll(333.0);
        book.settle(VIEW, 0.0, &mut fake);
    }
    let shown = book.settle(VIEW, 0.0, &mut fake);
    let (key, above) = book.at_top().unwrap_or((Key::AFTER, 0.0));
    let (mut again, mut fake) = opened(key.turn - 3..300);
    again.show_part(key, above);
    assert!(!again.knows_place(), "its scroll says nothing yet");
    let there = again.settle(VIEW, 0.0, &mut fake);
    assert!(again.knows_place() && again.offset() < 0.0);
    assert_eq!(there.len(), shown.len());
    for (a, b) in there.iter().zip(&shown) {
        assert!(a.0 == b.0 && (a.1 - b.1).abs() < 0.01, "{a:?} {b:?}");
    }
}

#[test]
fn parts_near_the_view_are_made_ready_nearest_first() {
    let (mut book, mut fake) = opened(0..300);
    book.settle(VIEW, 0.0, &mut fake);
    book.scroll(3000.0);
    let shown = book.settle(VIEW, 0.0, &mut fake);
    fake.laid_out.clear();
    assert!(!book.ahead(800.0, &mut fake, || true));
    let up = shown[0].0;
    assert_eq!(fake.laid_out.first().map(|k| *k != up), Some(true));
    let made = std::mem::take(&mut fake.laid_out);
    assert!(made.iter().any(|k| *k < up) && made.iter().any(|k| *k > up));
    assert!(made.len() < 40);
    assert!(!book.ahead(800.0, &mut fake, || true));
    assert!(fake.laid_out.is_empty(), "once");
    book.doubt_from(0);
    assert!(book.ahead(800.0, &mut fake, || false), "asked to stop, some are left");
    assert!(fake.laid_out.is_empty());
}

#[test]
fn a_turn_that_runs_is_not_made_ready_over_and_over() {
    let (mut book, mut fake) = opened(0..9);
    fake.running = Some(8);
    book.settle(VIEW, 0.0, &mut fake);
    book.scroll(2000.0);
    book.settle(VIEW, 0.0, &mut fake);
    book.doubt_from(8);
    fake.laid_out.clear();
    book.ahead(5000.0, &mut fake, || true);
    assert!(fake.laid_out.iter().all(|k| k.turn != 8));
}

#[test]
fn text_that_comes_in_at_the_end_leaves_the_view_where_it_is() {
    let (mut book, mut fake) = opened(0..50);
    let before = book.settle(VIEW, 0.0, &mut fake);
    fake.grown.insert(Key { turn: 49, part: 3 }, 90.0);
    let after = book.settle(VIEW, 0.0, &mut fake);
    assert_eq!(before[0], after[0]);
    assert!((book.most() + book.offset() - 90.0).abs() < 0.01, "the end is further down");
    // More answer: the foot is a later part, and the ones before it stay.
    fake.answers = 4;
    let more = book.settle(VIEW, 0.0, &mut fake);
    assert_eq!(before[0], more[0]);
    // It got shorter than the view: the chat comes down with its end.
    fake.answers = 1;
    fake.grown.clear();
    let less = book.settle(VIEW, 0.0, &mut fake);
    whole(&less, &fake);
}

#[test]
fn what_a_running_turn_adds_under_the_view_moves_the_end() {
    let (mut book, mut fake) = opened(0..50);
    fake.running = Some(49);
    book.settle(VIEW, 0.0, &mut fake);
    // Two more parts of the answer, which start under the view, and a taller end.
    fake.grown.insert(Key { turn: 49, part: 3 }, 200.0);
    fake.answers = 5;
    let shown = book.settle(VIEW, 0.0, &mut fake);
    let (last, y) = shown.last().copied().unwrap_or((Key::AFTER, 0.0));
    let rest: f64 = (last.part..7).map(|part| fake.px(Key { turn: 49, part })).sum();
    assert_ne!(last, Key::AFTER);
    book.tail(VIEW, true, &mut fake);
    let left = y + rest + fake.px(Key::AFTER) - VIEW;
    assert!((book.most() + book.offset() - left).abs() < 0.01, "the end is {left} on");
}

#[test]
fn a_chat_with_no_turns_scrolls_when_it_is_taller_than_the_view() {
    let (mut book, mut fake) = opened(0..0);
    fake.grown.insert(Key::AFTER, 900.0);
    assert_eq!(book.settle(VIEW, 0.0, &mut fake), [(Key::AFTER, VIEW - 924.0)]);
    assert!(book.scroll(100.0));
    assert_eq!(book.settle(VIEW, 0.0, &mut fake), [(Key::AFTER, VIEW - 824.0)]);
    book.show_start();
    assert_eq!(book.settle(VIEW, 0.0, &mut fake), [(Key::AFTER, 0.0)]);
}

#[test]
fn another_width_keeps_the_line_at_the_top() {
    let (mut book, mut fake) = opened(0..300);
    book.settle(VIEW, 0.0, &mut fake);
    book.scroll(5000.0);
    let before = book.settle(VIEW, 0.0, &mut fake);
    let share = -before[0].1 / fake.px(before[0].0);
    fake.wide = 1.7;
    book.doubt_all();
    fake.laid_out.clear();
    let after = book.settle(VIEW, 0.0, &mut fake);
    whole(&after, &fake);
    assert_eq!(after[0].0, before[0].0);
    assert!((-after[0].1 / fake.px(after[0].0) - share).abs() < 0.01);
    assert!(fake.laid_out.len() < 20, "only what is in view is laid out again");
}

#[test]
fn a_picture_read_in_over_the_edge_moves_nothing_that_starts_in_view() {
    let (mut book, mut fake) = opened(0..300);
    book.settle(VIEW, 0.0, &mut fake);
    book.scroll(5000.0);
    let mut before = book.settle(VIEW, 0.0, &mut fake);
    while before[0].1 > -5.0 {
        book.scroll(-7.0);
        before = book.settle(VIEW, 0.0, &mut fake);
    }
    fake.grown.insert(before[0].0, 200.0);
    book.look_again();
    let after = book.settle(VIEW, 0.0, &mut fake);
    whole(&after, &fake);
    let at = |shown: &[(Key, f64)], key| shown.iter().find(|(k, _)| *k == key).map(|(_, y)| *y);
    assert_eq!(at(&after, before[1].0), Some(before[1].1));
}

#[test]
fn a_chat_that_goes_on_as_another_starts_at_its_end() {
    let (mut book, mut fake) = opened(0..300);
    book.settle(VIEW, 0.0, &mut fake);
    book.scroll(9000.0);
    book.settle(VIEW, 0.0, &mut fake);
    book.fit(299, 300, &mut fake);
    let shown = book.settle(VIEW, 0.0, &mut fake);
    assert_eq!(shown[0].0.turn, 299);
    // And a turn added goes under it.
    book.fit(299, 301, &mut fake);
    book.settle(VIEW, 0.0, &mut fake);
    assert!((book.most() - (fake.all(299..301) - VIEW).max(0.0)).abs() < 2501.0);
    assert_eq!(book.near(0.0).map(|n| n.0), Some(299));
}

/// Presses End and draws frames until nothing moves, as the window does. Gives what is shown
/// then, and whether the end is still followed.
fn goes_to_the_end(book: &mut Book, fake: &mut Fake, ease: Option<f64>) -> (Vec<(Key, f64)>, bool) {
    use crate::follow::{Follow, Move};
    book.take_corrected();
    let mut follow = Follow::default();
    follow.stay();
    follow.step(book.offset(), book.most(), ease, 0.0);
    if book.most() + book.offset() > VIEW {
        book.show_end(VIEW);
    }
    follow.land();
    let mut shown = Vec::new();
    for _ in 0..200 {
        if let Move::To(y) = follow.step(book.offset(), book.most(), ease, 0.0) {
            book.scroll(y - book.offset());
        }
        shown = book.settle(VIEW, 0.0, fake);
        book.tail(VIEW, follow.following(), fake);
        book.ahead(VIEW * 1.5, fake, || false);
        follow.corrected(book.take_corrected());
    }
    (shown, follow.following())
}

#[test]
fn the_end_key_lands_on_the_true_end_whatever_the_guesses_were() {
    // Taller and shorter than was thought, from near the end and from far up, eased and at once.
    for wide in [0.55, 1.0, 1.9] {
        for up in [90.0, 700.0, 4000.0, 60_000.0] {
            for ease in [Some(1.0), None] {
                let (mut book, mut fake) = opened(0..300);
                book.settle(VIEW, 0.0, &mut fake);
                book.scroll(up);
                book.settle(VIEW, 0.0, &mut fake);
                // The text size changed, and an answer came in from elsewhere.
                fake.wide = wide;
                book.doubt_all();
                book.fit(0, 301, &mut fake);
                book.settle(VIEW, 0.0, &mut fake);
                let (shown, follows) = goes_to_the_end(&mut book, &mut fake, ease);
                whole(&shown, &fake);
                let end = fake.px(Key::AFTER);
                assert!(
                    matches!(shown.last(), Some((Key::AFTER, y)) if (y + end - VIEW).abs() <= 1.0),
                    "wide {wide}, from {up}, {ease:?}: {:?}",
                    shown.last()
                );
                assert!(follows, "and what comes in after is followed");
            }
        }
    }
}
