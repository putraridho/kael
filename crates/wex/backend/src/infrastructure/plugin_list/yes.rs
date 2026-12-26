//! What the person said yes to in a plugin, kept in their Kael folder with a mark of
//! all that is in it, so that it waits again once that changes.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use kael_shared::infrastructure::project_folders::in_main_repository;
use kael_shared::infrastructure::settings_file;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::at_work::Left;
use super::whole::MARKED_NOW;
use super::{Files, Sources};
use crate::infrastructure::mcp_list::Provider;
use crate::infrastructure::mcp_project_servers::{folders_of_the_repository, real_dir};

/// `where<TAB>provider<TAB>"id"<TAB>mark of all of it`, a line for each yes. `where` is a
/// project's folder, or `*` for every project. The mark starts with [`WHILE_OFF`] where the person
/// had the plugin off themselves.
fn file(user: &Path) -> PathBuf {
    user.join("plugins-approved")
}

const EVERYWHERE: &str = "*";
/// A yes without it is none once the person has turned the plugin off.
const WHILE_OFF: &str = "off:";
/// The mark of what waits for a yes, whatever is in it.
const NOTHING: &str = "nothing";
/// The same, with why it waits.
const INSTEAD: &str = "instead:";

/// Stands where the AI's name does, for what [`keep_old_in_codex`] keeps.
const OLD_IN_CODEX: &str = "codex-hooks";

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
    /// It was for something else. Where only files are new that are called like those that Python
    /// keeps, these are named.
    Changed(Vec<PathBuf>),
    /// It came, or became another one, without a yes to anything of it.
    Unasked,
    /// It came in the place of another one.
    Instead(Instead),
}

/// What a plugin that waits is there for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(super) enum Instead {
    /// Its marketplace gave this one its name.
    Of(String),
    /// This one is gone or off since the last look, and nobody can tell what became of it.
    MaybeOf(String),
    /// This one needs it, and Claude Code got or turned on the two together.
    With(String),
    /// Claude Code installed it for another one, and nothing that is there now needs it.
    ByItself,
}

impl Instead {
    fn in_mark(mark: &str) -> Option<Self> {
        serde_json::from_str(mark.strip_prefix(INSTEAD)?).ok()
    }
}

/// Each yes ever given, so that two copies of a plugin, or two branches of a project, each keep
/// theirs.
type Given = BTreeSet<(String, String)>;

/// The yeses that count in a project.
#[derive(Debug, Clone, Default)]
pub struct Yeses {
    given: Given,
    /// The keys of those that only wait because a command was at work when they came: the file says nothing
    /// of them yet.
    at_work: BTreeSet<String>,
    /// Why the file can't be read, or not all of it: then nobody can tell which plugins had a yes.
    unread: Option<String>,
    /// The project's folder, that of its repository. A yes given in the repository holds in its
    /// worktrees too, where Kael's workers run.
    folders: Vec<String>,
    /// The folder that is worked in, for a plugin that lies in it: the same one below another
    /// folder of the repository has files of its own.
    here: Vec<String>,
}

fn key(at: &str, provider: Provider, id: &str) -> String {
    format!("{at}\t{}\t{}", provider.name(), Value::from(id))
}

fn key_of_old(id: &str) -> String {
    format!("{EVERYWHERE}\t{OLD_IN_CODEX}\t{}", Value::from(id))
}

/// Those in `text`, and the lines that are none.
fn read(text: &str) -> (Given, Vec<&str>) {
    let is_a_yes = |line: &&str| matches!(line.split('\t').collect::<Vec<_>>()[..], [at, _, id, mark] if (at == EVERYWHERE || Path::new(at).is_absolute()) && !mark.is_empty() && serde_json::from_str::<String>(id).is_ok());
    let (yeses, others): (Vec<&str>, Vec<&str>) = text.lines().filter(|line| !line.trim().is_empty()).partition(is_a_yes);
    (yeses.into_iter().filter_map(|line| line.rsplit_once('\t')).map(|(key, mark)| (key.to_string(), mark.to_string())).collect(), others)
}

