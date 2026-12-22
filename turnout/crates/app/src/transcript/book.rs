//! Where the parts of a chat are, with only the ones in view laid out.
//!
//! A turn is shown as parts, one under the other: its head (what was asked, who answers, the
//! steps), its answer a few blocks at a time, and its foot. The heights of the parts that were
//! laid out are kept. A turn that never came near the screen has only a guess. What stays put is
//! one part in view and where it is; how far the chat is scrolled is worked out from it. So when
//! a part above turns out taller or shorter than its guess, nothing on screen moves.
//!
//! Pure: how a part is laid out is asked of [`Parts`].

use std::collections::HashMap;

/// A part of a turn, by the turn's number and its place in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct Key {
    pub turn: usize,
    pub part: usize,
}

impl Key {
    /// What follows the turns: a notice, the room under the text.
    pub(crate) const AFTER: Key = Key {
        turn: usize::MAX,
        part: 0,
    };
}

/// What the book asks of the chat it is kept for.
pub(crate) trait Parts {
    /// How many parts turn `turn` has now, at least one.
    fn count(&mut self, turn: usize) -> usize;
    /// About how tall turn `turn` is, without laying it out.
    fn guess(&mut self, turn: usize) -> f64;
    /// Lays the part out and says how tall it is.
    fn measure(&mut self, key: Key) -> f64;
    /// Whether turn `turn` is over, so its parts stay as they are.
    fn rests(&mut self, turn: usize) -> bool;
}

/// How tall something is, as last laid out or as guessed.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Tall {
    px: f64,
    sure: bool,
}

/// A turn's parts, none until the turn is near the screen, and how tall they are together.
#[derive(Debug, Clone, Default)]
struct Turn {
    parts: Vec<Tall>,
    px: f64,
}

/// How many turns are added up together, so that finding a place in a long chat goes over a
/// few sums and not over every turn.
const BUNCH: usize = 64;

/// Where the view goes when the chat is next laid out.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Want {
    /// It stays on what it shows, moved by what was scrolled since.
    Stay,
    /// The end of the chat, `f64` pixels under the view's lower edge.
    End(f64),
    Start,
    /// A part, its top this far over the view's top edge.
    Part(Key, f64),
}

/// What stays put: a part and where its top is, in pixels under the view's top edge.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Place {
    key: Key,
    y: f64,
    /// Heights are off (another width, another text size): this share of the part is over the
    /// edge, whatever its height is now.
    share: Option<f64>,
}

/// A chat's heights, and what of it is in view.
#[derive(Debug)]
pub(crate) struct Book {
    /// The number of the first turn.
    first: usize,
    turns: Vec<Turn>,
    /// The heights of each [`BUNCH`] turns together.
    bunches: Vec<f64>,
    after: Tall,
    want: Want,
    place: Option<Place>,
    /// Scrolled since the last layout, in pixels; more is further up.
    by: f64,
    /// Hold what starts in view, not what runs over its top edge: something else than the
    /// person's own press may have changed that part's height.
    steady: bool,
    /// The view's height.
    view: f64,
    /// The last part laid out in view, and where it ends.
    below: Option<(Key, f64)>,
    /// How far the chat is scrolled (0 at the top, less further down) and how far it can be.
    offset: f64,
    most: f64,
    /// How much `offset` changed, since last asked, only because heights over the view did.
    corrected: f64,
    /// The parts laid out in this pass.
    now: HashMap<Key, f64>,
}

impl Default for Book {
    fn default() -> Self {
        Self {
            first: 0,
            turns: Vec::new(),
            bunches: Vec::new(),
            after: Tall {
                px: 0.0,
                sure: false,
            },
            want: Want::End(0.0),
            place: None,
            by: 0.0,
            steady: false,
            view: 0.0,
            below: None,
            offset: 0.0,
            most: 0.0,
            corrected: 0.0,
            now: HashMap::new(),
        }
    }
}

impl Book {
    /// How far the chat is scrolled, counting what was scrolled since it was laid out: 0 at the
    /// top, less further down. Over parts never laid out this is a guess.
    pub(crate) fn offset(&self) -> f64 {
        let from = match self.want {
            Want::End(below) => below - self.most,
            Want::Start => 0.0,
            Want::Stay | Want::Part(..) => self.offset,
        };
        (from + self.by).clamp(-self.most, 0.0)
    }

    /// How far it can scroll, as far as is known.
    pub(crate) fn most(&self) -> f64 {
        self.most
    }

    pub(crate) fn view(&self) -> f64 {
        self.view
    }

