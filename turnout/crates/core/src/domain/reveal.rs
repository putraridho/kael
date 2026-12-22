//! An answer coming in shown word by word: a burst from the model eases in over about half a
//! second instead of landing at once, a steady stream reads at its own pace, and a word shows
//! only once all of it is there, so it never starts on one line and jumps to the next.

/// The slowest an answer catches up with what has come in, in characters per 60th of a second.
const SLOWEST: f32 = 2.0;

/// The share of what is waiting that shows each 60th of a second when more is waiting.
const SHARE: f32 = 1.0 / 8.0;

/// A run of letters with no space longer than this shows in pieces.
const LONG_WORD: usize = 24;

/// How much of a turn's answer shows.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Reveal {
    /// Which turn of the session.
    pub turn: usize,
    /// How many bytes of its answer show.
    pub shown: usize,
    /// The characters the time gone by allows and no whole word has used yet.
    due: f32,
}

impl Reveal {
    /// `shown` bytes of turn `turn`'s answer show.
    pub fn new(turn: usize, shown: usize) -> Self {
        Self {
            turn,
            shown,
            due: 0.0,
        }
    }

    /// Shows more of `text` once `frames` 60ths of a second have gone by. While the turn still
    /// runs (`ended` is false) a last word that may be unfinished waits. Returns whether more is
    /// ready to show on the next frame.
    pub fn step(&mut self, text: &str, frames: f32, ended: bool) -> bool {
        self.shown = self.shown.min(text.len());
        while !text.is_char_boundary(self.shown) {
            self.shown -= 1;
        }
        let waiting = text[self.shown..].chars().count() as f32;
        self.due += frames * (waiting * SHARE).max(SLOWEST);
        while let Some((bytes, chars)) = word(&text[self.shown..], ended) {
            // At least a character's worth must be due; a long word then borrows from the next.
            if self.due <= 0.0 {
                return true;
            }
            self.due -= chars as f32;
            self.shown += bytes;
        }
        self.due = self.due.min(0.0);
        false
    }
}

/// The first word of `text` with the space after it, in bytes and in characters; nothing when
/// the word may go on (`ended` is false and no space follows it yet).
fn word(text: &str, ended: bool) -> Option<(usize, usize)> {
    let (mut letters, mut chars, mut spaced) = (0, 0, false);
    for (at, c) in text.char_indices() {
        if c.is_whitespace() {
            spaced = true;
        } else if spaced && letters > 0 || letters >= LONG_WORD {
            return Some((at, chars));
        } else {
            letters += 1;
            // Scripts written without spaces show a character at a time.
            if c >= '\u{2e80}' {
                return Some((at + c.len_utf8(), chars + 1));
            }
        }
        chars += 1;
    }
    (!text.is_empty() && (ended || spaced && letters > 0)).then_some((text.len(), chars))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown_after(text: &str, frames: usize, each: f32) -> usize {
        let mut r = Reveal::new(0, 0);
        for _ in 0..frames {
            r.step(text, each, false);
        }
        r.shown
    }

    #[test]
    fn a_burst_eases_in_and_catches_up() {
        let text = "seven x ".repeat(100);
        let mut r = Reveal::new(0, 0);
        let mut frames = 1;
        while r.step(&text, 1.0, false) {
            frames += 1;
        }
        assert_eq!(r.shown, text.len());
        assert!((20..=60).contains(&frames), "{frames} frames");
    }

    #[test]
    fn only_whole_words_show() {
        let text = "One small change in the parser";
        for frames in 1..40 {
            let at = shown_after(text, frames, 1.0);
            assert!(at == 0 || text[..at].ends_with(' '), "{:?}", &text[..at]);
        }
        assert_eq!(shown_after(text, 100, 1.0), "One small change in the ".len());
        let mut r = Reveal::new(0, "One small change in the ".len());
        assert!(!r.step(text, 1.0, true), "nothing left once it ended");
        assert_eq!(r.shown, text.len());
    }

    #[test]
    fn it_takes_as_long_at_120_frames_a_second() {
        let text = "a few more words come in here ".repeat(20);
        let (slow, fast) = (shown_after(&text, 10, 1.0), shown_after(&text, 20, 0.5));
        assert!(slow.abs_diff(fast) <= 30, "{slow} and {fast}");
    }

    #[test]
    fn text_without_spaces_and_long_runs_still_show() {
        assert_eq!(word("日本語", false), Some((3, 1)));
        assert_eq!(word(&"x".repeat(40), false), Some((24, 24)));
        assert_eq!(word("half", false), None);
        assert_eq!(word("half", true), Some((4, 4)));
        assert_eq!(word("héllo  wörld", false), Some((8, 7)));
        assert_eq!(word("", true), None);
    }

    #[test]
    fn an_answer_cut_short_shows_what_is_left() {
        let mut r = Reveal::new(0, 9);
        assert!(!r.step("héé", 1.0, true));
        assert_eq!(r.shown, "héé".len());
    }
}
