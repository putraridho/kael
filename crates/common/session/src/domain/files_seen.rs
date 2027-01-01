//! Which files a turn of another app's chat had to do with, for the privacy rules: its answer can
//! have what was in them when the turn is passed on. Kael goes by the tools that name their file,
//! and guesses nothing of a command, another agent or any other tool: what one of those read is
//! unseen, and can be any file.

use std::collections::BTreeSet;

/// So many names are kept for a turn. With more, any file may be among them.
const MOST: usize = 20_000;
/// How much is kept of what the tool was called.
const LONGEST_NAME: usize = 60;

/// The files of a turn, or of a whole chat.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FilesSeen {
    named: BTreeSet<String>,
    unseen: Option<String>,
    kept: Kept,
}

/// What is known of such a list beside what is in it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kept {
    /// Nobody made one: Kael ran the turn itself.
    #[default]
    Not,
    /// All that Kael can see of the turn is in it, also when that is nothing.
    Whole,
    /// Kael 1.72.0 saved it, with words of commands among the names.
    WithWords,
}

impl FilesSeen {
    /// One where nobody can see which files were read, by what `by` says.
    pub fn unseen(by: &str) -> Self {
        let mut files = Self::default();
        files.cannot_see(by);
        files
    }

    pub fn named(&self) -> impl Iterator<Item = &str> {
        self.named.iter().map(String::as_str)
    }

    /// The tool whose files nobody can see, or in parentheses what else it was.
    pub fn unseen_by(&self) -> Option<&str> {
        self.unseen.as_deref()
    }

    pub fn is_empty(&self) -> bool {
        self.named.is_empty() && self.unseen.is_none()
    }

    pub fn kept(&self) -> Kept {
        self.kept
    }

    pub fn as_kept(self, kept: Kept) -> Self {
        Self { kept, ..self }
    }

    pub fn extend(&mut self, other: &Self) {
        self.kept = self.kept.max(other.kept);
        other.named().for_each(|path| self.name(path));
        other.unseen_by().into_iter().for_each(|by| self.cannot_see(by));
    }

    pub fn name(&mut self, path: &str) {
        let path = path.trim();
        if path.is_empty() || self.named.contains(path) {
            return;
        }
        if self.named.len() == MOST {
            return self.cannot_see("(there were more files than Kael keeps of a turn)");
        }
        self.named.insert(path.to_string());
    }

    /// `by` may have read any file. The first one is kept.
    pub fn cannot_see(&mut self, by: &str) {
        self.unseen.get_or_insert_with(|| by.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(LONGEST_NAME).collect());
    }

    /// Leaves out what `before` has already, where that always stays with it.
    pub fn without(&mut self, before: &Self) {
        self.named.retain(|path| !before.named.contains(path));
        self.unseen.take_if(|_| before.unseen.is_some());
    }

    /// Writes the paths in `project` from there.
    pub fn write_from_project(&mut self, project: &str) {
        let start = format!("{}/", project.trim_end_matches('/'));
        if start.len() > 1 {
            self.named = std::mem::take(&mut self.named).into_iter().map(|path| path.strip_prefix(&start).map(String::from).filter(|path| !path.is_empty()).unwrap_or(path)).collect();
        }
    }

    /// Names each path that begins in `project` in full too.
    pub fn also_from(&mut self, project: &str) {
        let in_full: Vec<String> = self.named().map(|path| join(project, path)).collect();
        in_full.iter().for_each(|path| self.name(path));
    }

    /// What is left for a copy that goes to someone else. The words of commands that an older Kael
    /// kept may have a password among them.
    pub fn leave_out_words(&mut self) {
        if self.kept == Kept::WithWords {
            self.named.clear();
        }
    }

    /// Adds where the links among the named paths lead, as `follow` says.
    pub fn follow_links(&mut self, follow: impl FnMut(&str) -> Option<String>) {
        let led: Vec<String> = self.named().filter_map(follow).collect();
        led.iter().for_each(|path| self.name(path));
    }

    /// About how much text it has.
    pub fn bytes(&self) -> usize {
        self.named().map(str::len).sum()
    }
}

/// `path` as seen from `folder`, when it does not say itself where it begins.
pub fn join(folder: &str, path: &str) -> String {
    match path.starts_with(['/', '~']) || folder.is_empty() || folder == "." {
        true => path.to_string(),
        false => format!("{}/{path}", folder.trim_end_matches('/')),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_turn_with_too_many_files_can_be_of_any() {
        let mut files = FilesSeen::default();
        (0..=MOST).for_each(|n| files.name(&format!("a{n}")));
        assert!(files.named().count() == MOST && files.unseen_by().is_some());
    }

    #[test]
    fn a_later_turn_keeps_only_what_is_new() {
        let (mut before, mut after) = (FilesSeen::unseen("Bash"), FilesSeen::unseen("Task"));
        before.name("a");
        ["a", "b"].iter().for_each(|path| after.name(path));
        after.without(&before);
        assert!(after.named().eq(["b"]) && after.unseen_by().is_none(), "{after:?}");
        after.extend(&before);
        assert!(after.named().eq(["a", "b"]) && after.unseen_by() == Some("Bash"), "{after:?}");
    }

    #[test]
    fn a_list_of_an_older_kael_gives_its_words_to_nobody_else() {
        let list = |kept| {
            let mut files = FilesSeen::unseen("(an older Kael saved it)").as_kept(kept);
            files.name("swordfish");
            files.leave_out_words();
            files.named().count()
        };
        assert_eq!((list(Kept::WithWords), list(Kept::Whole)), (0, 1));
    }
}