    pub(crate) fn laid_out(&self) -> bool {
        self.place.is_some()
    }

    /// Whether [`Self::offset`] says where the view is: not while it is yet to go to a place
    /// that is only found by laying the chat out.
    pub(crate) fn knows_place(&self) -> bool {
        self.laid_out() && !matches!(self.want, Want::Start | Want::Part(..))
    }

    /// Scrolls by `px`, up when it is more than nothing. False when there is nowhere to go.
    pub(crate) fn scroll(&mut self, px: f64) -> bool {
        let stays = self.want == Want::Stay;
        let at_top = stays
            && self.by >= 0.0
            && self.place.is_some_and(|p| p.y >= 0.0 && p.key == self.first_key());
        let at_end = stays && self.by <= 0.0 && self.offset <= -self.most;
        if px == 0.0 || (px > 0.0 && at_top) || (px < 0.0 && at_end) {
            return false;
        }
        self.by += px;
        true
    }

    /// Shows the end, with `below` pixels of it still under the view.
    pub(crate) fn show_end(&mut self, below: f64) {
        self.go(Want::End(below));
    }

    pub(crate) fn show_start(&mut self) {
        self.go(Want::Start);
    }

    /// Shows `key` with its top `above` pixels over the view's top edge.
    pub(crate) fn show_part(&mut self, key: Key, above: f64) {
        self.go(Want::Part(key, above));
    }

    fn go(&mut self, want: Want) {
        self.want = want;
        self.by = 0.0;
    }

    /// The part at the top of the view, and how far its top is over the view's top edge.
    pub(crate) fn at_top(&self) -> Option<(Key, f64)> {
        self.place.map(|p| (p.key, -p.y))
    }

    /// Every height is off: the width or the text size changed. They stay as guesses.
    pub(crate) fn doubt_all(&mut self) {
        for turn in &mut self.turns {
            for part in &mut turn.parts {
                part.sure = false;
            }
        }
        self.after.sure = false;
        if let Some(place) = self.place {
            let px = self.tall(place.key).px;
            let share = (-place.y / px.max(1.0)).clamp(0.0, 1.0);
            self.place = Some(Place {
                share: Some(share),
                ..place
            });
        }
    }

    /// The parts of turn `turn` and those after it may be others now.
    pub(crate) fn doubt_from(&mut self, turn: usize) {
        for at in turn.saturating_sub(self.first)..self.turns.len() {
            for part in &mut self.turns[at].parts {
                part.sure = false;
            }
        }
    }

    /// Something read in (a picture, a file) can change heights: they are looked at again, with
    /// what starts in view held where it is.
    pub(crate) fn look_again(&mut self) {
        self.doubt_from(self.first);
        self.steady = true;
    }

    /// How much [`Self::offset`] changed only because heights over the view did, since the last
    /// call: whoever kept an offset adds this to it.
    pub(crate) fn take_corrected(&mut self) -> f64 {
        std::mem::take(&mut self.corrected)
    }

    /// Keeps the book for turns `first` up to but not including `next`: older ones that came in
    /// go over the ones held, new ones under them.
    pub(crate) fn fit(&mut self, first: usize, next: usize, parts: &mut impl Parts) {
        let end = self.first + self.turns.len();
        if self.turns.is_empty() || first > self.first || next < end || first >= end {
            // Another set of turns.
            let kept = first == self.first && next == end;
            if !kept {
                let shown = std::mem::take(self);
                self.first = first;
                self.want = match shown.want {
                    Want::Stay => Want::End(0.0),
                    want => want,
                };
                self.view = shown.view;
                self.turns = guesses(first..next, parts);
                self.add_up();
            }
            return;
        }
        if first < self.first {
            let mut turns = guesses(first..self.first, parts);
            self.corrected -= turns.iter().map(|t| t.px).sum::<f64>();
            turns.append(&mut self.turns);
            self.turns = turns;
            self.first = first;
        } else if next == end {
            return;
        }
        if next > end {
            // The last turn until now isn't any more, which its end can show.
            self.doubt_from(end - 1);
        }
        self.turns.extend(guesses(end..next, parts));
        self.add_up();
    }

    fn add_up(&mut self) {
        let sum = |turns: &[Turn]| turns.iter().map(|t| t.px).sum();
        self.bunches = self.turns.chunks(BUNCH).map(sum).collect();
    }

    fn sum_turn(&mut self, at: usize) {
        self.turns[at].px = self.turns[at].parts.iter().map(|p| p.px).sum();
        let bunch = at / BUNCH;
        let from = bunch * BUNCH;
        let to = (from + BUNCH).min(self.turns.len());
        self.bunches[bunch] = self.turns[from..to].iter().map(|t| t.px).sum();
    }

