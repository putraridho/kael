//! How things move: each move's length and curve, a value on its way from one place to another,
//! and words giving way to the next ones. Time comes in as milliseconds on the window's own
//! clock, so every move takes the same time on a 60 Hz and a 120 Hz screen.

/// A timing curve, as CSS writes it: `cubic-bezier(x1, y1, x2, y2)`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Curve {
    x1: f32,
    y1: f32,
    x2: f32,
    y2: f32,
}

impl Curve {
    /// A curve through (0, 0), its two handles and (1, 1).
    pub const fn new(x1: f32, y1: f32, x2: f32, y2: f32) -> Self {
        Self { x1, y1, x2, y2 }
    }

    /// How far along the move is (0 to 1, a little past 1 for a curve that overshoots) once the
    /// share `t` of its time has gone.
    pub fn at(self, t: f32) -> f32 {
        if t <= 0.0 {
            return 0.0;
        }
        if t >= 1.0 {
            return 1.0;
        }
        let along = |a: f32, b: f32, s: f32| {
            let r = 1.0 - s;
            3.0 * r * r * s * a + 3.0 * r * s * s * b + s * s * s
        };
        let (mut low, mut high) = (0.0_f32, 1.0_f32);
        for _ in 0..18 {
            let mid = (low + high) / 2.0;
            if along(self.x1, self.x2, mid) < t {
                low = mid;
            } else {
                high = mid;
            }
        }
        along(self.y1, self.y2, (low + high) / 2.0)
    }
}

/// One kind of move: how long it takes and its curve.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Pace {
    /// How long it takes, in milliseconds.
    pub ms: u32,
    /// How it speeds up and slows down.
    pub curve: Curve,
}

impl Pace {
    /// A row, a block or a list opening or closing: fast at first, slow at the end.
    pub const OPEN: Pace = Pace {
        ms: 120,
        curve: Curve::new(0.19, 1.0, 0.22, 1.0),
    };
    /// A message just sent settling into place: crisp ease-out with no bounce.
    pub const POP: Pace = Pace {
        ms: 110,
        curve: Curve::new(0.2, 0.0, 0.0, 1.0),
    };
    /// Buttons that show while the pointer is over what they act on, coming in.
    pub const SHOW: Pace = Pace {
        ms: 90,
        curve: Curve::new(0.32, 0.72, 0.0, 1.0),
    };
    /// The same buttons leaving.
    pub const HIDE: Pace = Pace {
        ms: 60,
        curve: Curve::new(0.32, 0.72, 0.0, 1.0),
    };
    /// New words of an answer fading in.
    pub const FADE: Pace = Pace {
        ms: 400,
        curve: Curve::new(0.0, 0.0, 0.58, 1.0),
    };
    /// Words on a line rolling over to the next ones.
    pub const ROLL: Pace = Pace {
        ms: 110,
        curve: Curve::new(0.2, 0.0, 0.0, 1.0),
    };

    /// The working mark arriving, and giving way to how the turn ended.
    pub const MARK: Pace = Pace {
        ms: 160,
        curve: Curve::new(0.2, 0.0, 0.0, 1.0),
    };

    /// How far along a move at this pace is, `gone` milliseconds after it started.
    pub fn at(self, gone: u64) -> f32 {
        self.curve.at(gone as f32 / self.ms.max(1) as f32)
    }

    /// Whether a move at this pace is over `gone` milliseconds after it started.
    pub fn over(self, gone: u64) -> bool {
        gone >= u64::from(self.ms)
    }
}

/// A value on its way to where it should be. A new target halfway starts from where the value
/// is, so nothing jumps.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Glide {
    from: f32,
    to: f32,
    since: u64,
    pace: Pace,
}

impl Glide {
    /// A value at rest at `at`.
    pub fn resting(at: f32, pace: Pace) -> Self {
        Self {
            from: at,
            to: at,
            since: 0,
            pace,
        }
    }

    /// Sends the value to `to` from where it is at `now`; nothing changes when it is already on
    /// its way there.
    pub fn head_for(&mut self, to: f32, now: u64) {
        if self.to != to {
            self.from = self.at(now);
            self.to = to;
            self.since = now;
        }
    }

    /// Sends the value to `to` as [`Glide::head_for`] does, at another pace.
    pub fn head_for_at(&mut self, to: f32, now: u64, pace: Pace) {
        if self.to != to {
            self.head_for(to, now);
            self.pace = pace;
        }
    }

    /// Puts the value where it was going at once.
    pub fn finish(&mut self) {
        self.from = self.to;
    }

    /// The value at `now`.
    pub fn at(&self, now: u64) -> f32 {
        if !self.moving(now) {
            return self.to;
        }
        self.from + (self.to - self.from) * self.pace.at(now.saturating_sub(self.since))
    }

