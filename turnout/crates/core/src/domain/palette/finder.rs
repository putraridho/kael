//! Cmd-K while it is open: what is typed, the rows for it, and the one that is picked: the first
//! that Enter may have, unless the person moved.

use super::commands::Entry;
use super::find::{Hit, Search, Words};
use super::rank::{asked, before_typing, typed, under_pick, Asked, Index, Row, RowId};

/// What Enter does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pressed {
    /// Opens or runs this.
    Run(Box<Row>),
    /// Nothing yet: the store still looks, and what comes first then is opened or run.
    Wait,
    /// Nothing: no row is picked.
    Nothing,
}

/// See the module.
#[derive(Debug, Clone, Default)]
pub struct Finder {
    index: Index,
    offered: Vec<Entry>,
    search: Search,
    rows: Vec<Row>,
    /// The rows are for the words typed before: nothing has the new ones yet, and the store may.
    /// They stay so that nothing blinks, and no key takes one.
    old: bool,
    picked: Option<RowId>,
    /// Enter was pressed before anything was found.
    enter: bool,
}

impl Finder {
    /// Open, with nothing typed yet.
    pub fn new(index: Index, offered: Vec<Entry>) -> Self {
        let mut finder = Self {
            index,
            offered,
            ..Self::default()
        };
        finder.lay();
        finder
    }

    /// The rows for what is typed.
    fn answers(&self) -> Vec<Row> {
        let text = self.search.text();
        if text.trim().is_empty() {
            return before_typing(&self.index, &self.offered);
        }
        let said = self.search.said();
        typed(&self.index, &self.offered, text, said, self.waiting())
    }

    /// Whether `row` is a command that doesn't show the words it is found by.
    fn unsaid(&self, row: &Row) -> bool {
        let words = Words::of(self.search.text());
        matches!(row, Row::Command(e) if asked(e, &words) == Some(Asked::Unsaid))
    }

    /// Whether `row` has to wait for the store, which may have a chat to go over it.
    fn early(&self, row: &Row) -> bool {
        self.waiting() && self.unsaid(row)
    }

    /// The rows for what is typed that can show now. One that has to wait shows if it did before:
    /// it would blink with every letter.
    fn answers_now(&self) -> Vec<Row> {
        let mut rows = self.answers();
        rows.retain(|r| !self.early(r) || self.rows.iter().any(|was| was.id() == r.id()));
        rows
    }

    /// Shows the rows for what is typed, once there are some or the store has none.
    fn lay(&mut self) {
        let rows = self.answers_now();
        self.old = self.waiting() && rows.iter().all(|r| self.early(r));
        if !self.old {
            self.rows = rows;
            self.pick_first();
        }
    }

    fn pick_first(&mut self) {
        let careful = |r: &Row| matches!(r, Row::Command(e) if e.careful);
        // A setting under a careful command isn't what was typed for: that has to be gone to.
        let below = |at: usize, r: &Row| r.is_setting() && self.rows[..at].iter().any(careful);
        let first = self.rows.iter().enumerate().find(|(at, r)| r.at_hand() && !self.early(r) && !below(*at, r));
        let first = first.map(|(_, r)| r);
        self.picked = first.map(Row::id);
    }

    /// Notes what is typed now. Returns the number of the look into what was said that it asks
    /// for, if it asks for one.
    pub fn typed(&mut self, text: &str) -> Option<u64> {
        let same = self.search.text().split_whitespace().eq(text.split_whitespace());
        let look = self.search.typed(text);
        if !same {
            self.enter = false;
            self.lay();
        }
        look
    }

    /// What is typed.
    pub fn text(&self) -> &str {
        self.search.text()
    }

    /// Whether the store still looks for what is typed.
    pub fn waiting(&self) -> bool {
        self.search.waiting()
    }

    /// Whether the rows, or that there are none, are for the words typed before.
    pub fn old(&self) -> bool {
        self.old
    }

    /// The store's finds for look number `look`. The pick stays where it is, with nothing new
    /// over it. Returns what an Enter that waited for them opens.
    pub fn land(&mut self, look: u64, said: Vec<Hit>) -> Option<Row> {
        if !self.search.land(look, said) {
            return None;
        }
        let picked = self.picked.take().filter(|_| !self.old);
        let was = std::mem::take(&mut self.rows);
        self.lay();
        if let Some(picked) = picked {
            self.rows = under_pick(std::mem::take(&mut self.rows), &was, &picked);
            self.picked = Some(picked);
        }
        // Not a name that is only nearly it: that is for the person to see first.
        let found = |r: &Row| matches!(r, Row::Chat(f) if self.search.said().iter().any(|h| Some(&h.row.key) == f.chat.key.as_ref()));
        let sure = |r: &Row| found(r) || self.unsaid(r);
        let first = self.at().and_then(|at| self.rows.get(at)).filter(|r| sure(r)).cloned();
        let entered = self.wait_no_more();
        first.filter(|_| entered)
    }