/// The text of the file with the yeses; empty where there is none.
fn text_of(user: &Path) -> Result<String, String> {
    let file = file(user);
    match std::fs::read_to_string(&file) {
        Err(why) if why.kind() != std::io::ErrorKind::NotFound => Err(format!("{} can't be read: {why}", file.display())),
        text => Ok(text.unwrap_or_default().trim_start_matches('\u{feff}').into()),
    }
}

/// Whether this `mark` says only that the plugin waits.
fn only_waits(mark: &str) -> bool {
    mark == NOTHING || mark.starts_with(INSTEAD)
}

/// Whether the yes with this `key` counts for nothing: it is for a project's plugin, and from a Kael that
/// marked other things of one, so nobody can tell whether the plugin is still the same.
fn is_of_an_older_kael(key: &str, mark: &str) -> bool {
    !key.starts_with(&format!("{EVERYWHERE}\t")) && !mark.trim_start_matches(WHILE_OFF).starts_with(MARKED_NOW)
}

/// `folder` as the file has it, and the one in the main repository that it is a copy of.
fn spelled(folder: Option<PathBuf>) -> Vec<String> {
    let main = folder.as_deref().and_then(in_main_repository);
    let plain = |folder: PathBuf| folder.to_str().filter(|folder| !folder.contains(['\t', '\n', '\r'])).map(str::to_string);
    folder.into_iter().chain(main).filter_map(plain).collect()
}

impl Yeses {
    pub fn of(user: Option<&Path>, dir: &Path) -> Self {
        Self::beside(user, dir, &[])
    }

    /// `files`: those in which the Claude Code that counts here keeps what it has, see [`Left::all`].
    pub(super) fn beside(user: Option<&Path>, dir: &Path, files: &[PathBuf]) -> Self {
        let text = user.map_or_else(|| Ok(String::new()), text_of);
        let (given, others) = read(text.as_deref().unwrap_or_default());
        let has_others = user.filter(|_| !others.is_empty()).map(|user| format!("{} has lines in it that are no yes", file(user).display()));
        let mut given: Given = given.into_iter().filter(|(key, mark)| !is_of_an_older_kael(key, mark)).collect();
        let waits = user.map(|user| nobody_looked_at(user, files, &given)).unwrap_or_default();
        let at_work = waits.iter().filter(|(key, _)| !given.iter().any(|(known, _)| known == key)).map(|(key, _)| key.clone()).collect();
        given.extend(waits);
        Self { given, at_work, unread: text.err().or(has_others), folders: spelled(folders_of_the_repository(dir).pop()), here: spelled(Some(real_dir(dir))) }
    }

    /// Why nobody can tell all that the person said yes to.
    pub(in crate::infrastructure) fn unread(&self) -> Option<&str> {
        self.unread.as_deref()
    }

    /// The ids of the provider's plugins with a yes for all projects, or that wait for one, and whether
    /// they have one.
    pub(super) fn for_all(&self, provider: Provider) -> BTreeMap<String, bool> {
        let start = format!("{EVERYWHERE}\t{}\t", provider.name());
        let mut all = BTreeMap::new();
        for (id, mark) in self.given.iter().filter_map(|(known, mark)| Some((serde_json::from_str(known.strip_prefix(&start)?).ok()?, mark))) {
            *all.entry(id).or_default() |= !only_waits(mark);
        }
        all
    }

    /// The plugin with a yes for all projects that `id` came for, one after the other: `id` itself where it
    /// has one, or where nobody noted that.
    pub(super) fn first_of(&self, provider: Provider, id: &str) -> String {
        let mut names = vec![id.to_string()];
        let before = |id: &str| {
            let key = key(EVERYWHERE, provider, id);
            let mut marks = self.given.iter().filter(|(known, _)| *known == key).map(|(_, mark)| mark);
            marks.clone().all(|mark| only_waits(mark)).then(|| marks.find_map(|mark| Instead::in_mark(mark)))?
        };
        while let Some(Instead::Of(old) | Instead::MaybeOf(old) | Instead::With(old)) = before(&names[names.len() - 1]).filter(|_| names.len() < 20) {
            names.push(old);
        }
        names.pop().unwrap_or_default()
    }

