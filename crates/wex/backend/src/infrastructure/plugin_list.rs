//! Every plugin that a provider has, as `/plugins` lists it: one [`Listed`] for each name in one
//! place, with every provider that has it there, what the plugin holds and which of that the
//! provider leaves out. Only reads files: nothing of a plugin is started, and no provider is run.

use std::path::PathBuf;

use super::mcp_list::{Place, Provider};

mod asked;
mod at_work;
mod copies;
mod hooks_off;
mod left_out;
pub(in crate::infrastructure) mod market;
mod parts;
mod read;
mod renamed;
mod seen;
#[cfg(test)]
mod tests;
mod texts;
mod unpacked;
mod whole;
mod yes;

pub use parts::{Hook, Other, Parts, Program, Server, TextFile};
pub(in crate::infrastructure) use asked::{is_claudes_own, in_skills, is_fetched, is_one_place, surely_in_skills, switches, OF_GROKS_ORGANIZATION};
pub(in crate::infrastructure) use at_work::{AtWork, Change, Kind, Standing};
pub use asked::Sources;
pub(in crate::infrastructure) use copies::{changed_files, has_packages, is_alike, is_copy, is_copy_in_use};
pub use read::{read, Read};
pub(in crate::infrastructure) use read::LATE;
pub(in crate::infrastructure) use left_out::is_in_its_folder;
pub(in crate::infrastructure) use read::{has_no_hooks, hooks_for_codex, is_a_name_in_grok, is_in_codex, read_in, yes_in_codex};
pub(in crate::infrastructure) use seen::forget_what_was_read;
pub use texts::library;
pub use unpacked::Unpacked;
pub(in crate::infrastructure) use whole::{is_pythons, mark_of, sizes_of, take_out};
pub use whole::Whole;
pub use yes::{keep, take_back, For, Yes, Yeses};
pub(in crate::infrastructure) use yes::{expect, expect_unless_known, forget, keep_old_in_codex, keep_only, settle};

/// How a plugin stands with a provider.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    On,
    /// It is there, and nothing that Kael can read says whether it is on.
    Installed,
    Off,
    /// It, or a part of it, waits for the person: what for, and what to do.
    NeedsYes(String),
    /// It is on, and something else goes before it: what does.
    Unused(String),
    /// It can't work as it is.
    Broken(String),
}

/// Why Claude Code uses another copy than the one for all projects.
const THE_PROJECTS: &str = "this project has its own copy of it, and Claude Code takes that one here";
/// The same, where only the project has the plugin on.
const ONLY_THE_PROJECTS: &str = "this project has its own copy of it, and Claude Code takes that one here. In your other projects it is off";

/// What waits for the person's yes in a provider's copy of a plugin.
#[derive(Debug, Clone, PartialEq)]
pub struct Waits {
    pub why: Why,
    /// The yes to all that it runs now; `None` when Kael can't read all of that.
    pub yes: Option<Yes>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// A file of the project turns it on.
    Project,
    /// Something in it changed since the person said yes.
    Changed,
    /// It came while Kael did something with another plugin, or that changed it, and there never was a yes.
    Unasked,
    /// All that is new since the yes are files called like those that Python makes.
    Python,
    /// It takes a yes, and Kael can't read all that it runs.
    Unclear,
    /// It takes a yes, and its files aren't here yet.
    Away,
    /// It came in the place of one that the person said yes to, or can have.
    Renamed,
    /// Codex runs its hooks only after a yes.
    Hooks,
    /// Antigravity runs what a project brings, and nothing can hold it back.
    Unheld,
}

/// A hook as Codex's config names it, and its command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodexHook {
    pub key: String,
    pub command: String,
}