    /// An Enter that waits for the store is taken back: the person does something else. Returns
    /// whether one did.
    pub fn wait_no_more(&mut self) -> bool {
        std::mem::take(&mut self.enter)
    }

    /// What can run now.
    pub fn offered(&self) -> &[Entry] {
        &self.offered
    }

    /// The chats and what can run changed: the rows say so, each where it is, and what is gone
    /// goes. A command that can run now comes in.
    pub fn changed(&mut self, index: Index, offered: Vec<Entry>) {
        let at = self.at();
        let was = std::mem::replace(&mut self.index, index);
        let could = std::mem::replace(&mut self.offered, offered);
        let can = |e: &Entry| self.offered.iter().find(|now| now.action == e.action);
        let rows = std::mem::take(&mut self.rows).into_iter();
        let rows = rows.filter_map(|row| match row {
            Row::Chat(mut found) => match self.index.chat(&found.chat) {
                Some(now) => {
                    found.chat.clone_from(now);
                    Some(Row::Chat(found))
                }
                // Only the store knew it.
                None => was.chat(&found.chat).is_none().then_some(Row::Chat(found)),
            },
            Row::Command(old) => Some(Row::Command(Entry { careful: old.careful, ..*can(&old)? })),
            Row::Name(title) => Some(Row::Name(title)),
        });
        self.rows = rows.collect();
        // The pick, also when it goes by another name now; else the one in its place.
        if self.at().is_none() {
            let last = self.rows.len().saturating_sub(1);
            let next = at.and_then(|at| self.rows.get(at.min(last)));
            self.picked = next.filter(|r| r.at_hand()).map(Row::id);
        }
        let new = |e: &Entry| !could.iter().any(|was| was.action == e.action);
        if !self.old && self.offered.iter().any(new) {
            self.let_in(new);
        }
    }

    /// Puts the commands that are `new` where they belong, but for those over the pick, which
    /// show with the next letter.
    fn let_in(&mut self, new: impl Fn(&Entry) -> bool) {
        let (all, picked) = (self.answers_now(), self.at());
        for (i, row) in all.iter().enumerate() {
            if !matches!(row, Row::Command(e) if new(e)) {
                continue;
            }
            let place = |r: &Row| self.rows.iter().position(|now| now.id() == r.id());
            let at = all[..i].iter().rev().find_map(place).map_or(0, |over| over + 1);
            if picked.is_none_or(|p| at > p) {
                self.rows.insert(at, row.clone());
            }
        }
        if picked.is_none() {
            self.pick_first();
        }
    }

    /// The rows, top to bottom.
    pub fn rows(&self) -> &[Row] {
        &self.rows
    }

    /// Which of them is picked.
    pub fn at(&self) -> Option<usize> {
        let picked = self.picked.as_ref()?;
        self.rows.iter().position(|r| r.id() == *picked)
    }

    /// Picks row `at`.
    pub fn pick(&mut self, at: usize) {
        if let Some(row) = self.rows.get(at).filter(|_| !self.old) {
            self.picked = Some(row.id());
        }
    }

    /// Moves the pick by `by` rows: by one it goes round, by more it stops at the ends. From no
    /// row it goes to the first, or up to the last.
    pub fn step(&mut self, by: isize) {
        let n = self.rows.len();
        if n == 0 {
            return;
        }
        self.pick(match (self.at(), by) {
            (None, ..=-1) => n - 1,
            (None, _) => 0,
            (Some(at), 1) => (at + 1) % n,
            (Some(at), -1) => (at + n - 1) % n,
            (Some(at), _) => at.saturating_add_signed(by).min(n - 1),
        });
    }

