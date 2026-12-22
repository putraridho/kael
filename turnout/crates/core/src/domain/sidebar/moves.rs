//! What comes, goes and stays when the list changes under the person's own hand, so the rows
//! that come can grow in where they belong and the ones that go can shrink away.

use std::collections::{HashMap, HashSet};

use super::lines::{Line, LineId};

/// What a line does in a change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// It was there and still is.
    Stays,
    /// It is new.
    Comes,
    /// It was there and is gone.
    Goes,
}

/// The lines of `new` in their order, and between them the ones of `old` that go, each after the
/// line it came after.
pub fn blend(old: &[Line], new: &[Line]) -> Vec<(Line, Step)> {
    let was: HashSet<LineId> = old.iter().map(Line::id).collect();
    let is: HashSet<LineId> = new.iter().map(Line::id).collect();
    let mut going: HashMap<Option<LineId>, Vec<Line>> = HashMap::new();
    let mut after = None;
    for line in old {
        let id = line.id();
        if is.contains(&id) {
            after = Some(id);
        } else {
            going.entry(after.clone()).or_default().push(line.clone());
        }
    }
    let mut out = Vec::with_capacity(new.len());
    let mut leave = |out: &mut Vec<(Line, Step)>, after: Option<LineId>| {
        let gone = going.remove(&after).unwrap_or_default();
        out.extend(gone.into_iter().map(|l| (l, Step::Goes)));
    };
    leave(&mut out, None);
    for line in new {
        let id = line.id();
        let step = if was.contains(&id) {
            Step::Stays
        } else {
            Step::Comes
        };
        out.push((line.clone(), step));
        leave(&mut out, Some(id));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::super::chat::ChatLine;
    use super::super::shelf::tests::row;
    use super::*;

    fn lines(keys: &str) -> Vec<Line> {
        keys.chars()
            .map(|k| Line::Chat {
                chat: ChatLine::saved(&row(&k.to_string(), "/w", 1)),
                tall: false,
            })
            .collect()
    }

    fn words(old: &str, new: &str) -> String {
        blend(&lines(old), &lines(new))
            .iter()
            .map(|(l, step)| {
                let key = l.chat().and_then(|c| c.key.clone()).unwrap_or_default();
                match step {
                    Step::Stays => key,
                    Step::Comes => format!("+{key}"),
                    Step::Goes => format!("-{key}"),
                }
            })
            .collect()
    }

    #[test]
    fn rows_come_and_go_where_they_belong() {
        assert_eq!(words("ab", "axyb"), "a+x+yb");
        assert_eq!(words("axyb", "ab"), "a-x-yb");
        assert_eq!(words("xa", "ay"), "-xa+y");
        assert_eq!(words("", "a"), "+a");
        assert_eq!(words("ab", ""), "-a-b");
        assert_eq!(words("ab", "ab"), "ab");
    }
}
