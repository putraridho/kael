//! What the person said yes to in a plugin, kept in their Kael folder with a mark of
//! all that is in it, so that it waits again once that changes.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use kael_shared::infrastructure::project_folders::in_main_repository;
use kael_shared::infrastructure::settings_file;
use serde_json::Value;

use super::whole::Millis;
use super::{Files, Sources};
use crate::infrastructure::mcp_list::Provider;
use crate::infrastructure::mcp_project_servers::{folders_of_the_repository, real_dir};

/// `where<TAB>provider<TAB>"id"<TAB>mark of all of it`, a line for each yes. `where` is a
/// project's folder, or `*` for every project. The mark starts with [`WHILE_OFF`] where the person
/// had the plugin off themselves, and ends with `@` and when the yes was given.
fn file(user: &Path) -> PathBuf {
    user.join("plugins-approved")
}

const EVERYWHERE: &str = "*";
/// A yes without it is none once the person has turned the plugin off.
const WHILE_OFF: &str = "off:";

/// Whether the yes to a plugin is for one project, because its files turn the plugin on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum For {
    ThisProject,
    Everywhere,
}

/// A yes to a plugin as it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Yes {
    key: String,
    mark: String,
    pub given_for: For,
    /// Every key under which a yes to the plugin counts here.
    counts: Vec<String>,
}

impl Yes {
    /// The plugin with all that is in it: another one once that changes.
    pub fn version(&self) -> String {
        format!("{}\t{}", self.key, self.mark)
    }
}

/// What became of a yes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Answer {
    Never,
    Yes(Yes),
    /// It was for something else.
    Changed,
}

/// Each yes ever given, so that two copies of a plugin, or two branches of a project, each keep
/// theirs.
type Given = BTreeSet<(String, String)>;

/// The yeses that count in a project.
#[derive(Debug, Clone, Default)]
pub struct Yeses {
    given: Given,
    /// The project's folder, that of its repository. A yes given in the repository holds in its
    /// worktrees too, where Kael's workers run.
    folders: Vec<String>,
    /// The folder that is worked in, for a plugin that lies in it: the same one below another
    /// folder of the repository has files of its own.
    here: Vec<String>,
}

/// `mark` of a yes that is given now.
fn now(mark: &str) -> String {
    let since = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |since| since.as_millis());
    format!("{mark}@{since}")
}

/// The mark of a yes, and when it was given.
fn mark_and_time(given: &str) -> (&str, Option<Millis>) {
    given.rsplit_once('@').map_or((given, None), |(mark, at)| (mark, at.parse().ok()))
}

fn key(at: &str, provider: Provider, id: &str) -> String {
    format!("{at}\t{}\t{}", provider.name(), Value::from(id))
}

fn read(text: &str) -> Given {
    text.lines().filter_map(|line| line.rsplit_once('\t')).map(|(key, mark)| (key.to_string(), mark.to_string())).collect()
}

/// `folder` as the file has it, and the one in the main repository that it is a copy of.
fn spelled(folder: Option<PathBuf>) -> Vec<String> {
    let main = folder.as_deref().and_then(in_main_repository);
    let plain = |folder: PathBuf| folder.to_str().filter(|folder| !folder.contains(['\t', '\n', '\r'])).map(str::to_string);
    folder.into_iter().chain(main).filter_map(plain).collect()
}

impl Yeses {
    pub fn of(user: Option<&Path>, dir: &Path) -> Self {
        let given = user.and_then(|user| std::fs::read_to_string(file(user)).ok()).map(|text| read(&text)).unwrap_or_default();
        Self { given, folders: spelled(folders_of_the_repository(dir).pop()), here: spelled(Some(real_dir(dir))) }
    }

    /// Where a yes to the plugin can be kept. One that is a folder of the project itself has no
    /// marketplace in its id, or `skills-dir`.
    fn places(&self, given_for: For, id: &str) -> impl Iterator<Item = &str> {
        let lies_here = !id.contains('@') || id.ends_with("@skills-dir");
        let (folders, everywhere) = match given_for {
            For::ThisProject => (if lies_here { &self.here } else { &self.folders }.as_slice(), None),
            For::Everywhere => (&[][..], Some(EVERYWHERE)),
        };
        folders.iter().map(String::as_str).chain(everywhere)
    }