    /// Whether the value has further to go at `now`.
    pub fn moving(&self, now: u64) -> bool {
        self.from != self.to && !self.pace.over(now.saturating_sub(self.since))
    }
}

/// How long the pointer rests on something before its buttons come in, so passing over a
/// conversation lights nothing up.
pub const REST_MS: u64 = 0;

/// Buttons that show only while the pointer or the keyboard is on what they act on.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Appearing {
    shows: Glide,
    wanted: Option<u64>,
}

impl Default for Appearing {
    fn default() -> Self {
        Self {
            shows: Glide::resting(0.0, Pace::SHOW),
            wanted: None,
        }
    }
}

impl Appearing {
    /// How much of the buttons shows at `now`, and whether that is still changing: `over` while
    /// the pointer is there, after it rests `rest` milliseconds; `keyed` while the keyboard is,
    /// with no wait and no fade; `still` with motion reduced.
    pub fn at(&mut self, over: bool, keyed: bool, rest: u64, now: u64, still: bool) -> (f32, bool) {
        if !over && !keyed {
            self.wanted = None;
            self.shows.head_for_at(0.0, now, Pace::HIDE);
        } else {
            let since = *self.wanted.get_or_insert(now);
            if !keyed && !still && now.saturating_sub(since) < rest {
                return (self.shows.at(now), true);
            }
            self.shows.head_for_at(1.0, now, Pace::SHOW);
        }
        if keyed || still {
            self.shows.finish();
        }
        (self.shows.at(now), self.shows.moving(now))
    }
}

/// When each stretch of a growing text came in, so it fades in once, by its own age: a pause in
/// the text leaves nothing half faded.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Ink {
    /// Each stretch still fading: where it ends and when it came in, oldest first.
    fresh: Vec<(usize, u64)>,
    /// How much from the start is all the way there.
    solid: usize,
}

impl Ink {
    /// Notes that the text is `len` bytes long at `now`.
    pub fn grow(&mut self, len: usize, now: u64) {
        while self.fresh.last().is_some_and(|(end, _)| *end > len) {
            self.fresh.pop();
        }
        self.solid = self.solid.min(len);
        let end = self.fresh.last().map_or(self.solid, |(end, _)| *end);
        if len > end {
            self.fresh.push((len, now));
        }
        let old = self
            .fresh
            .iter()
            .take_while(|(_, came)| Pace::FADE.over(now.saturating_sub(*came)))
            .count();
        if let Some((end, _)) = self.fresh.drain(..old).next_back() {
            self.solid = end;
        }
    }

    /// All `len` bytes are there already, with nothing left to fade.
    pub fn settle(&mut self, len: usize) {
        self.fresh.clear();
        self.solid = len;
    }

    /// The stretches still fading at `now`, each with how much of it shows, 0 to 1.
    pub fn fading(&self, now: u64) -> Vec<(std::ops::Range<usize>, f32)> {
        let mut from = self.solid;
        self.fresh
            .iter()
            .map(|&(end, came)| {
                let stretch = from..end;
                from = end;
                (stretch, Pace::FADE.at(now.saturating_sub(came)))
            })
            .collect()
    }
}

/// How long words stay on a line before others may take their place. New words that come sooner
/// wait, and only the newest of them show, so a line never changes more than twice a second.
pub const WORDS_STAY_MS: u64 = 500;

/// A line whose words change now and then: the ones showing, and the ones they took over from
/// while those are still leaving.
#[derive(Debug, Clone, PartialEq)]
pub struct Roll<T> {
    now: T,
    was: Option<T>,
    since: u64,
    /// The words waiting to show, and since when.
    next: Option<(T, u64)>,
}

impl<T: Clone + PartialEq> Roll<T> {
    /// A line showing `words` since `now`.
    pub fn new(words: T, now: u64) -> Self {
        Self {
            now: words,
            was: None,
            since: now,
            next: None,
        }
    }

    /// Asks the line to show `words` at `now`; returns whether it has to be looked at again,
    /// because words are moving or wait their turn. `still` shows them at once. `linger` is how
    /// long the words there stay on after others are asked for: words that say less wait, in case
    /// ones that say more follow.
    pub fn show(&mut self, words: &T, linger: u64, now: u64, still: bool) -> bool {
        if still {
            if self.now != *words {
                self.since = now;
            }
            self.now = words.clone();
            self.was = None;
            self.next = None;
            return false;
        }
        let gone = now.saturating_sub(self.since);
        if Pace::ROLL.over(gone) {
            self.was = None;
        }
        if self.now == *words {
            self.next = None;
        } else {
            let asked = match &self.next {
                Some((next, asked)) if next == words => *asked,
                _ => now,
            };
            if gone < WORDS_STAY_MS || now.saturating_sub(asked) < linger {
                self.next = Some((words.clone(), asked));
                return true;
            }
            self.next = None;
            self.was = Some(std::mem::replace(&mut self.now, words.clone()));
            self.since = now;
        }
        self.was.is_some()
    }