    fn first_key(&self) -> Key {
        if self.turns.is_empty() {
            return Key::AFTER;
        }
        Key {
            turn: self.first,
            part: 0,
        }
    }

    /// Finds out how many parts turn `turn` has now. The first ones keep their heights.
    fn open(&mut self, turn: usize, parts: &mut impl Parts) {
        let at = turn - self.first;
        let count = parts.count(turn).max(1);
        let had = self.turns[at].parts.len();
        if had == count {
            return;
        }
        let turn = &mut self.turns[at];
        // A turn not opened before is as tall as its guess, shared out.
        let px = if had == 0 { turn.px / count as f64 } else { 0.0 };
        // The last part is the foot, whatever came before it.
        let foot = turn.parts.pop();
        turn.parts.resize(count, Tall { px, sure: false });
        if let (Some(foot), Some(last)) = (foot, turn.parts.last_mut()) {
            *last = Tall {
                sure: false,
                ..foot
            };
        }
        self.sum_turn(at);
    }

    fn holds(&self, key: Key) -> bool {
        let here = self.first..self.first + self.turns.len();
        key == Key::AFTER || here.contains(&key.turn)
    }

    /// `key` with its turn opened. A part that is gone (the turn has fewer now) leaves its place
    /// to the last one.
    fn opened(&mut self, key: Key, parts: &mut impl Parts) -> Key {
        if key == Key::AFTER {
            return key;
        }
        self.open(key.turn, parts);
        let last = self.turns[key.turn - self.first].parts.len() - 1;
        Key {
            part: key.part.min(last),
            ..key
        }
    }

    fn tall(&self, key: Key) -> Tall {
        if key == Key::AFTER {
            return self.after;
        }
        let turn = key.turn.checked_sub(self.first).and_then(|at| self.turns.get(at));
        turn.and_then(|t| t.parts.get(key.part))
            .copied()
            .unwrap_or(Tall {
                px: 0.0,
                sure: false,
            })
    }

    /// Lays `key` out, once in a pass, and keeps its height.
    fn measure(&mut self, key: Key, parts: &mut impl Parts) -> f64 {
        if let Some(px) = self.now.get(&key) {
            return *px;
        }
        let px = parts.measure(key);
        self.now.insert(key, px);
        let tall = Tall { px, sure: true };
        if key == Key::AFTER {
            self.after = tall;
        } else {
            let at = key.turn - self.first;
            if self.turns[at].parts[key.part] != tall {
                self.turns[at].parts[key.part] = tall;
                self.sum_turn(at);
            }
        }
        px
    }

    fn next(&mut self, key: Key, parts: &mut impl Parts) -> Option<Key> {
        if key == Key::AFTER {
            return None;
        }
        let at = key.turn - self.first;
        if key.part + 1 < self.turns[at].parts.len() {
            return Some(Key {
                part: key.part + 1,
                ..key
            });
        }
        if at + 1 == self.turns.len() {
            return Some(Key::AFTER);
        }
        self.open(key.turn + 1, parts);
        Some(Key {
            turn: key.turn + 1,
            part: 0,
        })
    }

    fn prev(&mut self, key: Key, parts: &mut impl Parts) -> Option<Key> {
        if key != Key::AFTER && key.part > 0 {
            return Some(Key {
                part: key.part - 1,
                ..key
            });
        }
        let turn = if key == Key::AFTER {
            (self.first + self.turns.len()).checked_sub(1)?
        } else {
            key.turn.checked_sub(1)?
        };
        if turn < self.first || self.turns.is_empty() {
            return None;
        }
        self.open(turn, parts);
        Some(Key {
            turn,
            part: self.turns[turn - self.first].parts.len() - 1,
        })
    }

    /// The heights of the parts of its turn before `key`.
    fn parts_over(&self, key: Key) -> f64 {
        let turn = key.turn.checked_sub(self.first).and_then(|at| self.turns.get(at));
        turn.map_or(0.0, |t| t.parts.iter().take(key.part).map(|p| p.px).sum())
    }

    /// The heights of everything over `key`.
    fn over(&self, key: Key) -> f64 {
        if key == Key::AFTER {
            return self.bunches.iter().sum();
        }
        let at = key.turn.saturating_sub(self.first).min(self.turns.len());
        let bunch = at / BUNCH;
        let bunches: f64 = self.bunches.iter().take(bunch).sum();
        let turns: f64 = self.turns[bunch * BUNCH..at].iter().map(|t| t.px).sum();
        bunches + turns + self.parts_over(key)
    }