    fn keys(&self, given_for: For, provider: Provider, id: &str) -> Vec<String> {
        self.places(given_for, id).map(|at| key(at, provider, id)).collect()
    }

    /// `is_off`: the person turned the plugin off themselves, after which only a yes to one that
    /// was off counts, and only that one can have changed.
    pub(super) fn answer(&self, given_for: For, provider: Provider, id: &str, files: Option<&Files>, is_off: bool) -> Answer {
        let keys = self.keys(given_for, provider, id);
        if !self.given.iter().any(|(known, _)| keys.contains(known)) {
            return Answer::Never;
        }
        let is_old = is_off && !self.given.iter().any(|(known, mark)| keys.contains(known) && mark.starts_with(WHILE_OFF));
        let is_to_this = |given: &str| {
            let (mark, at) = mark_and_time(given);
            let while_off = mark.strip_prefix(WHILE_OFF);
            (while_off.is_some() || !is_off) && files.and_then(|files| files.mark_at(at)).is_some_and(|now| now == while_off.unwrap_or(mark))
        };
        match self.given.iter().find(|(known, given)| keys.contains(known) && is_to_this(given)) {
            Some((key, given)) => Answer::Yes(Yes { key: key.clone(), mark: mark_and_time(given).0.into(), given_for, counts: keys }),
            None if is_old => Answer::Never,
            None => Answer::Changed,
        }
    }

    /// Whether there ever was a yes to the plugin.
    pub(in crate::infrastructure) fn was_given(&self, given_for: For, provider: Provider, id: &str) -> bool {
        let keys = self.keys(given_for, provider, id);
        self.given.iter().any(|(known, _)| keys.contains(known))
    }

    /// The yes to a plugin with these files; `None` when it can't be told what it runs, or the
    /// folder's name cannot be kept.
    pub fn to(&self, given_for: For, provider: Provider, id: &str, files: Option<&Files>, is_off: bool) -> Option<Yes> {
        let mark = files?.mark()?;
        let counts = self.keys(given_for, provider, id);
        let key = counts.first()?.clone();
        Some(Yes { key, mark: format!("{}{mark}", if is_off { WHILE_OFF } else { "" }), given_for, counts })
    }

    /// The yeses given to a plugin of `provider` while it was off that is off no more: once the
    /// person turns it off again, that counts.
    fn outlived(&self, provider: Provider, is_off: impl Fn(&str) -> bool) -> Vec<(String, String)> {
        let given = self.given.iter().filter(|(_, mark)| mark.starts_with(WHILE_OFF));
        let ids = self.ids(provider).into_iter().filter(|id| !is_off(id)).collect::<Vec<_>>();
        let keys: Vec<String> = ids.iter().flat_map(|id| [For::ThisProject, For::Everywhere].map(|given_for| self.keys(given_for, provider, id))).flatten().collect();
        given.filter(|(key, _)| keys.contains(key)).cloned().collect()
    }

    /// The ids of the provider's plugins that ever got a yes that counts here.
    pub fn ids(&self, provider: Provider) -> BTreeSet<String> {
        let places = || self.folders.iter().chain(&self.here).map(String::as_str).chain([EVERYWHERE]);
        let id_in = |known: &String| places().find_map(|at| serde_json::from_str(known.strip_prefix(at)?.strip_prefix('\t')?.strip_prefix(provider.name())?.strip_prefix('\t')?).ok());
        self.given.iter().filter_map(|(known, _)| id_in(known)).collect()
    }
}

/// Change the yeses, also while another Kael does.
fn change(user: &Path, edit: impl FnOnce(&mut Given)) -> Result<(), String> {
    settings_file::update(&file(user), true, |text| {
        let mut given = read(text);
        edit(&mut given);
        Ok(given.iter().map(|(key, mark)| format!("{key}\t{mark}\n")).collect())
    })
}

pub fn keep(user: &Path, yes: &Yes) -> Result<(), String> {
    change(user, |given| given.extend([(yes.key.clone(), now(&yes.mark))]))
}

