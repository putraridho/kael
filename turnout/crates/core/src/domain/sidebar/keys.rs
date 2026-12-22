//! Where the keyboard is in the list, and where a key takes it.

use super::lines::{Line, LineId};
use crate::domain::live::ChatId;

/// A move with the keyboard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Go {
    Up,
    Down,
    First,
    Last,
    /// Up or down by this many lines.
    By(isize),
}

/// Whether the keyboard stops on `line`: on everything but a heading.
pub fn stops(line: &Line) -> bool {
    !matches!(line, Line::Heading(_))
}

/// The place `go` leads to from `at`. From nowhere, the first line, or the last going up.
pub fn step(lines: &[Line], at: Option<&LineId>, go: Go) -> Option<LineId> {
    let stops: Vec<LineId> = lines.iter().filter(|l| stops(l)).map(Line::id).collect();
    let last = stops.len().checked_sub(1)?;
    let now = at.and_then(|at| stops.iter().position(|id| id == at));
    let to = match (go, now) {
        (Go::First, _) | (Go::Down | Go::By(0..), None) => 0,
        (Go::Last, _) | (Go::Up | Go::By(_), None) => last,
        (Go::Up, Some(i)) => i.saturating_sub(1),
        (Go::Down, Some(i)) => (i + 1).min(last),
        (Go::By(n), Some(i)) => i.saturating_add_signed(n).min(last),
    };
    stops.get(to).cloned()
}

/// The folder line above `at`: where Left goes from a chat.
pub fn folder_above(lines: &[Line], at: &LineId) -> Option<LineId> {
    let i = lines.iter().position(|l| l.id() == *at)?;
    lines[..i]
        .iter()
        .rev()
        .take_while(|l| stops(l))
        .find(|l| matches!(l, Line::Folder(_)))
        .map(Line::id)
}

/// Where the keyboard is once the list changed from `old` to `new`: on the same line, on the
/// same chat under the name it got when it was saved, or else on what took its place. From a
/// chat that is another of its group, the one before when it was the last, so chats can be put
/// away one after the other.
pub fn keep(old: &[Line], new: &[Line], at: &LineId) -> Option<LineId> {
    if new.iter().any(|l| l.id() == *at) {
        return Some(at.clone());
    }
    let was = old.iter().position(|l| l.id() == *at);
    let live: Option<ChatId> = match at {
        LineId::Unsaved(id) => Some(*id),
        _ => was.and_then(|i| old.get(i)).and_then(Line::chat).and_then(|c| c.live),
    };
    if let Some(line) = new
        .iter()
        .find(|l| live.is_some() && l.chat().is_some_and(|c| c.live == live))
    {
        return Some(line.id());
    }
    let was = was?;
    let index = |l: &Line| new.iter().position(|n| n.id() == l.id());
    let is_chat = |l: &&Line| l.chat().is_some();
    if old.get(was).is_some_and(|l| l.chat().is_some()) {
        let after = old[was + 1..].iter().take_while(is_chat).find_map(index);
        let over = || {
            let left = old[..was].iter().rev().take_while(is_chat).find_map(index)?;
            // One that was out of sight may have come up under it.
            let came = new.get(left + 1).is_some_and(|l| l.chat().is_some());
            Some(left + usize::from(came))
        };
        if let Some(i) = after.or_else(over) {
            return new.get(i).map(Line::id);
        }
    }
    let was = was.min(new.len());
    new[was..]
        .iter()
        .find(|l| stops(l))
        .or_else(|| new[..was].iter().rev().find(|l| stops(l)))
        .map(Line::id)
}

#[cfg(test)]
mod tests {
    use super::super::chat::ChatLine;
    use super::super::lines::{FolderLine, Section};
    use super::super::shelf::tests::row;
    use super::*;

    fn chat(key: &str) -> Line {
        Line::Chat {
            chat: ChatLine::saved(&row(key, "/w/x", 1)),
            tall: false,
        }
    }

