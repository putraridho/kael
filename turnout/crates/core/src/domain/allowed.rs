//! What the person always allows, by the file it is kept in.

use std::path::Path;

/// One thing that is always allowed.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum What {
    /// A rule as the settings file has it: `Bash(cargo test:*)`.
    Rule(String),
    /// A folder outside the project that the AI may work in too.
    Folder(String),
}

/// The file something is kept in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Place {
    /// The person's own file for this folder: what "Always allow" writes to.
    Folder(String),
    /// The file that comes with the project in this folder, the same for all who work on it.
    Project(String),
    /// The person's file for every folder.
    Everywhere,
    /// Kael's own setting `KAEL_ALLOWED_TOOLS`, in the settings files or the shell.
    Setting,
}

/// What one file allows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    pub place: Place,
    /// Its path.
    pub file: String,
    pub what: Vec<What>,
    /// Whether the engine goes by the file. It leaves out one that may have come with somebody
    /// else's project.
    pub counts: bool,
    /// Why the file can't be read.
    pub problem: Option<String>,
}

impl Group {
    /// The folder its rules can be taken back for: none for a file that isn't the person's own
    /// for one folder, and none for one that doesn't count. To write to that would make it count.
    pub fn takes_back(&self) -> Option<&str> {
        match &self.place {
            Place::Folder(folder) if self.counts => Some(folder),
            _ => None,
        }
    }

    /// Whether there's something to show.
    pub fn says_something(&self) -> bool {
        !self.what.is_empty() || self.problem.is_some()
    }
}

/// The folders of `listed` other than `open`, each once, in their order.
pub fn others<'a>(open: &str, listed: impl Iterator<Item = &'a str>) -> Vec<String> {
    let same = |a: &str, b: &str| Path::new(a) == Path::new(b);
    let mut seen: Vec<String> = Vec::new();
    for folder in listed {
        if !same(folder, open) && !seen.iter().any(|s| same(s, folder)) {
            seen.push(folder.to_owned());
        }
    }
    seen
}

#[cfg(test)]
mod tests {
    use super::*;

    fn group(place: Place, counts: bool) -> Group {
        Group {
            place,
            file: String::new(),
            what: vec![What::Rule("Bash(ls:*)".into())],
            counts,
            problem: None,
        }
    }

    #[test]
    fn only_the_persons_own_file_for_a_folder_can_be_changed() {
        let own = || Place::Folder("/w/repo".into());
        assert_eq!(group(own(), true).takes_back(), Some("/w/repo"));
        assert_eq!(group(own(), false).takes_back(), None);
        assert_eq!(group(Place::Project("/w/repo".into()), true).takes_back(), None);
        assert_eq!(group(Place::Everywhere, true).takes_back(), None);
    }

    #[test]
    fn each_other_folder_is_named_once() {
        let listed = ["/w/repo/", "/w/b", "/w/a", "/w/b"];
        assert_eq!(others("/w/repo", listed.into_iter()), ["/w/b", "/w/a"]);
    }
}
