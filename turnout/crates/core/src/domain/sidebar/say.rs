//! The panel's own short lines: what an archive did, what a delete would do, and why either can't
//! be done.

use super::chat::ChatLine;
use crate::domain::elsewhere::Place;

/// Why a chat whose turn runs can't be archived or deleted.
pub const STOP_FIRST: &str = "Stop the turn first";

/// Why something can't be done yet to `chat`, which has nothing saved: `what` is "select".
pub fn not_yet(what: &str, chat: &ChatLine) -> String {
    let when = if chat.busy() { "the turn ends" } else { "it is saved" };
    format!("You can {what} it once {when}")
}

/// Why `chat`, which has nothing saved, can't be deleted.
pub fn nothing_to_delete(chat: &ChatLine) -> &'static str {
    if chat.busy() {
        STOP_FIRST
    } else {
        "It isn\u{2019}t saved yet. Discard it from its menu"
    }
}

fn chats(n: usize) -> String {
    if n == 1 {
        "1 chat".to_owned()
    } else {
        format!("{n} chats")
    }
}

/// The chats an archive or a delete was asked for, sorted by whether it can be done.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Asked {
    /// The keys of the ones it can be done to.
    pub ready: Vec<String>,
    /// How many have a turn running, and are left alone.
    pub running: usize,
    /// Which other programs run those of them that don't run in this window.
    pub runs_in: Vec<Place>,
    /// Where the ready ones that another program has open are.
    pub elsewhere: Vec<Place>,
    /// The title, when it was asked for one chat.
    pub title: Option<String>,
}

impl Asked {
    /// Sorts `chats`, of which the ones `busy` holds for have a turn running.
    pub fn of(chats: &[&ChatLine], busy: impl Fn(&ChatLine) -> bool) -> Self {
        let (running, ready): (Vec<&ChatLine>, Vec<&ChatLine>) = chats
            .iter()
            .copied()
            .filter(|c| c.key.is_some())
            .partition(|c| c.busy() || busy(c));
        Self {
            elsewhere: ready.iter().filter_map(|c| c.also_open).collect(),
            ready: ready.iter().filter_map(|c| c.key.clone()).collect(),
            running: running.len(),
            runs_in: running.iter().filter_map(|c| c.runs_in).collect(),
            title: match chats {
                [one] => Some(one.title.clone()),
                _ => None,
            },
        }
    }

    /// Why none of it can be done, when none can.
    pub fn refusal(&self) -> Option<String> {
        (self.ready.is_empty() && self.running > 0).then(|| match self.runs_in.as_slice() {
            [place] if self.running == 1 => {
                format!("This chat is running {}. Stop it there first.", place.phrase())
            }
            _ if self.running == 1 => STOP_FIRST.to_owned(),
            _ => format!("These {} chats are still running. Stop them first.", self.running),
        })
    }

    /// The question before a delete.
    pub fn question(&self) -> String {
        match &self.title {
            Some(title) => format!("Delete \u{201c}{title}\u{201d}?"),
            None => format!("Delete {}?", chats(self.ready.len())),
        }
    }

    /// What there is to know before answering it.
    pub fn warning(&self) -> String {
        let mut out = "This can\u{2019}t be undone.".to_owned();
        if let Some(place) = self.place() {
            out.push(' ');
            out.push_str(&match (self.elsewhere.len(), self.ready.len()) {
                (1, 1) => format!("It\u{2019}s also open {place}."),
                (1, _) => format!("1 is also open {place}."),
                (n, _) => format!("{n} are also open {place}."),
            });
        }
        if let Some(kept) = self.kept() {
            out.push(' ');
            out.push_str(&kept);
        }
        out
    }

    /// Where else they are open, in a sentence.
    fn place(&self) -> Option<&'static str> {
        let first = *self.elsewhere.first()?;
        Some(if self.elsewhere.iter().all(|p| *p == first) {
            first.phrase()
        } else {
            "elsewhere"
        })
    }

    /// What happens to the ones that run.
    fn kept(&self) -> Option<String> {
        match self.running {
            0 => None,
            1 => Some("1 is still running and stays.".to_owned()),
            n => Some(format!("{n} are still running and stay.")),
        }
    }

    /// What was done, after `done` ("Archived", "Deleted", "Restored").
    pub fn done(&self, done: &str) -> String {
        let mut out = match &self.title {
            Some(title) => format!("{done} \u{201c}{title}\u{201d}"),
            None => format!("{done} {}", chats(self.ready.len())),
        };
        if let Some(kept) = self.kept() {
            out.push_str(". ");
            out.push_str(&kept);
        } else if let Some(place) = self.place() {
            out.push_str(&match (self.elsewhere.len(), self.ready.len()) {
                (1, 1) => format!(". It\u{2019}s still open {place}."),
                (1, _) => format!(". 1 is still open {place}."),
                (n, _) => format!(". {n} are still open {place}."),
            });
        }
        out
    }
}

/// "3 selected".
pub fn picked(n: usize) -> String {
    format!("{n} selected")
}

/// "Show 12 more", or "Show fewer" when all of them show.
pub fn more(hidden: usize, all: bool) -> String {
    if all {
        "Show fewer".to_owned()
    } else {
        format!("Show {hidden} more")
    }
}

/// "2 running", for the panel's header; nothing when nothing runs.
pub fn running(n: usize) -> Option<String> {
    (n > 0).then(|| format!("{n} running"))
}