    /// The part that is `down` pixels under the start of the chat, and where its top then is.
    fn find(&mut self, down: f64, parts: &mut impl Parts) -> Place {
        let mut left = down.max(0.0);
        let mut at = 0;
        for px in &self.bunches {
            if left < *px {
                break;
            }
            left -= px;
            at += BUNCH;
        }
        while at < self.turns.len() && left >= self.turns[at].px {
            left -= self.turns[at].px;
            at += 1;
        }
        if at >= self.turns.len() {
            return Place {
                key: Key::AFTER,
                y: -left,
                share: None,
            };
        }
        let turn = self.first + at;
        self.open(turn, parts);
        Place {
            key: Key { turn, part: 0 },
            y: -left,
            share: None,
        }
    }

    /// Lays out what is in a view `view` pixels tall, and `beyond` pixels more on each side.
    /// Gives each part laid out and where its top is, in pixels under the view's top edge, top
    /// to bottom.
    pub(crate) fn settle(
        &mut self,
        view: f64,
        beyond: f64,
        parts: &mut impl Parts,
    ) -> Vec<(Key, f64)> {
        self.now.clear();
        self.view = view;
        let held = self.place.map(|p| (p.key, self.over(p.key)));
        let by = std::mem::take(&mut self.by);
        let steady = std::mem::take(&mut self.steady);
        let (mut key, mut y) = self.starting_place(view, by, steady, parts);

        // Up to the part that runs over the view's top edge, by the heights of the ones in
        // between as they are now,
        while y > 0.0 {
            match self.prev(key, parts) {
                Some(over) => {
                    y -= self.measure(over, parts);
                    key = over;
                }
                // or as far as the chat's start, which is no lower than that edge.
                None => y = 0.0,
            }
        }
        // Past the ones that ended over that edge.
        loop {
            let tall = self.tall(key);
            let px = if tall.sure { tall.px } else { self.measure(key, parts) };
            if y + px > 0.0 {
                break;
            }
            let Some(under) = self.next(key, parts) else {
                break;
            };
            y += px;
            key = under;
        }
        // Down to the view's lower edge.
        let mut shown = Vec::new();
        let mut end = y;
        let mut next = Some(key);
        while let Some(key) = next {
            shown.push((key, end));
            end += self.measure(key, parts);
            next = if end < view + beyond {
                self.next(key, parts)
            } else {
                None
            };
        }
        // The chat ends higher than that: it comes down to it, as far as there is chat above.
        if end < view && shown.last().is_some_and(|(k, _)| *k == Key::AFTER) {
            let down = view - end;
            for (_, y) in &mut shown {
                *y += down;
            }
        }
        // More over it, for a chat that came down or for `beyond`.
        while let Some(&(top, y)) = shown.first() {
            if y <= -beyond {
                break;
            }
            let Some(over) = self.prev(top, parts) else {
                if y > 0.0 {
                    for (_, at) in &mut shown {
                        *at -= y;
                    }
                }
                break;
            };
            let px = self.measure(over, parts);
            shown.insert(0, (over, y - px));
        }

        let in_view = |(key, y): &&(Key, f64)| y + self.now.get(key).unwrap_or(&0.0) > 0.0;
        self.place = shown.iter().find(in_view).or(shown.last()).map(|&(key, y)| Place {
            key,
            y,
            share: None,
        });
        self.below = shown
            .last()
            .map(|&(key, y)| (key, y + self.now.get(&key).unwrap_or(&0.0)));
        self.want = Want::Stay;
        self.note(held);
        shown
    }

    /// The part the layout starts from and where its top is.
    fn starting_place(
        &mut self,
        view: f64,
        by: f64,
        steady: bool,
        parts: &mut impl Parts,
    ) -> (Key, f64) {
        match (self.want, self.place) {
            (Want::End(below), _) => {
                (Key::AFTER, view + below + by - self.measure(Key::AFTER, parts))
            }
            (Want::Start | Want::Part(..), _) if self.turns.is_empty() => (Key::AFTER, by),
            (Want::Stay, None) => (Key::AFTER, view - self.measure(Key::AFTER, parts)),
            (Want::Part(key, above), _) if self.holds(key) => (self.opened(key, parts), by - above),
            (Want::Start | Want::Part(..), _) => {
                self.open(self.first, parts);
                (self.first_key(), by)
            }
            (Want::Stay, Some(place)) => {
                if by.abs() > view * 4.0 {
                    // Far away: what is there is found by the guesses.
                    let place = self.find(-(self.offset + by), parts);
                    return (place.key, place.y);
                }
                let key = self.opened(place.key, parts);
                let y = match place.share {
                    Some(share) => -share * self.measure(key, parts),
                    None => place.y,
                };
                if steady && y < 0.0 {
                    // Where the next part starts now is where it stays.
                    let was = y + self.tall(key).px;
                    if was < view {
                        if let Some(next) = self.next(key, parts) {
                            return (next, was + by);
                        }
                    }
                }
                (key, y + by)
            }
        }
    }

