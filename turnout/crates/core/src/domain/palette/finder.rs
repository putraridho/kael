//! Cmd-K while it is open: what is typed, the rows for it, and the one that is picked. There
//! always is a picked row when there is any, the first one unless the person moved.

use super::commands::Entry;
use super::find::{Hit, Search};
use super::rank::{before_typing, typed, under_pick, Index, Row, RowId};

/// What Enter does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pressed {
    /// Opens or runs this.
    Run(Box<Row>),
    /// Nothing yet: the store still looks, and the first it finds opens.
    Wait,
    /// Nothing: there is no row.
    Nothing,
}

/// See the module.
#[derive(Debug, Clone, Default)]
pub struct Finder {
    index: Index,
    offered: Vec<Entry>,
    search: Search,
    rows: Vec<Row>,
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

    /// The rows for what is typed, and the first of them picked.
    fn lay(&mut self) {
        let text = self.search.text();
        self.rows = if text.trim().is_empty() {
            before_typing(&self.index, &self.offered)
        } else {
            let said = self.search.said();
            typed(&self.index, &self.offered, text, said, self.search.waiting())
        };
        self.picked = self.rows.first().map(Row::id);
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

    /// The store's finds for look number `look`. The pick stays where it is, with nothing new
    /// over it. Returns what an Enter that waited for them opens.
    pub fn land(&mut self, look: u64, said: Vec<Hit>) -> Option<Row> {
        if !self.search.land(look, said) {
            return None;
        }
        let (was, picked) = (std::mem::take(&mut self.rows), self.picked.take());
        self.lay();
        if let Some(picked) = picked {
            self.rows = under_pick(std::mem::take(&mut self.rows), &was, &picked);
            self.pick_id(&picked);
        }
        // Not a name that is only nearly it: that is for the person to see first.
        let sure = |r: &&Row| matches!(r, Row::Chat(f) if self.search.said().iter().any(|h| Some(&h.row.key) == f.chat.key.as_ref()));
        let enter = std::mem::take(&mut self.enter);
        self.rows.first().filter(|_| enter).filter(sure).cloned()
    }

    /// The chats and what can run changed: the rows say so, each where it is, and what is gone
    /// goes.
    pub fn changed(&mut self, index: Index, offered: Vec<Entry>) {
        let at = self.at();
        let was = std::mem::replace(&mut self.index, index);
        self.offered = offered;
        let rows = std::mem::take(&mut self.rows);
        self.rows = rows
            .into_iter()
            .filter_map(|row| match row {
                Row::Chat(mut found) => match self.index.chat(&found.chat) {
                    Some(now) => {
                        found.chat.clone_from(now);
                        Some(Row::Chat(found))
                    }
                    // Only the store knew it.
                    None if was.chat(&found.chat).is_none() => Some(Row::Chat(found)),
                    None => None,
                },
                Row::Command(old, arg) => {
                    let now = self.offered.iter().find(|e| e.action == old.action)?;
                    Some(Row::Command(*now, arg))
                }
            })
            .collect();
        // The pick, also when it goes by another name now; else the one in its place.
        if self.at().is_none() {
            let last = self.rows.len().saturating_sub(1);
            self.picked = at.and_then(|at| self.rows.get(at.min(last))).map(Row::id);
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

    fn pick_id(&mut self, id: &RowId) {
        self.picked = Some(id.clone());
        if self.at().is_none() {
            self.picked = self.rows.first().map(Row::id);
        }
    }

    /// Picks row `at`.
    pub fn pick(&mut self, at: usize) {
        if let Some(row) = self.rows.get(at) {
            self.picked = Some(row.id());
        }
    }

    /// Moves the pick by `by` rows: by one it goes round, by more it stops at the ends.
    pub fn step(&mut self, by: isize) {
        let n = self.rows.len();
        let Some(at) = self.at() else {
            return;
        };
        self.pick(match by {
            1 => (at + 1) % n,
            -1 => (at + n - 1) % n,
            _ => at.saturating_add_signed(by).min(n - 1),
        });
    }

    /// Enter.
    pub fn enter(&mut self) -> Pressed {
        match self.at().and_then(|at| self.rows.get(at)) {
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
    fn a_command_that_cannot_run_any_more_goes() {
        let mut f = finder();
        let look = f.typed("arch").unwrap_or_default();
        f.land(look, Vec::new());
        assert_eq!(on(&f), "/archive");
        let left = entries().into_iter().filter(|e| e.slug != "archive").collect();
        f.changed(index(&some()), left);
        assert_eq!(f.enter(), Pressed::Nothing);
    }
}
