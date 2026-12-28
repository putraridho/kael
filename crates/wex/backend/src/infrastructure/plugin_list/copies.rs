//! Whether a provider's copy of a plugin is the one that it was made from.

use std::fs::{read_dir, read_link, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::Instant;

use super::whole::{is_its_note, is_pythons, take_out};
use crate::infrastructure::mcp_list::Provider;

/// The packages that Claude Code puts in a copy that lists them for npm or Bun.
/// <https://code.claude.com/docs/en/plugins/loading.md>
const PACKAGES: &str = "node_modules";
const LISTS: [&str; 3] = ["bun.lock", "npm-shrinkwrap.json", "package-lock.json"];
const GITS: &str = ".git";
/// Where a manifest is that an installer can write for a plugin that has none. What it says is
/// compared by itself.
const MANIFESTS: [&str; 2] = [".claude-plugin", ".codex-plugin"];
/// Where Codex puts the skills that it makes of commands, and what stands over a command's text there.
/// FOUND with codex 0.180.0 (2026-12-26).
const MADE_OF_COMMANDS: &str = "migrated-command-skills";
const TEMPLATE: &str = "\n## Command Template\n";
const NO_TEXT: &str = "No command template body was found.";
const DEEPEST: usize = 64;
/// What of the files that Python keeps can differ. An installer can leave them out, and Python makes them
/// where a plugin is used.
#[derive(Clone, Copy, PartialEq)]
enum Pythons {
    /// The copy can lack those that were read.
    CanLack,
    /// The copy can have more than were read.
    CanHave,
    /// They say nothing.
    Any,
}

pub(in crate::infrastructure) fn has_packages(folder: &Path) -> bool {
    folder.join("package.json").is_file() && LISTS.iter().any(|list| folder.join(list).is_file())
}

/// Whether `installed` surely is the copy that `provider` makes of `read`: each file as it was, and
/// none besides, but for what the provider itself puts there. A link can be left out or followed.
/// FOUND with codex 0.180.0 (2026-12-25): it copies no links.
pub(in crate::infrastructure) fn is_copy(read: &Path, installed: &Path, provider: Provider, end: Instant) -> bool {
    is_one(read, installed, provider, Pythons::CanLack, end)
}

/// The same for a copy that was in use, where Python can have kept something: all of `read` is in
/// `installed`. Only for where a yes to `installed` is looked at by itself.
pub(in crate::infrastructure) fn is_copy_in_use(read: &Path, installed: &Path, provider: Provider, end: Instant) -> bool {
    is_one(read, installed, provider, Pythons::CanHave, end)
}

/// The same but for all that Python keeps. This is for whether there is something new, never for what a yes
/// covers.
pub(in crate::infrastructure) fn is_alike(read: &Path, installed: &Path, provider: Provider, end: Instant) -> bool {
    is_one(read, installed, provider, Pythons::Any, end)
}

/// Take what Python keeps out of `folder` where `approved` hasn't the same.
pub(super) fn take_out_new_pythons(folder: &Path, approved: &Path) {
    let (Ok(folder), Ok(approved)) = (folder.canonicalize(), approved.canonicalize()) else { return };
    let is_new = |file: &Path| file.strip_prefix(&folder).is_ok_and(|name| !is_the_file(file, &approved.join(name)));
    for file in below(&folder).unwrap_or_default().iter().filter(|file| is_pythons(file) && is_new(file)) {
        take_out(file);
    }
}

fn is_one(read: &Path, installed: &Path, provider: Provider, pythons: Pythons, end: Instant) -> bool {
    let (Ok(read), Ok(installed)) = (read.canonicalize(), installed.canonicalize()) else { return false };
    let has_packages = provider == Provider::Claude && has_packages(&read);
    read == installed || Comparing { read: &read, installed: &installed, provider, has_packages, pythons, end }.is_in(&read, &installed, 0)
}

/// The files that are others in `installed` than in `read`, or only in one of them, by their paths
/// below; `None` when they can't all be looked at. What Python keeps counts where it was read: it can run
/// in the place of its source.
pub(in crate::infrastructure) fn changed_files(read: &Path, installed: &Path, provider: Provider, end: Instant) -> Option<Vec<String>> {
    let (read, installed) = (read.canonicalize().ok()?, installed.canonicalize().ok()?);
    let comparing = Comparing { read: &read, installed: &installed, provider, has_packages: provider == Provider::Claude && has_packages(&read), pythons: Pythons::Any, end };
    let is_left_out = |root: &Path, one: &Path| {
        let first = one.strip_prefix(root).ok().and_then(|path| path.components().next()).map(|first| root.join(first));
        let is_only_there = root == installed && one.strip_prefix(root).is_ok_and(|path| read.join(path).symlink_metadata().is_err());
        is_pythons(one) && is_only_there || one.starts_with(made(root)) && comparing.makes_its_own_skills() || first.is_some_and(|first| first.ends_with(GITS) || comparing.has_packages && first.ends_with(PACKAGES) || root == installed && !read.join(first.file_name().unwrap_or_default()).exists() && comparing.is_the_providers(&first))
    };
    let of = |root: &Path| Some(below(root)?.into_iter().filter(|one| !is_left_out(root, one)).filter_map(|one| one.strip_prefix(root).ok().map(Path::to_path_buf)).collect::<Vec<_>>());
    let mut all = of(&read)?;
    all.extend(of(&installed)?);
    all.sort();
    all.dedup();
    all.retain(|path| Instant::now() >= end || !comparing.is_the_same(&read.join(path), &installed.join(path), 0));
    (Instant::now() < end).then(|| all.iter().map(|path| path.display().to_string()).collect())
}

struct Comparing<'a> {
    read: &'a Path,
    installed: &'a Path,
    provider: Provider,
    /// The provider gets its packages itself.
    has_packages: bool,
    pythons: Pythons,
    end: Instant,
}

