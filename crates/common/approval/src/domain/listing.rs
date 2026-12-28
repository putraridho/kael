//! What `/permissions` shows, and the folders of a project that wait for the person's yes.

use std::path::PathBuf;

use super::settings_document::LOCAL_SETTINGS;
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
    /// The folder that has the file that asks for it.
    pub holder: PathBuf,
    /// That file, from there.
    pub file: &'static str,
}

impl WaitingFolder {
    /// The folder a yes would be about, safe to print.
    pub fn shown(&self) -> String {
        visible(&self.folder.as_ref().map_or_else(|| self.entry.clone(), |folder| folder.display().to_string()))
    }
}

/// Why settings wait for a yes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WhyNew {
    /// The file was the project's when Kael saw it, or is in no repository.
    MayHaveComeWithTheProject,
    /// They turned up after Codex worked there.
    AfterCodex,
    /// The file is none that Kael reads.
    NotRead,
    /// Kael cannot remember that they wait, nor a yes to them.
    CannotBeKept,
}

/// What is in local settings that count as the person's but that something else may have written, left
/// out until they say yes to it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewSettings {
    /// The folder that has the file.
    pub holder: PathBuf,
    pub file: PathBuf,
    pub reason: WhyNew,
    /// Nobody can tell what it holds, or keep a yes, so there is nothing to say yes to.
    pub is_broken: bool,
    pub rules: Vec<String>,
    /// What to show of it, as `(what, value)`.
    pub lines: Vec<(String, String)>,
    /// How Kael remembers it.
    pub marks: Vec<String>,
    /// Entries that name a folder which is not on this computer.
    pub missing: Vec<String>,
}

impl NewSettings {
    /// Each thing that is new, by its file.
    pub fn each(&self) -> impl Iterator<Item = String> + '_ {
        let missing = self.missing.iter().map(|entry| format!("missing\t{entry}"));
        self.marks.iter().cloned().chain(missing).map(|each| format!("{}\t{each}", self.file.display()))
    }

    /// What there is to say of it, in words that end where the way to a yes comes.
    pub fn why(&self) -> String {
        format!("{} {}", visible(&self.file.display().to_string()), self.what())
    }

    /// [`NewSettings::why`] without the file, which goes before it.
    pub fn what(&self) -> &'static str {
        match self.reason {
            WhyNew::CannotBeKept => "is left out, and Claude Code runs without it, because Kael can't write to its state folder",
            WhyNew::NotRead => "is no regular file or is too large, so Kael can't tell what is in it, and Claude Code runs without it until you repair it",
            _ if self.is_broken => "is not valid JSON, so Claude Code runs without it until you repair it",
            WhyNew::MayHaveComeWithTheProject => "has settings that may have come with the project",
            WhyNew::AfterCodex => "has settings that Kael had not seen before Codex worked there, so it can't tell whose they are",
        }
    }
}

/// What the person is told of `new`, `None` when there is none. `at`: see [`waiting_notice`].
pub fn settings_notice(new: &[NewSettings], at: &str) -> Option<String> {
    let first = new.iter().find(|new| !new.is_broken).or(new.first())?;
    let more = if new.len() > 1 { format!(". {} more like it", new.len() - 1) } else { String::new() };
    Some(match first.is_broken {
        true => format!("{}{more}", first.why()),
        false => format!("{}{more}. They are not used, and Claude Code runs without the file, until you say yes or take them out: {at}/hooks shows them, /hooks trust says yes", first.why()),
    })
}

/// What the person is told of the folders that wait, `None` when none does; one that is not on
/// this computer is only listed. `at` comes before the command that says yes.
pub fn waiting_notice(waiting: &[WaitingFolder], at: &str) -> Option<String> {
    let named: Vec<String> = waiting.iter().filter(|w| w.folder.is_some()).map(WaitingFolder::shown).collect();
    let without = if waiting.iter().any(|w| w.file == LOCAL_SETTINGS) { format!(", and Claude Code runs without {LOCAL_SETTINGS} while a folder in it waits") } else { String::new() };
    match named.as_slice() {
        [] => None,
        [one] => {
            let command = if one.contains(char::is_whitespace) { "<folder>" } else { one };
            Some(format!("this project asks for one more folder that the model may read and edit: “{one}”. It is left out until you say yes{without}: {at}/permissions dir {command}"))
        }
        [first, second] => Some(format!("this project asks for 2 more folders that the model may read and edit: “{first}” and “{second}”. They are left out until you say yes to each{without}: {at}/permissions dir <folder>")),
        [first, second, rest @ ..] => {
            let more = rest.len();
            Some(format!("this project asks for {} more folders that the model may read and edit: “{first}”, “{second}” and {more} more. They are left out until you say yes to each{without}: {at}/permissions dir <folder>. /permissions lists them", more + 2))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_notice_names_folders_that_are_there_and_how_to_say_yes() {
        let waits = |folder: &str, there: bool| WaitingFolder { entry: folder.into(), folder: there.then(|| folder.into()), holder: "/p".into(), file: "f" };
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
