//! Several chats picked at once, by their keys: with Cmd or Ctrl, with Shift, or with the tick
//! boxes.

/// The picked chats. While there are any, the rows show tick boxes.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Picked {
    keys: Vec<String>,
    /// Where a Shift-click counts from.
    from: Option<String>,
}

impl Picked {
    /// Whether none is.
    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    /// How many are.
    pub fn len(&self) -> usize {
        self.keys.len()
    }

    /// Whether `key` is.
    pub fn has(&self, key: &str) -> bool {
        self.keys.iter().any(|k| k == key)
    }

    /// Their keys, in the order they were picked.
    pub fn keys(&self) -> &[String] {
        &self.keys
    }

    /// Picks `key`, or lets it go.
    pub fn flip(&mut self, key: &str) {
        if self.has(key) {
            self.keys.retain(|k| k != key);
        } else {
            self.keys.push(key.to_owned());
        }
        self.from = Some(key.to_owned());
    }

    /// Picks every chat of `shown` (the keys in the order they show) from the last one flipped,
    /// or else from `open`, to `key`.
    pub fn reach(&mut self, shown: &[&str], open: Option<&str>, key: &str) {
        let at = |k: &str| shown.iter().position(|s| *s == k);
        let Some(to) = at(key) else {
            return;
        };
        let from = self
            .from
            .as_deref()
            .and_then(at)
            .or_else(|| open.and_then(at))
            .unwrap_or(to);
        for k in &shown[from.min(to)..=from.max(to)] {
            if !self.has(k) {
                self.keys.push((*k).to_owned());
            }
        }
        if self.from.is_none() {
            self.from = shown.get(from).map(|k| (*k).to_owned());
        }
    }

    /// Picks exactly `keys`.
    pub fn only<'a>(&mut self, keys: impl IntoIterator<Item = &'a str>) {
        self.keys.clear();
        for k in keys {
            if !self.has(k) {
                self.keys.push(k.to_owned());
            }
        }
    }

    /// Lets go of the ones that are no longer there.
    pub fn retain(&mut self, there: impl Fn(&str) -> bool) {
        self.keys.retain(|k| there(k));
        if self.from.as_deref().is_some_and(|k| !there(k)) {
            self.from = None;
        }
    }

    /// Lets go of all.
    pub fn clear(&mut self) {
        *self = Self::default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHOWN: [&str; 5] = ["a", "b", "c", "d", "e"];

    #[test]
    fn flipping_picks_and_lets_go() {
        let mut p = Picked::default();
        p.flip("b");
        p.flip("d");
        assert_eq!(p.keys(), ["b", "d"]);
        p.flip("b");
        assert_eq!(p.keys(), ["d"]);
        p.flip("d");
        assert!(p.is_empty());
    }

    #[test]
    fn shift_reaches_from_the_last_one_either_way() {
        let mut p = Picked::default();
        p.flip("c");
        p.reach(&SHOWN, None, "e");
        assert_eq!(p.keys(), ["c", "d", "e"]);
        p.reach(&SHOWN, None, "b");
        assert_eq!(p.keys(), ["c", "d", "e", "b"], "still from the one flipped");
        assert_eq!(p.len(), 4);
    }

    #[test]
    fn shift_with_none_picked_reaches_from_the_open_chat() {
        let mut p = Picked::default();
        p.reach(&SHOWN, Some("b"), "d");
        assert_eq!(p.keys(), ["b", "c", "d"]);
        let mut p = Picked::default();
        p.reach(&SHOWN, None, "d");
        assert_eq!(p.keys(), ["d"]);
        p.reach(&SHOWN, None, "zz");
        assert_eq!(p.keys(), ["d"], "one that isn't shown reaches nothing");
    }

    #[test]
    fn chats_that_are_gone_are_let_go() {
        let mut p = Picked::default();
        p.only(["a", "b", "b"]);
        p.flip("c");
        p.retain(|k| k == "a");
        assert_eq!(p.keys(), ["a"]);
        p.reach(&SHOWN, None, "b");
        assert_eq!(p.keys(), ["a", "b"], "the place Shift counted from went too");
        p.clear();
        assert_eq!(p, Picked::default());
    }
}
