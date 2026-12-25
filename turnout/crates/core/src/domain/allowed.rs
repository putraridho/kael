//! What the person always allows, by the file it is kept in.

use std::path::{Component, Path};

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
    /// Whether this is what doesn't count of a file that does otherwise: it turned up there since
    /// Codex worked in the folder.
    pub turned_up: bool,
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

/// Folders at the top of a disk that hold the system, or everybody's files.
const SYSTEM: [&str; 24] = [
    "bin", "boot", "dev", "etc", "lib", "lib32", "lib64", "proc", "root", "run", "sbin", "sys", "usr", "var",
    "applications", "library", "system", "private", "windows", "program files", "program files (x86)", "programdata", "home", "users",
];

/// Why the AI had better not get all of `dir`, when it works in `project` and the person's home
/// folder is `home`: it would reach their keys, or programs that run by themselves.
pub fn too_broad(dir: &Path, project: &Path, home: Option<&Path>) -> Option<&'static str> {
    let names: Vec<String> = dir
        .components()
        .filter_map(|part| match part {
            Component::Normal(name) => Some(name.to_string_lossy().to_lowercase()),
            _ => None,
        })
        .collect();
    let in_home = home.is_some_and(|home| dir.starts_with(home));
    if names.is_empty() || project.starts_with(dir) || home.is_some_and(|home| home.starts_with(dir)) {
        return Some("it holds too much: your home folder, this project, or the whole disk. Pick a folder further in");
    }
    if names.iter().any(|name| name.starts_with('.')) {
        return Some("it is a hidden folder, where programs keep keys and settings");
    }
    // Where a Mac and Windows have programs keep theirs.
    let kept = |name: &String| matches!(name.as_str(), "library" | "appdata");
    if in_home && names.get(home.map_or(0, |home| home.components().filter(|part| matches!(part, Component::Normal(_))).count())).is_some_and(kept) {
        return Some("programs keep keys and settings there");
    }
    // A Mac has the system's own under "private", with the temporary and mounted folders.
    if names.first().is_some_and(|top| top == "private") && names.get(1).is_some_and(|name| name == "etc") {
        return Some("it belongs to the system");
    }
    let system = names.first().is_some_and(|top| SYSTEM.contains(&top.as_str()));
    let shared = matches!(names.first().map(String::as_str), Some("home" | "users" | "var" | "private")) && names.len() > 2;
    (system && !shared && !in_home).then_some("it belongs to the system")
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
            turned_up: false,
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
    fn a_folder_with_too_much_in_it_is_not_for_the_ai() {
        let broad = |dir: &str| too_broad(Path::new(dir), Path::new("/home/me/code/parser"), Some(Path::new("/home/me"))).is_some();
        for dir in ["/", "/home", "/home/me", "/home/me/code", "/home/me/.ssh", "/home/me/code/.git", "/etc", "/usr/local/bin", "/Users", "/var/lib", "/home/me/Library/Keychains", "/home/me/AppData/Roaming", "/private/etc/ssh"] {
            assert!(broad(dir), "{dir}");
        }
        for dir in ["/home/me/code/types", "/home/me/Documents", "/srv/data", "/tmp", "/tmp/x", "/mnt/work", "/Volumes/Work/x", "/var/folders/ab/t", "/private/tmp/x", "/home/me/code/library"] {
            assert!(!broad(dir), "{dir}");
        }
        assert!(!too_broad(Path::new("/root/code/types"), Path::new("/root/code/parser"), Some(Path::new("/root"))).is_some());
    }

    #[test]
    fn each_other_folder_is_named_once() {
        let listed = ["/w/repo/", "/w/b", "/w/a", "/w/b"];
        assert_eq!(others("/w/repo", listed.into_iter()), ["/w/b", "/w/a"]);
    }
}