    /// Enter.
    pub fn enter(&mut self) -> Pressed {
        let picked = self.at().filter(|_| !self.old);
        match picked.and_then(|at| self.rows.get(at)) {
            Some(row) => Pressed::Run(Box::new(row.clone())),
            None if self.waiting() => {
                self.enter = true;
                Pressed::Wait
            }
            None => Pressed::Nothing,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::rank::tests::{chat, entries, hit, index, names, some};
    use super::*;
    use crate::domain::sidebar::shelf::tests::row;
    use crate::domain::sidebar::Doing;

    fn finder() -> Finder {
        Finder::new(index(&some()), entries())
    }

    /// The picked row, as [`names`] has it.
    fn on(f: &Finder) -> String {
        let row = f.at().and_then(|at| f.rows().get(at)).cloned();
        names(row.as_slice()).concat()
    }

    #[test]
    fn the_first_row_is_picked_and_the_arrows_go_round() {
        let mut f = finder();
        assert_eq!(on(&f), "t", "the newest chat");
        f.step(-1);
        assert_eq!(f.at(), Some(f.rows().len() - 1));
        f.step(1);
        assert_eq!(f.at(), Some(0));
        f.step(-8);
        assert_eq!(f.at(), Some(0), "a page stops at the end");
        f.step(3);
        f.typed("parser");
        assert_eq!(on(&f), "b", "typing starts again at the top");
        f.step(1);
        f.typed("parser ");
        assert_eq!(on(&f), "a", "a space asks for nothing else");
    }

    #[test]
    fn the_pick_stays_when_the_store_answers() {
        let mut f = finder();
        let look = f.typed("parser").unwrap_or_default();
        assert_eq!(names(f.rows()), ["b", "a", "c"]);
        f.step(1);
        assert_eq!(f.land(look, vec![hit(row("t", "/tmp/w/site", 9), "parser")]), None);
        assert_eq!((on(&f).as_str(), f.at()), ("a", Some(1)));
        assert_eq!(names(f.rows()), ["b", "a", "c", "t\u{2026}"]);
    }

    #[test]
    fn enter_waits_for_the_store_only_with_no_row() {
        let mut f = finder();
        let look = f.typed("parser").unwrap_or_default();
        assert!(matches!(f.enter(), Pressed::Run(_)));
        assert_eq!(f.land(look, Vec::new()), None);

        let look = f.typed("zebra").unwrap_or_default();
        assert_eq!(f.enter(), Pressed::Wait);
        let opens = f.land(look, vec![hit(row("a", "/tmp/w/kael", 3), "zebra")]);
        assert_eq!(names(opens.as_slice()), ["a\u{2026}"]);

        // Typed on after Enter: it was for other words.
        f.typed("lion");
        assert_eq!(f.enter(), Pressed::Wait);
        let look = f.typed("lions").unwrap_or_default();
        assert_eq!(f.land(look, vec![hit(row("a", "/tmp/w/kael", 3), "lions")]), None);

        // A name that is only nearly it is shown first.
        let look = f.typed("parsr").unwrap_or_default();
        assert_eq!(f.enter(), Pressed::Wait);
        assert_eq!(f.land(look, Vec::new()), None);
        assert_eq!(on(&f), "a");

        let look = f.typed("nowhere").unwrap_or_default();
        f.land(look, Vec::new());
        assert_eq!((f.enter(), f.rows().len()), (Pressed::Nothing, 0));
    }

    #[test]
    fn a_find_for_the_letters_before_is_not_opened_for_the_ones_now() {
        let mut f = finder();
        let look = f.typed("zeb").unwrap_or_default();
        f.land(look, vec![hit(row("a", "/tmp/w/kael", 3), "zebu"), hit(row("t", "/w", 1), "zebra")]);
        assert_eq!(names(f.rows()), ["t\u{2026}", "a\u{2026}"]);
        f.step(1);
        f.typed("zebra");
        assert_eq!(names(f.rows()), ["t\u{2026}"]);
        assert_eq!(on(&f), "t\u{2026}");
        f.typed("zebra7");
        assert_eq!(names(f.rows()), ["t\u{2026}"], "it stays in sight");
        assert_eq!(f.enter(), Pressed::Wait);
    }

    #[test]
    fn rows_change_where_they_are() {
        let mut f = finder();
        f.typed("parser");
        f.step(1);
        let mut chats = some();
        chats[0].doing = Doing::Running;
        chats[0].when_ms = 99;
        chats.remove(1);
        f.changed(index(&chats), entries());
        assert_eq!(names(f.rows()), ["a", "c"], "b was archived");
        assert_eq!(on(&f), "a");
        assert!(matches!(&f.rows()[0], Row::Chat(found) if found.chat.doing == Doing::Running));
        chats.remove(0);
        f.changed(index(&chats), entries());
        assert_eq!(on(&f), "c", "the one in its place");
        f.changed(index(&[chat("n", "Parser, new", "/w/x", 100)]), entries());
        assert!(f.rows().is_empty() && f.at().is_none(), "none comes in meanwhile");
    }

    #[test]
    fn what_shows_stays_until_the_store_has_answered() {
        let mut f = finder();
        f.typed("p");
        let was = f.rows().to_vec();
        let look = f.typed("pz").unwrap_or_default();
        assert!(f.old() && f.rows() == was && f.at() == Some(0), "nothing blinks");
        f.step(1);
        f.pick(1);
        assert_eq!(f.at(), Some(0), "but it is not for these words");
        assert_eq!(f.enter(), Pressed::Wait);
        assert_eq!(f.land(look, Vec::new()), None);
        assert!(!f.old() && f.rows().is_empty());
        f.typed("pzq");
        assert!(f.old() && f.rows().is_empty(), "nor does there being none");
        f.typed("parser");
        assert!(!f.old());
        assert_eq!(on(&f), "b");
    }

    #[test]
    fn an_enter_that_waits_can_be_taken_back() {
        let mut f = finder();
        let look = f.typed("zebra").unwrap_or_default();
        f.enter();
        assert!(f.wait_no_more() && !f.wait_no_more());
        assert_eq!(f.land(look, vec![hit(row("a", "/tmp/w/kael", 3), "zebra")]), None);
        assert_eq!(on(&f), "a\u{2026}");
        f.typed("nowhere");
        f.enter();
        f.land(2, Vec::new());
        assert!(!f.wait_no_more(), "it is over once the store has answered");
    }

    #[test]
    fn a_careful_command_has_to_be_gone_to() {
        let mut f = finder();
        let look = f.typed("comp").unwrap_or_default();
        assert_eq!((names(f.rows()), f.at()), (vec!["/compact".to_owned()], None));
        f.land(look, Vec::new());
        assert_eq!(f.enter(), Pressed::Nothing);
        f.step(1);
        assert_eq!(on(&f), "/compact");
        let look = f.typed("compa").unwrap_or_default();
        f.land(look, vec![hit(row("a", "/tmp/w/kael", 3), "compare")]);
        assert_eq!(names(f.rows()), ["/compact", "a\u{2026}"]);
        assert_eq!(on(&f), "a\u{2026}");
        f.typed("compact");
        assert_eq!(on(&f), "/compact");
    }

    #[test]
    fn a_command_that_can_run_now_comes_in_under_the_pick() {
        let less = |slug: &'static str| entries().into_iter().filter(move |e| e.slug != slug).collect();
        let mut f = Finder::new(index(&some()), less("copy"));
        f.changed(index(&some()), entries());
        let all = names(&before_typing(&index(&some()), &entries()));
        assert_eq!(names(f.rows()), all, "where it belongs");
        assert_eq!(f.at(), Some(0));

        let mut f = Finder::new(index(&some()), less("archive"));
        let look = f.typed("archive").unwrap_or_default();
        f.land(look, Vec::new());
        assert!(f.rows().is_empty());
        f.changed(index(&some()), entries());
        assert_eq!(on(&f), "/archive");

        let mut f = Finder::new(index(&[]), less("copy"));
        f.typed("the");
        assert!(!names(f.rows()).contains(&"/copy".to_owned()));
        f.step(-1);
        let was = names(f.rows());
        f.changed(index(&[]), entries());
        assert_eq!(names(f.rows()), was, "never over the pick");
    }

    #[test]
    fn a_command_that_does_not_show_the_words_waits_for_the_chats() {
        let said = |key: &str| hit(row(key, "/tmp/w/kael", 3), "the clipboard");
        let mut f = finder();
        // With nobody's words the Enter that waited runs it.
        let look = f.typed("clipboard").unwrap_or_default();
        assert!(f.old());
        assert_eq!(f.enter(), Pressed::Wait);
        let runs = f.land(look, Vec::new());
        assert_eq!((names(runs.as_slice()), on(&f)), (vec!["/copy".to_owned()], "/copy".into()));
        // Typed on it stays in sight, and is still not what Enter has.
        let look = f.typed("clipboar").unwrap_or_default();
        assert_eq!((names(f.rows()), f.enter()), (vec!["/copy".to_owned()], Pressed::Wait));
        let opens = f.land(look, vec![said("a")]);
        assert_eq!((names(opens.as_slice()), names(f.rows())), (vec!["a\u{2026}".to_owned()], vec!["a\u{2026}".to_owned(), "/copy".to_owned()]));
        // Nor does it blink under chats, which come over it.
        let look = f.typed("clipboard").unwrap_or_default();
        assert_eq!((names(f.rows()), f.at()), (vec!["a\u{2026}".to_owned(), "/copy".to_owned()], Some(0)));
        f.land(look, vec![said("a"), said("t")]);
        assert_eq!(names(f.rows()), ["a\u{2026}", "t\u{2026}", "/copy"]);
    }

    #[test]
    fn a_command_that_cannot_run_any_more_goes() {
        let mut f = finder();
        let look = f.typed("archive").unwrap_or_default();
        f.land(look, Vec::new());
        assert_eq!(on(&f), "/archive");
        let left = entries().into_iter().filter(|e| e.slug != "archive").collect();
        f.changed(index(&some()), left);
        assert_eq!(f.enter(), Pressed::Nothing);
    }
}