/// Make the yeses that a plugin got while it was off plain ones, where it is off no more.
pub(in crate::infrastructure) fn settle(from: &Sources) -> Result<(), String> {
    let (Some(user), true) = (&from.kael, from.yeses.given.iter().any(|(_, mark)| mark.starts_with(WHILE_OFF))) else { return Ok(()) };
    let (claudes, codexs) = (from.claudes(&[]), from.codexs());
    let mut old = from.yeses.outlived(Provider::Claude, |id| claudes.turned_off.contains(id));
    old.extend(from.yeses.outlived(Provider::Codex, |id| codexs.own.get(id) == Some(&false)));
    if old.is_empty() {
        return Ok(());
    }
    change(user, |given| {
        for yes in &old {
            if given.remove(yes) {
                given.insert((yes.0.clone(), yes.1.trim_start_matches(WHILE_OFF).into()));
            }
        }
    })
}

/// Take back every yes to the plugin of `yes` that counts where it does, also those to what it ran
/// before.
pub fn take_back(user: &Path, yes: &Yes) -> Result<(), String> {
    change(user, |given| given.retain(|(key, _)| !yes.counts.contains(key)))
}

/// Take back every yes for all projects to the plugin `id` of `provider`.
pub(in crate::infrastructure) fn forget(user: &Path, provider: Provider, id: &str) -> Result<(), String> {
    let key = key(EVERYWHERE, provider, id);
    change(user, |given| given.retain(|(known, _)| *known != key))
}

/// Keep the person's yes to a plugin that they just added, in the place of what [`expect`] kept.
pub(in crate::infrastructure) fn keep_only(user: &Path, yes: &Yes) -> Result<(), String> {
    change(user, |given| {
        given.retain(|(known, _)| *known != yes.key);
        given.insert((yes.key.clone(), now(&yes.mark)));
    })
}

/// Have the plugin `id`, which is not installed yet, wait for a yes once it is, whatever is in it.
pub(in crate::infrastructure) fn expect(user: &Path, provider: Provider, id: &str) -> Result<(), String> {
    forget(user, provider, id)?;
    change(user, |given| given.extend([(key(EVERYWHERE, provider, id), "nothing".to_string())]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::infrastructure::plugin_list::Parts;
    use kael_testkit::temp_folder::Dir;

    #[test]
    fn a_yes_taken_back_counts_nowhere_that_it_did() {
        let world = Dir::new();
        let (user, main, tree) = (world.path().join("kael"), world.path().join("main"), world.path().join("tree"));
        std::fs::create_dir_all(main.join(".git/worktrees/tree")).unwrap();
        std::fs::create_dir_all(&tree).unwrap();
        std::fs::write(tree.join(".git"), format!("gitdir: {}\n", main.join(".git/worktrees/tree").display())).unwrap();
        std::fs::write(main.join(".git/worktrees/tree/gitdir"), format!("{}\n", tree.join(".git").display())).unwrap();
        let mut files = Files { folder: main.clone(), parts: Parts::default(), whole: Default::default() };
        files.look_at_all(std::time::Instant::now() + std::time::Duration::from_secs(9));
        let answer = |dir: &Path| Yeses::of(Some(&user), dir).answer(For::ThisProject, Provider::Claude, "p@m", Some(&files), false);
        for dir in [&tree, &main] {
            keep(&user, &Yeses::of(Some(&user), dir).to(For::ThisProject, Provider::Claude, "p@m", Some(&files), false).unwrap()).unwrap();
        }
        let Answer::Yes(yes) = answer(&tree) else { panic!("there is none") };
        take_back(&user, &yes).unwrap();
        assert_eq!((answer(&tree), answer(&main)), (Answer::Never, Answer::Never));
        keep(&user, &Yeses::of(Some(&user), &main).to(For::ThisProject, Provider::Claude, "p@m", Some(&files), false).unwrap()).unwrap();
        let off = Yeses::of(Some(&user), &main).answer(For::ThisProject, Provider::Claude, "p@m", Some(&files), true);
        assert_eq!(off, Answer::Never, "the person turned it off, and nothing in it changed");
    }
}
