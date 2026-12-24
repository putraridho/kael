//! Messages sent before, walked with Up and Down as in a shell: Up from the text being written
//! keeps it aside as the draft and shows the newest message sent, Up again the one before;
//! Down walks back and, past the newest, brings the draft back as it was. A message changed on
//! the way keeps the change until something is sent. Pure: the view says what is on screen.

use std::collections::HashMap;

/// The messages sent and where a walk through them is.
#[derive(Clone, Debug, Default)]
pub struct Recall {
    /// Messages sent, oldest first.
    sent: Vec<String>,
    /// Which of `sent` is on screen, while walking.
    at: Option<usize>,
    /// What was being written when the walk began.
    draft: String,
    /// Messages changed during the walk, by their place in `sent`.
    edited: HashMap<usize, String>,
}

impl Recall {
    /// Notes a message that was sent, and ends any walk: the draft it came from went with it.
    pub fn remember(&mut self, text: &str) {
        let text = text.trim();
        if !text.is_empty() && self.sent.last().map(String::as_str) != Some(text) {
            self.sent.push(text.to_owned());
        }
        self.end();
        self.draft.clear();
    }

    /// Whether a sent message is on screen.
    pub fn walking(&self) -> bool {
        self.at.is_some()
    }

    /// Whether `now` is a message as it was sent, brought back by a walk.
    pub fn shows_sent(&self, now: &str) -> bool {
        self.at.and_then(|i| self.sent.get(i)).is_some_and(|sent| sent == now)
    }

    /// Ends the walk where it is (the text was replaced from outside, or taken), keeping no
    /// changes.
    pub fn end(&mut self) {
        self.at = None;
        self.edited.clear();
    }

    /// Up, with `now` on screen: the older message to show instead. `None` with nothing
    /// sent, or at the oldest.
    pub fn back(&mut self, now: &str) -> Option<String> {
        let to = match self.at {
            None if self.sent.is_empty() => return None,
            None => {
                self.draft = now.to_owned();
                self.sent.len() - 1
            }
            Some(0) => return None,
            Some(i) => {
                self.keep(i, now);
                i - 1
            }
        };
        self.at = Some(to);
        Some(self.shown(to))
    }

    /// Down, with `now` on screen: the newer message, or past the newest the draft. `None`
    /// when not walking.
    pub fn forward(&mut self, now: &str) -> Option<String> {
        let i = self.at?;
        self.keep(i, now);
        if i + 1 < self.sent.len() {
            self.at = Some(i + 1);
            Some(self.shown(i + 1))
        } else {
            self.at = None;
            Some(std::mem::take(&mut self.draft))
        }
    }

    /// Keeps `now` as message `i`'s changed text, or forgets a change undone.
    fn keep(&mut self, i: usize, now: &str) {
        if self.sent.get(i).is_some_and(|s| s != now) {
            self.edited.insert(i, now.to_owned());
        } else {
            self.edited.remove(&i);
        }
    }

    /// Message `i` as it is shown: changed, or as sent.
    fn shown(&self, i: usize) -> String {
        self.edited
            .get(&i)
            .or_else(|| self.sent.get(i))
            .cloned()
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sent(messages: &[&str]) -> Recall {
        let mut r = Recall::default();
        for m in messages {
            r.remember(m);
        }
        r
    }

    #[test]
    fn up_keeps_the_draft_and_down_past_the_newest_brings_it_back() {
        let mut r = sent(&["first", "second"]);
        assert_eq!(r.back("my draft").as_deref(), Some("second"));
        assert_eq!(r.back("second").as_deref(), Some("first"));
        assert_eq!((r.shows_sent("first"), r.shows_sent("first one")), (true, false));
        assert_eq!(r.back("first"), None);
        assert_eq!(r.forward("first").as_deref(), Some("second"));
        assert_eq!(r.forward("second").as_deref(), Some("my draft"));
        assert!(!r.walking());
        assert_eq!(r.forward("my draft"), None);
    }

    #[test]
    fn a_message_changed_on_the_walk_keeps_its_change_and_the_draft_survives() {
        let mut r = sent(&["fix the crash"]);
        assert_eq!(r.back("unsent words").as_deref(), Some("fix the crash"));
        assert_eq!(
            r.forward("fix the crash EDITED").as_deref(),
            Some("unsent words")
        );
        assert_eq!(
            r.back("unsent words").as_deref(),
            Some("fix the crash EDITED")
        );
        assert_eq!(r.forward("fix the crash").as_deref(), Some("unsent words"));
        assert_eq!(r.back("").as_deref(), Some("fix the crash"));
    }

    #[test]
    fn sending_ends_the_walk_and_forgets_changes() {
        let mut r = sent(&["one"]);
        r.back("draft");
        r.remember("one again");
        assert!(!r.walking());
        assert_eq!(r.back("").as_deref(), Some("one again"));
        assert_eq!(r.back("one again").as_deref(), Some("one"));
    }

    #[test]
    fn nothing_sent_means_nothing_to_walk() {
        let mut r = Recall::default();
        assert_eq!(r.back("draft"), None);
        assert_eq!(r.forward("draft"), None);
    }

    #[test]
    fn repeats_and_blanks_are_not_kept_twice() {
        let mut r = sent(&["same", "same", "  ", "same "]);
        assert_eq!(r.back("").as_deref(), Some("same"));
        assert_eq!(r.back("same"), None);
    }
}