impl Comparing<'_> {
    /// Git keeps no empty folders, so one in what was read is that of another repository, whose
    /// files weren't read.
    fn is_in(&self, read: &Path, installed: &Path, deep: usize) -> bool {
        let (Some(entries), true) = (entries(read), deep < DEEPEST && Instant::now() < self.end) else { return false };
        let is_left_out = |one: &Path| one.ends_with(GITS) || one == made(self.read) && self.makes_its_own_skills() || self.has_packages && one == self.read.join(PACKAGES) || is_pythons(one) && match self.pythons {
            Pythons::CanLack => one.file_name().is_some_and(|name| installed.join(name).symlink_metadata().is_err()),
            Pythons::CanHave => false,
            Pythons::Any => true,
        };
        let others = self::entries(installed).unwrap_or_default();
        let is_known = |other: &PathBuf| entries.iter().any(|one| one.file_name() == other.file_name());
        others.iter().all(|other| is_known(other) || self.is_the_providers(other))
            && entries.iter().filter(|one| !is_left_out(one)).all(|one| one.file_name().is_some_and(|name| self.is_the_same(one, &installed.join(name), deep)))
    }

    fn is_the_same(&self, one: &Path, other: &Path, deep: usize) -> bool {
        if one.is_symlink() {
            let is_missing = other.symlink_metadata().is_err();
            let is_as_it_was = read_link(one).ok().is_some_and(|to| read_link(other).ok() == Some(to));
            let to = one.canonicalize().ok().filter(|to| to.starts_with(self.read));
            return is_missing || is_as_it_was || to.is_some_and(|to| if to.is_dir() { self.is_in(&to, other, deep + 1) } else { is_the_file(&to, other) });
        }
        if one.is_dir() { self.is_in(one, other, deep + 1) } else { is_the_file(one, other) }
    }

    /// Whether what Codex has in its folder for the skills that it makes of commands is its own. It clears
    /// away what a plugin brings there.
    /// FOUND with codex 0.180.0 (2026-12-26).
    fn makes_its_own_skills(&self) -> bool {
        let its = made(self.installed);
        self.provider == Provider::Codex && (its.symlink_metadata().is_err() || !its.is_symlink() && self.are_made_of_commands(&its))
    }

    /// Whether all in `folder` are skills that Codex made of the commands that were read. A manifest can
    /// name those anywhere in the plugin.
    fn are_made_of_commands(&self, folder: &Path) -> bool {
        let text = |file: &Path| Some(file.symlink_metadata().is_ok_and(|about| about.is_file()).then(|| std::fs::read_to_string(file).ok())??.replace("\r\n", "\n"));
        let commands: Vec<String> = below(self.read).unwrap_or_default().iter().filter(|file| file.extension().is_some_and(|kind| kind.eq_ignore_ascii_case("md"))).filter_map(|file| text(file)).collect();
        let is_of = |command: &String, made: &str| body(command) == made || body(command).is_empty() && made == NO_TEXT;
        let is_one = |file: &PathBuf| text(file).filter(|_| file.ends_with("SKILL.md")).is_some_and(|skill| skill.match_indices(TEMPLATE).any(|(at, over)| commands.iter().any(|command| is_of(command, skill[at + over.len()..].trim()))));
        self.provider == Provider::Codex && below(folder).is_some_and(|files| files.iter().all(is_one))
    }

    /// Whether `other`, which wasn't read, is something that the provider puts in its copy, or
    /// nothing.
    fn is_the_providers(&self, other: &Path) -> bool {
        let can_be = |one: &Path| self.pythons != Pythons::CanLack && is_pythons(one);
        let is_empty = || can_be(other) || !other.is_symlink() && other.is_dir() && entries(other).is_some_and(|all| all.iter().all(|one| can_be(one)));
        if other == made(self.installed) && !other.is_symlink() {
            return self.are_made_of_commands(other);
        }
        if other.parent() != Some(self.installed) || other.is_symlink() {
            return is_empty();
        }
        let is = |name: &str| other.ends_with(name);
        let notes = || if other.is_dir() { entries(other).is_some_and(|all| all.iter().all(|one| is_its_note(self.provider, self.installed, one))) } else { is_its_note(self.provider, self.installed, other) };
        let is_a_manifest = |one: &Path| one.ends_with("plugin.json") && one.is_file() && !one.is_symlink();
        let is_a_manifest = || MANIFESTS.into_iter().any(is) && entries(other).is_some_and(|all| all.iter().all(|one| is_a_manifest(one) || one.ends_with(MADE_OF_COMMANDS) && self.are_made_of_commands(one)));
        is(GITS) || self.has_packages && is(PACKAGES) || notes() || is_a_manifest() || is_empty()
    }
}