/// A provider's copy of a plugin.
#[derive(Debug, Clone, PartialEq)]
pub struct Held {
    pub provider: Provider,
    pub state: State,
    pub waits: Option<Waits>,
    /// The person's yes to it as it is.
    pub given: Option<Yes>,
    /// What the provider calls it: `name@marketplace` where it has one.
    pub id: String,
    /// The marketplace it came from.
    pub from: Option<String>,
    pub version: String,
    /// Its folder and what is in it, when its files are there.
    pub files: Option<Files>,
    /// The parts of it that this provider doesn't take, each in a few words.
    pub without: Vec<String>,
    /// Grok has no copy of its own: it loads Claude's.
    pub through_claude: bool,
    /// It comes from a marketplace that is a folder of this computer, so the person can have
    /// written it, with keys of theirs in it.
    pub is_from_here: bool,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Files {
    pub folder: PathBuf,
    pub parts: Parts,
    pub whole: Whole,
}

impl Held {
    /// Where it lies.
    pub(in crate::infrastructure) fn folder(&self) -> Option<&std::path::Path> {
        self.files.as_ref().map(|files| files.folder.as_path())
    }

    /// Whether it is for all projects, but this one has a copy of its own that goes before it.
    pub fn gives_way_here(&self) -> bool {
        matches!(&self.state, State::Unused(why) if why == THE_PROJECTS || why == ONLY_THE_PROJECTS)
    }

    /// [`Self::gives_way_here`], and it is off everywhere else.
    pub fn is_off_elsewhere(&self) -> bool {
        matches!(&self.state, State::Unused(why) if why == ONLY_THE_PROJECTS)
    }

    fn needs_you(&self) -> bool {
        matches!(self.state, State::NeedsYes(_)) || self.waits.is_some() && !matches!(self.state, State::Off | State::Broken(_))
    }

    pub fn can_have_a_yes(&self) -> bool {
        self.waits.as_ref().is_some_and(|waits| waits.yes.is_some())
    }

    /// The folder that the provider loads it from, where that is not a copy but one of the person's own.
    pub fn own_folder(&self) -> Option<&std::path::Path> {
        let is_its = self.provider == Provider::Claude && self.is_from_here && self.from.as_deref() != Some(crate::infrastructure::plugin_add::KAELS);
        self.folder().filter(|folder| is_its && !folder.to_string_lossy().replace('\\', "/").contains("/plugins/cache/"))
    }

    /// Whether Kael keeps it from the provider's turns.
    pub fn is_held_back(&self) -> bool {
        self.waits.as_ref().is_some_and(|waits| matches!(waits.why, Why::Project | Why::Changed | Why::Unasked | Why::Python | Why::Unclear | Why::Away | Why::Renamed))
    }
}

/// A plugin in one place.
#[derive(Debug, Clone, PartialEq)]
pub struct Listed {
    pub name: String,
    pub place: Place,
    pub description: String,
    /// In the order of [`Provider::ALL`], at most one for each provider; none for a pack of
    /// Kael's own, which works with all of them.
    pub held: Vec<Held>,
    /// What Kael knows of its own pack.
    pub pack: Option<Pack>,
}

/// A pack that Kael installed itself (`kael ext install`).
#[derive(Debug, Clone, PartialEq)]
pub struct Pack {
    pub version: String,
    pub files: Files,
    /// Its files that are not as they were installed.
    pub changed: Vec<String>,
}

impl Listed {
    pub fn by(&self, provider: Provider) -> Option<&Held> {
        self.held.iter().find(|held| held.provider == provider)
    }

    /// Whether something of it waits for the person. One that is off without them being asked
    /// doesn't, though they can still say yes to it.
    pub fn needs_you(&self) -> bool {
        self.held.iter().any(Held::needs_you)
    }

    /// The copies that a yes in Kael is for: those that wait, or those that are off when none
    /// waits.
    pub fn takes_a_yes(&self) -> Vec<&Held> {
        let waits = self.needs_you();
        self.held.iter().filter(|held| held.can_have_a_yes() && held.needs_you() == waits).collect()
    }

    /// The copies with a yes, which can be taken back.
    pub fn given(&self) -> Vec<&Held> {
        self.held.iter().filter(|held| held.given.is_some()).collect()
    }

    /// Whether a yes to it is all that has it on here: without one it is off again.
    pub fn is_on_by_a_yes(&self) -> bool {
        self.held.iter().any(|held| held.given.as_ref().is_some_and(|yes| yes.given_for == For::ThisProject))
    }
}