/// "1 needs you", for the panel's header, in place of [`running`].
pub fn need_you(n: usize) -> String {
    if n == 1 {
        "1 needs you".to_owned()
    } else {
        format!("{n} need you")
    }
}

/// Under what a search found: "1 match in Archived".
pub fn matches(n: usize) -> String {
    format!("{} in Archived", found(n))
}

/// Over the archived chats a search found: "1 match".
pub fn found(n: usize) -> String {
    let noun = if n == 1 { "match" } else { "matches" };
    format!("{n} {noun}")
}

/// How long ago, in as few letters as it takes: "now", "5m", "3h", "2d", "5mo", "1y".
pub fn age(ms: u64) -> String {
    let s = ms / 1000;
    match s {
        0..=59 => "now".into(),
        60..=3599 => format!("{}m", s / 60),
        3600..=86_399 => format!("{}h", s / 3600),
        86_400..=2_678_399 => format!("{}d", s / 86_400),
        // Months of 30 days, the last few days of a year with the eleventh.
        2_678_400..=31_535_999 => format!("{}mo", (s / 2_592_000).min(11)),
        _ => format!("{}y", s / 31_536_000),
    }
}

#[cfg(test)]
mod tests {
    use super::super::chat::Doing;
    use super::super::shelf::tests::row;
    use super::*;

    fn chat(key: &str, running: bool, there: bool) -> ChatLine {
        let mut c = ChatLine::saved(&row(key, "/w/x", 1));
        if running {
            c.doing = Doing::Running;
        }
        c.also_open = there.then_some(Place::Terminal);
        c
    }

    fn asked(chats: &[ChatLine]) -> Asked {
        Asked::of(&chats.iter().collect::<Vec<_>>(), |_| false)
    }

    #[test]
    fn one_chat_is_named_and_several_are_counted() {
        let one = asked(&[chat("a", false, false)]);
        assert_eq!(one.question(), "Delete \u{201c}a\u{201d}?");
        assert_eq!(one.warning(), "This can\u{2019}t be undone.");
        assert_eq!(one.done("Archived"), "Archived \u{201c}a\u{201d}");
        let two = asked(&[chat("a", false, false), chat("b", false, false)]);
        assert_eq!(two.question(), "Delete 2 chats?");
        assert_eq!(two.done("Archived"), "Archived 2 chats");
        assert_eq!(two.refusal(), None);
    }

    #[test]
    fn running_chats_are_left_alone_and_it_says_so() {
        let both = asked(&[chat("a", true, false), chat("b", false, false)]);
        assert_eq!(both.ready, ["b"]);
        assert_eq!(both.question(), "Delete 1 chat?");
        assert!(both.warning().ends_with("1 is still running and stays."));
        assert_eq!(both.done("Archived"), "Archived 1 chat. 1 is still running and stays.");
        let none = asked(&[chat("a", true, false)]);
        assert_eq!(none.refusal().as_deref(), Some("Stop the turn first"));
        let none = asked(&[chat("a", true, false), chat("b", true, false)]);
        assert!(none.refusal().is_some_and(|r| r.contains("These 2 chats")));
        assert_eq!(asked(&[]).refusal(), None);
    }

    #[test]
    fn a_chat_with_nothing_saved_says_when_it_can_be_picked_or_how_it_goes() {
        let running = chat("a", true, false);
        assert_eq!(not_yet("select", &running), "You can select it once the turn ends");
        assert_eq!(nothing_to_delete(&running), "Stop the turn first");
        let idle = chat("a", false, false);
        assert_eq!(not_yet("select", &idle), "You can select it once it is saved");
        assert!(nothing_to_delete(&idle).contains("Discard it"));
    }

    #[test]
    fn a_turn_the_row_does_not_know_of_counts_too() {
        let a = chat("a", false, false);
        let it = Asked::of(&[&a], |c| c.key.as_deref() == Some("a"));
        assert_eq!((it.ready.len(), it.running), (0, 1));
    }

    #[test]
    fn a_chat_open_elsewhere_is_said() {
        let it = asked(&[chat("a", false, true)]);
        assert!(it.warning().ends_with("It\u{2019}s also open in the terminal."));
        assert!(it.done("Archived").ends_with("It\u{2019}s still open in the terminal."));
        let two = asked(&[chat("a", false, true), chat("b", false, false)]);
        assert!(two.warning().contains("1 is also open in the terminal"));
        let mut other = chat("c", false, true);
        other.also_open = Some(Place::Turnout);
        let both = asked(&[chat("a", false, true), other]);
        assert!(both.warning().ends_with("2 are also open elsewhere."));
    }

    #[test]
    fn small_words() {
        assert_eq!(more(12, false), "Show 12 more");
        assert_eq!(more(0, true), "Show fewer");
        assert_eq!(running(0), None);
        assert_eq!(running(2).as_deref(), Some("2 running"));
        assert_eq!(picked(3), "3 selected");
        assert_eq!(age(10_000), "now");
        assert_eq!(age(5 * 60_000), "5m");
        assert_eq!(age(3 * 3_600_000), "3h");
        assert_eq!(age(2 * 86_400_000), "2d");
        let days = |n: u64| age(n * 86_400_000);
        assert_eq!([days(30), days(31), days(173), days(223)], ["30d", "1mo", "5mo", "7mo"]);
        assert_eq!([days(364), days(365), days(800)], ["11mo", "1y", "2y"]);
        assert_eq!(matches(1), "1 match in Archived");
        assert_eq!(matches(3), "3 matches in Archived");
    }
}