/// The folder for the skills that Codex makes of commands in `plugin`.
pub(super) fn made(plugin: &Path) -> PathBuf {
    plugin.join(MANIFESTS[1]).join(MADE_OF_COMMANDS)
}

/// The text of a command, without what stands over it.
fn body(text: &str) -> &str {
    let rest = text.strip_prefix("---\n").and_then(|rest| Some(rest.split_once("\n---")?.1));
    rest.unwrap_or(text).trim()
}

/// The files below `folder`; `None` when they can't all be found.
fn below(folder: &Path) -> Option<Vec<PathBuf>> {
    let (mut left, mut files) = (vec![folder.to_path_buf()], Vec::new());
    while let Some(at) = left.pop() {
        let (folders, others): (Vec<_>, Vec<_>) = entries(&at)?.into_iter().partition(|one| one.is_dir() && !one.is_symlink());
        left.extend(folders);
        files.extend(others);
    }
    Some(files)
}

/// What is in a folder; `None` when it can't be read.
fn entries(folder: &Path) -> Option<Vec<PathBuf>> {
    read_dir(folder).ok()?.map(|entry| entry.map(|entry| entry.path())).collect::<Result<Vec<_>, _>>().ok()
}

fn is_the_file(one: &Path, other: &Path) -> bool {
    let plain = |file: &Path| file.metadata().is_ok_and(|about| about.is_file()).then(|| File::open(file).ok()).flatten();
    let (Some(mut one), Some(mut other)) = (plain(one), plain(other)) else { return false };
    loop {
        match (part(&mut one), part(&mut other)) {
            (Some(one), Some(other)) if one != other => return false,
            (Some(one), Some(_)) if one.is_empty() => return true,
            (Some(_), Some(_)) => {}
            _ => return false,
        }
    }
}

/// The next part of a file, which is empty at its end; `None` when it can't be read.
fn part(file: &mut File) -> Option<Vec<u8>> {
    let mut part = Vec::new();
    file.take(1 << 16).read_to_end(&mut part).ok()?;
    Some(part)
}