    /// Works out the scroll from what stays put. `held` is the part that did before, and what
    /// was over it then.
    fn note(&mut self, held: Option<(Key, f64)>) {
        if let Some((key, was)) = held {
            self.corrected += was - self.over(key);
        }
        let Some(place) = self.place else { return };
        let total = self.over(Key::AFTER) + self.after.px;
        self.most = (total - self.view).max(0.0);
        self.offset = (place.y - self.over(place.key)).clamp(-self.most, 0.0);
    }

    /// Lays out what is just under the view, up to `reach` pixels on, when it may have changed
    /// since: a turn that runs grows there out of sight, and how far it does is how far the end
    /// is. With `all`, what never was laid out too, so that the way to the end is known.
    pub(crate) fn tail(&mut self, reach: f64, all: bool, parts: &mut impl Parts) {
        let Some((mut key, end)) = self.below else {
            return;
        };
        let mut far = end - self.view;
        while far <= reach {
            let Some(next) = self.next(key, parts) else {
                break;
            };
            let tall = self.tall(next);
            let changes = next == Key::AFTER || !parts.rests(next.turn);
            far += if changes || (all && !tall.sure) {
                self.measure(next, parts)
            } else {
                tall.px
            };
            key = next;
        }
        self.note(None);
    }

    /// Lays out parts within `reach` pixels of the view that never were, the nearest first, so
    /// they are ready before they scroll into it. Before each it asks `go_on`. Whether some are
    /// left.
    pub(crate) fn ahead(
        &mut self,
        reach: f64,
        parts: &mut impl Parts,
        mut go_on: impl FnMut() -> bool,
    ) -> bool {
        let held = self.place.map(|p| (p.key, self.over(p.key)));
        let left = loop {
            let Some(key) = self.nearest_unsure(reach, parts) else {
                break false;
            };
            if !go_on() {
                break true;
            }
            self.measure(key, parts);
        };
        self.note(held);
        left
    }

    fn nearest_unsure(&mut self, reach: f64, parts: &mut impl Parts) -> Option<Key> {
        let (top, below) = (self.place?, self.below?);
        let mut up = Some((top.key, -top.y));
        let mut down = Some((below.0, below.1 - self.view));
        loop {
            // The nearer side first; further up is likelier to be read next than further down.
            let upward = match (up, down) {
                (None, None) => return None,
                (Some(up), Some(down)) => up.1 <= down.1,
                (up, _) => up.is_some(),
            };
            let (key, far) = if upward { up? } else { down? };
            let next = if far > reach {
                None
            } else if upward {
                self.prev(key, parts)
            } else {
                self.next(key, parts)
            };
            let step = next.map(|key| (key, far + self.tall(key).px));
            if upward {
                up = step;
            } else {
                down = step;
            }
            if let Some(key) = next {
                if !self.tall(key).sure && (key == Key::AFTER || parts.rests(key.turn)) {
                    return Some(key);
                }
            }
        }
    }

    /// The turns within `reach` pixels of the view, by number: the first and the last.
    pub(crate) fn near(&self, reach: f64) -> Option<(usize, usize)> {
        let last = (self.first + self.turns.len()).checked_sub(1)?;
        if self.turns.is_empty() {
            return None;
        }
        let turn = |key: Key| key.turn.min(last);
        let (mut top, mut bottom) = (turn(self.place?.key), turn(self.below?.0));
        let mut far = 0.0;
        while top > self.first && far < reach {
            top -= 1;
            far += self.turns[top - self.first].px;
        }
        far = 0.0;
        while bottom < last && far < reach {
            bottom += 1;
            far += self.turns[bottom - self.first].px;
        }
        Some((top, bottom))
    }
}

fn guesses(turns: std::ops::Range<usize>, parts: &mut impl Parts) -> Vec<Turn> {
    turns
        .map(|turn| Turn {
            parts: Vec::new(),
            px: parts.guess(turn).max(1.0),
        })
        .collect()
}

#[cfg(test)]
mod tests;