    /// The project's folder.
    pub(super) fn folder(&self) -> Option<&str> {
        self.folders.first().map(String::as_str)
    }

    /// Whether the file says something of the plugin for all projects.
    pub(super) fn is_noted(&self, provider: Provider, id: &str) -> bool {
        let key = key(EVERYWHERE, provider, id);
        !self.at_work.contains(&key) && self.given.iter().any(|(known, _)| *known == key)
    }

    /// What a plugin that waits in all projects came for, where that is known.
    pub(super) fn came_for(&self, provider: Provider, id: &str) -> Option<Instead> {
        let key = key(EVERYWHERE, provider, id);
        self.given.iter().filter(|(known, _)| *known == key).find_map(|(_, mark)| Instead::in_mark(mark)).filter(|_| self.only_waits(provider, id))
    }

    /// Whether nobody said yes to a plugin that waits in all projects.
    pub(super) fn only_waits(&self, provider: Provider, id: &str) -> bool {
        self.for_all(provider).get(id) == Some(&false)
    }

    /// These, with those that wait: see [`keep_waiting`].
    pub(super) fn with_waiting(&self, waits: &[(Provider, String, Instead)]) -> Self {
        let mut all = self.clone();
        all.given.retain(|(known, _)| !(self.at_work.contains(known) && waits.iter().any(|(provider, id, _)| *known == key(EVERYWHERE, *provider, id))));
        wait(&mut all.given, waits);
        all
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
            return if self.unread.is_some() && given_for == For::Everywhere { Answer::Changed(Vec::new()) } else { Answer::Never };
        }
        let is_old = is_off && !self.given.iter().any(|(known, mark)| keys.contains(known) && mark.starts_with(WHILE_OFF));
        let now = files.and_then(Files::mark);
        let new = |given: &str| {
            let while_off = given.strip_prefix(WHILE_OFF);
            now.as_ref().filter(|_| while_off.is_some() || !is_off)?.more_than(while_off.unwrap_or(given))
        };
        let near = self.given.iter().filter(|(known, _)| keys.contains(known)).filter_map(|(key, given)| Some((key, given, new(given)?))).min_by_key(|(_, _, new)| new.len());
        match near {
            Some((key, given, new)) if new.is_empty() => Answer::Yes(Yes { key: key.clone(), mark: given.clone(), given_for, counts: keys }),
            _ if is_old => Answer::Never,
            None => {
                let marks = || self.given.iter().filter(|(known, _)| keys.contains(known)).map(|(_, mark)| mark.as_str());
                match marks().find_map(Instead::in_mark) {
                    _ if !marks().all(only_waits) => Answer::Changed(Vec::new()),
                    Some(instead) => Answer::Instead(instead),
                    None => Answer::Unasked,
                }
            }
            near => Answer::Changed(near.map(|(_, _, new)| new.into_iter().map(Path::to_path_buf).collect()).unwrap_or_default()),
        }
    }

    /// Whether the person said yes to a plugin with these files.
    pub(in crate::infrastructure) fn has(&self, given_for: For, provider: Provider, id: &str, files: &Files) -> bool {
        matches!(self.answer(given_for, provider, id, Some(files), false), Answer::Yes(_))
    }

    /// Whether there ever was a yes to a plugin of `provider`, for whichever project.
    pub(in crate::infrastructure) fn any_was_given(user: Option<&Path>, provider: Provider) -> bool {
        let Ok(text) = user.map_or_else(|| Ok(String::new()), text_of) else { return true };
        let (given, others) = read(&text);
        !others.is_empty() || given.iter().any(|(key, _)| key.split('\t').nth(1) == Some(provider.name()))
    }

    /// Whether there ever was a yes to the plugin.
    pub(in crate::infrastructure) fn was_given(&self, given_for: For, provider: Provider, id: &str) -> bool {
        let keys = self.keys(given_for, provider, id);
        self.unread.is_some() && given_for == For::Everywhere || self.given.iter().any(|(known, _)| keys.contains(known))
    }

    /// Codex's own yeses that are for what its plugin `id` was before, by the hook: see [`keep_old_in_codex`].
    pub(super) fn old_in_codex(&self, id: &str) -> Value {
        let key = key_of_old(id);
        self.given.iter().find(|(known, _)| *known == key).and_then(|(_, old)| serde_json::from_str(old).ok()).unwrap_or_default()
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

/// What waits for a yes because an AI got it or turned it on and Kael hasn't looked at it, but for what waits
/// in `given` already. One with a yes waits again once that is taken back. Where that Kael is gone, this is kept, so that what the person adds later is none of it.
fn nobody_looked_at(user: &Path, files: &[PathBuf], given: &Given) -> Given {
    let mut waits = Given::new();
    for left in Left::all(user, files) {
        let new = left.new.iter().map(|(provider, id)| key(EVERYWHERE, *provider, id)).filter(|key| !given.iter().any(|(known, mark)| known == key && only_waits(mark)));
        let new: Given = new.map(|key| (key, NOTHING.to_string())).collect();
        if left.is_over && (new.is_empty() || change(user, |given| given.extend(new.clone())).is_ok()) {
            left.done();
        }
        waits.extend(new);
    }
    waits
}

/// Change the yeses, also while another Kael does.
fn change(user: &Path, edit: impl FnOnce(&mut Given)) -> Result<(), String> {
    settings_file::update(&file(user), true, |text| {
        let (mut given, others) = read(text);
        edit(&mut given);
        Ok(given.iter().map(|(key, mark)| format!("{key}\t{mark}\n")).chain(others.iter().map(|line| format!("{line}\n"))).collect())
    })
}

pub fn keep(user: &Path, yes: &Yes) -> Result<(), String> {
    change(user, |given| given.extend([(yes.key.clone(), yes.mark.clone())]))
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
/// before. One that waited before its yes does so again: whether it does.
pub fn take_back(user: &Path, yes: &Yes) -> Result<bool, String> {
    let mut waits = false;
    change(user, |given| {
        given.retain(|(key, mark)| !yes.counts.contains(key) || only_waits(mark));
        waits = given.iter().any(|(key, _)| yes.counts.contains(key));
    })?;
    let is_at_work = || Left::all(user, &[]).iter().flat_map(|left| &left.new).any(|(provider, id)| yes.counts.contains(&key(EVERYWHERE, *provider, id)));
    Ok(waits || is_at_work())
}

/// Take back every yes for all projects to the plugin `id` of `provider`.
pub(in crate::infrastructure) fn forget(user: &Path, provider: Provider, id: &str) -> Result<(), String> {
    let key = key(EVERYWHERE, provider, id);
    change(user, |given| given.retain(|(known, _)| *known != key))
}

fn wait(given: &mut Given, waits: &[(Provider, String, Instead)]) {
    for (provider, id, instead) in waits {
        let key = key(EVERYWHERE, *provider, id);
        if let (false, Ok(mark)) = (given.iter().any(|(known, _)| *known == key), serde_json::to_string(instead)) {
            given.insert((key, format!("{INSTEAD}{mark}")));
        }
    }
}

/// Have each of those that has no yes yet wait for one, and keep why.
pub(super) fn keep_waiting(user: &Path, waits: &[(Provider, String, Instead)]) -> Result<(), String> {
    change(user, |given| wait(given, waits))
}

/// Keep the person's yes to a plugin that they just added, in the place of what [`expect`] kept.
pub(in crate::infrastructure) fn keep_only(user: &Path, yes: &Yes) -> Result<(), String> {
    change(user, |given| {
        given.retain(|(known, _)| *known != yes.key);
        given.insert((yes.key.clone(), yes.mark.clone()));
    })
}

/// Keep which of Codex's own yeses to the hooks of its plugin `id` are `old`, as [`super::yes_in_codex`] tells
/// them: the person's newest one didn't reach Codex. None is once it did.
pub(in crate::infrastructure) fn keep_old_in_codex(user: &Path, id: &str, old: &Map<String, Value>) -> Result<(), String> {
    let key = key_of_old(id);
    change(user, |given| {
        given.retain(|(known, _)| *known != key);
        if !old.is_empty() {
            given.insert((key.clone(), Value::from(old.clone()).to_string()));
        }
    })
}

/// Have the plugin `id`, which is not installed yet, wait for a yes once it is, whatever is in it.
pub(in crate::infrastructure) fn expect(user: &Path, provider: Provider, id: &str) -> Result<(), String> {
    forget(user, provider, id)?;
    change(user, |given| given.extend([(key(EVERYWHERE, provider, id), NOTHING.to_string())]))
}

/// The same for one of which the file says nothing yet.
pub(in crate::infrastructure) fn expect_unless_known(user: &Path, provider: Provider, id: &str) -> Result<(), String> {
    let key = key(EVERYWHERE, provider, id);
    change(user, |given| if !given.iter().any(|(known, _)| *known == key) { given.insert((key, NOTHING.to_string())); })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::infrastructure::plugin_list::Parts;
    use kael_testkit::temp_folder::Dir;

    #[test]
    fn a_projects_yes_from_an_older_kael_is_none() {
        let world = Dir::new();
        let (user, main) = (world.path().join("kael"), world.path().join("main"));
        std::fs::create_dir_all(main.join(".git")).unwrap();
        let mut files = Files { folder: main.clone(), parts: Parts::default(), whole: Default::default() };
        files.look_at_all(std::time::Instant::now() + std::time::Duration::from_secs(9));
        let yeses = || Yeses::of(Some(&user), &main);
        let answer = |given_for: For| yeses().answer(given_for, Provider::Claude, "p@m", Some(&files), false);
        for given_for in [For::ThisProject, For::Everywhere] {
            keep(&user, &Yes { mark: "ab12".into(), ..yeses().to(given_for, Provider::Claude, "p@m", Some(&files), false).unwrap() }).unwrap();
        }
        assert_eq!((answer(For::ThisProject), answer(For::Everywhere)), (Answer::Never, Answer::Changed(Vec::new())), "one for all projects would be on without it");
        keep(&user, &yeses().to(For::ThisProject, Provider::Claude, "p@m", Some(&files), true).unwrap()).unwrap();
        assert!(matches!(answer(For::ThisProject), Answer::Yes(_)));
    }

    #[test]
    fn a_plugin_that_is_expected_waits_whatever_was_said_of_it_before() {
        let world = Dir::new();
        let (user, main) = (world.path().join("kael"), world.path().join("main"));
        std::fs::create_dir_all(&main).unwrap();
        let mut files = Files { folder: main.clone(), parts: Parts::default(), whole: Default::default() };
        files.look_at_all(std::time::Instant::now() + std::time::Duration::from_secs(9));
        let yeses = || Yeses::of(Some(&user), &main);
        keep(&user, &yeses().to(For::Everywhere, Provider::Codex, "p@m", Some(&files), false).unwrap()).unwrap();
        assert!(yeses().has(For::Everywhere, Provider::Codex, "p@m", &files));
        expect(&user, Provider::Codex, "p@m").unwrap();
        assert!(!yeses().has(For::Everywhere, Provider::Codex, "p@m", &files) && yeses().was_given(For::Everywhere, Provider::Codex, "p@m"));
    }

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
