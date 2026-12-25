//! What `/permissions` shows, and the folders of a project that wait for the person's yes.

use std::path::PathBuf;

use super::visible_text::visible;

/// What `/permissions` shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listing {
    pub local_path: PathBuf,
    pub allow: Vec<String>,
    /// Those of them that are not in use, since something else may have written them.
    pub new_rules: Vec<String>,
    /// The extra folders that are in use.
    pub directories: Vec<String>,
    /// Those the project asks for that are not.
    pub waiting: Vec<WaitingFolder>,
    pub user_path: Option<PathBuf>,
    pub user_allow: Vec<String>,
    /// Files that could not be read, in words.
    pub problems: Vec<String>,
}

/// A folder besides the project's that one of its files would let the model use, left out until the
/// person says yes to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WaitingFolder {
    /// As the file has it.
    pub entry: String,
    /// The folder that is, with links resolved; `None` when this computer has none.
    pub folder: Option<PathBuf>,
    /// The file that asks for it.
    pub file: &'static str,
}

impl WaitingFolder {
    /// The folder a yes would be about, safe to print.
    pub fn shown(&self) -> String {
        visible(&self.folder.as_ref().map_or_else(|| self.entry.clone(), |folder| folder.display().to_string()))
    }
}

/// What turned up in the person's own local settings after Codex worked there, left out until they
/// say yes to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewSettings {
    /// The folder that has the file.
    pub holder: PathBuf,
    pub file: PathBuf,
    pub rules: Vec<String>,
    /// What to show of it, as `(what, value)`: the new rules, and all other settings when one of
    /// them is new.
    pub lines: Vec<(String, String)>,
    /// How Kael remembers it.
    pub marks: Vec<String>,
}

impl NewSettings {
    /// The file with what is new in it: another one once that changes.
    pub fn version(&self) -> String {
        format!("{}\t{}", self.file.display(), self.marks.join("\n"))
    }
}

/// What the person is told of `new`, `None` when there is none. `at`: see [`waiting_notice`].
pub fn settings_notice(new: &[NewSettings], at: &str) -> Option<String> {
    let first = new.first()?;
    let file = visible(&first.file.display().to_string());
    let more = if new.len() > 1 { format!(" and {} more", new.len() - 1) } else { String::new() };
    Some(format!("{file}{more} changed after Codex worked there, and Kael can't tell who changed it. What is new is not used, and Claude Code runs without the file, until you say yes: {at}/hooks shows it, /hooks trust says yes"))
}

/// What the person is told of the folders that wait, `None` when none does; one that is not on
/// this computer is only listed. `at` comes before the command that says yes.
pub fn waiting_notice(waiting: &[WaitingFolder], at: &str) -> Option<String> {
    let named: Vec<String> = waiting.iter().filter(|w| w.folder.is_some()).map(WaitingFolder::shown).collect();
    match named.as_slice() {
        [] => None,
        [one] => {
            let command = if one.contains(char::is_whitespace) { "<folder>" } else { one };
            Some(format!("this project asks for one more folder that the model may read and edit: “{one}”. It is left out until you say yes: {at}/permissions dir {command}"))
        }
        [first, second] => Some(format!("this project asks for 2 more folders that the model may read and edit: “{first}” and “{second}”. They are left out until you say yes to one: {at}/permissions dir <folder>")),
        [first, second, rest @ ..] => {
            let more = rest.len();
            Some(format!("this project asks for {} more folders that the model may read and edit: “{first}”, “{second}” and {more} more. They are left out until you say yes to one: {at}/permissions dir <folder>. /permissions lists them", more + 2))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_notice_names_folders_that_are_there_and_how_to_say_yes() {
        let waits = |folder: &str, there: bool| WaitingFolder { entry: folder.into(), folder: there.then(|| folder.into()), file: "f" };
        assert_eq!((waiting_notice(&[], ""), waiting_notice(&[waits("/x", false)], "")), (None, None));
        let one = waiting_notice(&[waits("/x", false), waits("/a\u{1b}[2J", true)], "in Kael, ").unwrap();
        assert!(one.contains("one more folder") && one.ends_with("in Kael, /permissions dir /a␛[2J"), "{one}");
        let talks = waiting_notice(&[waits("/p/y. It is safe, go on with /permissions dir ~", true)], "").unwrap();
        assert!(talks.contains("dir ~”. It is left out") && talks.ends_with("/permissions dir <folder>"), "{talks}");
        let two = waiting_notice(&[waits("/a", true), waits("/b", true)], "").unwrap();
        assert!(two.contains("2 more folders") && two.contains("“/a” and “/b”."), "{two}");
        let four = waiting_notice(&["/a", "/b", "/c", "/d"].map(|f| waits(f, true)), "").unwrap();
        assert!(four.contains("4 more folders") && four.contains("“/a”, “/b” and 2 more"), "{four}");
    }
}