    fn folder(path: &str) -> Line {
        Line::Folder(FolderLine {
            path: path.into(),
            label: Default::default(),
            open: true,
            hidden: 0,
        })
    }

    fn id(key: &str) -> LineId {
        LineId::Chat(key.into())
    }

    fn lines() -> Vec<Line> {
        vec![
            Line::Heading(Section::Pinned),
            chat("p"),
            folder("/w/x"),
            chat("a"),
            chat("b"),
        ]
    }

    #[test]
    fn up_and_down_pass_over_headings_and_stop_at_the_ends() {
        let l = lines();
        assert_eq!(step(&l, None, Go::Down), Some(id("p")));
        assert_eq!(step(&l, None, Go::Up), Some(id("b")));
        assert_eq!(step(&l, Some(&id("p")), Go::Up), Some(id("p")));
        assert_eq!(
            step(&l, Some(&id("p")), Go::Down),
            Some(LineId::Folder("/w/x".into()))
        );
        assert_eq!(step(&l, Some(&id("b")), Go::Down), Some(id("b")));
        assert_eq!(step(&l, Some(&id("a")), Go::First), Some(id("p")));
        assert_eq!(step(&l, Some(&id("p")), Go::Last), Some(id("b")));
        assert_eq!(step(&l, Some(&id("p")), Go::By(9)), Some(id("b")));
        assert_eq!(step(&l, Some(&id("a")), Go::By(-9)), Some(id("p")));
        assert_eq!(step(&[], None, Go::Down), None);
        assert_eq!(step(&[Line::Heading(Section::Active)], None, Go::Down), None);
    }

    #[test]
    fn left_goes_to_the_chats_folder() {
        let l = lines();
        let x = Some(LineId::Folder("/w/x".into()));
        assert_eq!(folder_above(&l, &id("b")), x);
        assert_eq!(folder_above(&l, &id("p")), None, "a pinned chat has none above it");
    }

    #[test]
    fn a_change_of_the_list_keeps_the_place() {
        let old = lines();
        assert_eq!(keep(&old, &old, &id("a")), Some(id("a")));
        let less: Vec<Line> = old.iter().filter(|l| l.id() != id("a")).cloned().collect();
        assert_eq!(keep(&old, &less, &id("a")), Some(id("b")), "what took its place");
        assert_eq!(
            keep(&old, &old[..4], &id("b")),
            Some(id("a")),
            "at the end, the one before"
        );
        assert_eq!(keep(&old, &[], &id("b")), None);
    }

    #[test]
    fn from_a_chat_that_is_gone_the_place_goes_to_one_of_its_group() {
        let old = [folder("/w/x"), chat("a"), chat("b"), chat("c"), folder("/w/y"), chat("d")];
        let without = |gone: &[&str]| -> Vec<Line> {
            let stays = |l: &&Line| !gone.iter().any(|k| l.id() == id(k));
            old.iter().filter(stays).cloned().collect()
        };
        assert_eq!(keep(&old, &without(&["c"]), &id("c")), Some(id("b")), "not the next folder");
        assert_eq!(keep(&old, &without(&["a", "b"]), &id("b")), Some(id("c")));
        assert_eq!(keep(&old, &without(&["b", "c"]), &id("b")), Some(id("a")));
        assert_eq!(keep(&old, &without(&["d"]), &id("d")), Some(LineId::Folder("/w/y".into())));
        let mut came = without(&["c"]);
        came.insert(3, chat("e"));
        assert_eq!(keep(&old, &came, &id("c")), Some(id("e")), "one that was behind Show more");
    }

    #[test]
    fn a_new_chat_keeps_the_place_once_it_is_saved() {
        let mut line = ChatLine::saved(&row("k", "/w/x", 1));
        line.live = Some(ChatId(3));
        let new = [Line::Chat {
            chat: line,
            tall: false,
        }];
        assert_eq!(keep(&[], &new, &LineId::Unsaved(ChatId(3))), Some(id("k")));
    }
}