    /// Asks the line to show `words` as [`Roll::show`] does, without waiting for the ones there
    /// to have stayed: for an end or a question the person should see now.
    pub fn show_now(&mut self, words: &T, now: u64, still: bool) -> bool {
        if self.now != *words {
            self.since = self.since.min(now.saturating_sub(WORDS_STAY_MS));
        }
        self.show(words, 0, now, still)
    }

    /// The words showing, the ones leaving if any, and how far along the change is at `now`.
    pub fn view(&self, now: u64) -> (&T, Option<&T>, f32) {
        match &self.was {
            Some(was) => (
                &self.now,
                Some(was),
                Pace::ROLL.at(now.saturating_sub(self.since)),
            ),
            None => (&self.now, None, 1.0),
        }
    }
}

/// How a session's motion is chosen in Settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Motion {
    /// The same as the computer's own setting.
    #[default]
    System,
    /// Everything moves.
    Full,
    /// What moves or fades changes at once instead.
    Reduced,
}

impl Motion {
    /// Every choice, in Settings' order.
    pub const ALL: [Motion; 3] = [Motion::System, Motion::Full, Motion::Reduced];

    /// Its name in Settings and in the settings file.
    pub fn label(self) -> &'static str {
        match self {
            Motion::System => "System",
            Motion::Full => "Full",
            Motion::Reduced => "Reduced",
        }
    }

    /// Whether motion is off, given whether the computer asks for less of it.
    pub fn still(self, computer_asks: bool) -> bool {
        match self {
            Motion::System => computer_asks,
            Motion::Full => false,
            Motion::Reduced => true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_curve_starts_at_nothing_and_ends_at_all() {
        for pace in [Pace::OPEN, Pace::ROLL] {
            assert_eq!(pace.at(0), 0.0);
            assert_eq!(pace.at(u64::from(pace.ms)), 1.0);
            let mut last = 0.0;
            for ms in 1..pace.ms {
                let at = pace.at(u64::from(ms));
                assert!(at >= last, "{ms} ms goes back");
                last = at;
            }
        }
    }

    #[test]
    fn a_curve_matches_the_one_css_draws() {
        let linear = Curve::new(0.25, 0.25, 0.75, 0.75);
        assert!((linear.at(0.3) - 0.3).abs() < 0.001);
        let ease = Curve::new(0.25, 0.1, 0.25, 1.0);
        assert!((ease.at(0.5) - 0.8024).abs() < 0.001);
    }

    #[test]
    fn a_pop_eases_in_without_bounce_and_settles() {
        let most = (0..=110).map(|ms| Pace::POP.at(ms)).fold(0.0_f32, f32::max);
        assert!((most - 1.0).abs() < 0.001, "{most}");
        assert!(Pace::POP.at(40) > 0.5 && Pace::POP.at(40) < 1.0);
        assert_eq!(Pace::POP.at(110), 1.0);
    }

    #[test]
    fn opening_is_fast_first_and_slow_last() {
        assert!(Pace::OPEN.at(30) > 0.6);
        assert!(Pace::OPEN.at(90) > 0.97);
    }

    #[test]
    fn a_glide_turned_around_halfway_starts_from_where_it_is() {
        let mut g = Glide::resting(0.0, Pace::OPEN);
        g.head_for(1.0, 1000);
        let half = g.at(1040);
        assert!(half > 0.0 && half < 1.0);
        g.head_for(0.0, 1040);
        assert!((g.at(1040) - half).abs() < 0.001);
        assert!(g.moving(1100));
        assert_eq!(g.at(1240), 0.0);
        assert!(!g.moving(1240));
    }

    #[test]
    fn a_glide_asked_again_for_the_same_place_keeps_its_time() {
        let mut g = Glide::resting(0.0, Pace::OPEN);
        g.head_for(1.0, 1000);
        g.head_for(1.0, 1150);
        assert!(!g.moving(1200));
    }

    #[test]
    fn a_finished_glide_is_there_at_once() {
        let mut g = Glide::resting(0.0, Pace::OPEN);
        g.head_for(1.0, 1000);
        g.finish();
        assert_eq!(g.at(1001), 1.0);
        assert!(!g.moving(1001));
    }

    #[test]
    fn buttons_wait_for_the_pointer_to_rest_and_leave_faster() {
        let mut b = Appearing::default();
        assert_eq!(b.at(true, false, 100, 1000, false), (0.0, true));
        assert_eq!(b.at(true, false, 100, 1099, false).0, 0.0);
        assert_eq!(b.at(true, false, 100, 1100, false), (0.0, true));
        let (shows, moving) = b.at(true, false, 100, 1145, false);
        assert!(shows > 0.0 && shows < 1.0 && moving);
        assert_eq!(b.at(true, false, 100, 1190, false), (1.0, false));
        b.at(false, false, 100, 1300, false);
        assert_eq!(b.at(false, false, 100, 1360, false), (0.0, false));
    }

    #[test]
    fn a_pointer_passing_over_shows_no_buttons() {
        let mut b = Appearing::default();
        b.at(true, false, 100, 1000, false);
        assert_eq!(b.at(false, false, 100, 1090, false), (0.0, false));
    }

    #[test]
    fn the_keyboard_and_reduced_motion_show_buttons_at_once() {
        let mut b = Appearing::default();
        assert_eq!(b.at(false, true, REST_MS, 1000, false), (1.0, false));
        let mut b = Appearing::default();
        assert_eq!(b.at(true, false, REST_MS, 1000, true), (1.0, false));
    }

    #[test]
    fn new_text_fades_in_once_by_its_age() {
        let mut ink = Ink::default();
        ink.grow(5, 1000);
        ink.grow(9, 1100);
        let fading = ink.fading(1200);
        assert_eq!(fading.len(), 2);
        assert_eq!((fading[0].0.clone(), fading[1].0.clone()), (0..5, 5..9));
        assert!(fading[0].1 > fading[1].1, "the older stretch is further along");
        ink.grow(9, 1450);
        assert_eq!(ink.fading(1450).len(), 1);
        ink.grow(9, 1500);
        assert!(ink.fading(1500).is_empty(), "no text comes in, and all of it is there");
    }

    #[test]
    fn text_that_gets_shorter_never_fades_again() {
        let mut ink = Ink::default();
        ink.grow(9, 1000);
        ink.grow(9, 1400);
        ink.grow(4, 1500);
        assert!(ink.fading(1500).is_empty());
        ink.grow(6, 1600);
        assert_eq!(ink.fading(1600), vec![(4..6, 0.0)]);
    }

    #[test]
    fn words_roll_once_and_rest() {
        let mut r = Roll::new("one", 0);
        assert!(!r.show(&"one", 0, 1000, false));
        assert!(r.show(&"two", 0, 1000, false));
        let (now, was, at) = r.view(1100);
        assert_eq!((*now, was.copied()), ("two", Some("one")));
        assert!(at > 0.5 && at < 1.0);
        assert!(!r.show(&"two", 0, 1200, false));
        assert_eq!(r.view(1200), (&"two", None, 1.0));
    }

    #[test]
    fn words_that_come_too_soon_wait_and_only_the_newest_shows() {
        let mut r = Roll::new("one", 0);
        r.show(&"two", 0, 1000, false);
        assert!(r.show(&"three", 0, 1250, false), "looked at again later");
        assert_eq!(r.view(1250).0, &"two");
        assert!(r.show(&"four", 0, 1500, false));
        assert_eq!(r.view(1500).0, &"four");
    }

    #[test]
    fn words_that_say_less_wait_for_ones_that_say_more() {
        let mut r = Roll::new("Working: Read a", 0);
        assert!(r.show(&"Working", 1000, 2000, false));
        assert!(!r.show(&"Working: Read a", 0, 2400, false));
        assert!(r.show(&"Working", 1000, 3000, false));
        r.show(&"Working: Run b", 0, 3400, false);
        assert_eq!(r.view(3400).0, &"Working: Run b", "never went back to the bare word");
        r.show(&"Working", 1000, 5000, false);
        r.show(&"Working", 1000, 6000, false);
        assert_eq!(r.view(6000).0, &"Working");
    }

    #[test]
    fn an_end_or_a_question_does_not_wait() {
        let mut r = Roll::new("Working", 1000);
        r.show_now(&"Needs you", 1010, false);
        assert_eq!(r.view(1010).0, &"Needs you");
    }

    #[test]
    fn a_line_never_changes_more_than_twice_a_second() {
        let mut r = Roll::new(0, 0);
        let (mut changes, mut last) = (0, 0);
        for ms in (1000..2000).step_by(8) {
            r.show(&(ms as i32), 0, ms, false);
            if *r.view(ms).0 != last {
                last = *r.view(ms).0;
                changes += 1;
            }
        }
        assert_eq!(changes, 2);
    }

    #[test]
    fn with_motion_reduced_words_change_at_once() {
        let mut r = Roll::new("one", 0);
        assert!(!r.show(&"two", 0, 10, true));
        assert_eq!(r.view(10), (&"two", None, 1.0));
    }

    #[test]
    fn system_motion_does_what_the_computer_asks() {
        assert!(Motion::System.still(true));
        assert!(!Motion::System.still(false));
        assert!(!Motion::Full.still(true));
        assert!(Motion::Reduced.still(false));
    }
}
