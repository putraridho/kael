//! The files of a plugin: whether two copies are the same.

use std::fs::{read_dir, read_link, File};
use std::io::Read;
use std::path::{Path, PathBuf};

use kael_shared::domain::sha256;

/// The packages that Claude Code puts in a copy that lists them for npm or Bun.
/// <https://code.claude.com/docs/en/plugins/loading.md>
const PACKAGES: &str = "node_modules";
const LISTS: [&str; 3] = ["bun.lock", "npm-shrinkwrap.json", "package-lock.json"];

pub(super) fn has_packages(folder: &Path) -> bool {
    folder.join("package.json").is_file() && LISTS.iter().any(|list| folder.join(list).is_file())
}

/// Whether each file of `read` is in `installed` as it was. What an installer adds doesn't count,
/// as what a plugin runs is compared by itself, nor does a link that it left out.
/// FOUND with codex 0.180.0 (2026-12-25): it copies no links.
pub(super) fn is_same(read: &Path, installed: &Path) -> bool {
    let (Ok(read), Ok(installed)) = (read.canonicalize(), installed.canonicalize()) else { return false };
    let its_own = has_packages(&read);
    read == installed || is_in(&read, &installed, &read, &|name| name == ".git" || its_own && name == PACKAGES, 0)
}

/// `root`: the plugin that `read` is in, which a link in it can lead to. Git keeps no empty folders,
/// so one in `read` is that of another repository, whose files weren't read.
fn is_in(read: &Path, installed: &Path, root: &Path, left_out: &dyn Fn(&str) -> bool, deep: usize) -> bool {
    const DEEPEST: usize = 64;
    let (Some(entries), true) = (entries(read), deep < DEEPEST) else { return false };
    if entries.is_empty() {
        return self::entries(installed).is_none_or(|others| others.is_empty());
    }
    entries.iter().filter(|entry| !entry.file_name().is_some_and(|name| left_out(&name.to_string_lossy()))).all(|one| {
        let Some(name) = one.file_name() else { return false };
        let other = installed.join(name);
        if one.is_symlink() {
            let is_missing = other.symlink_metadata().is_err();
            let is_as_it_was = read_link(one).ok().is_some_and(|to| read_link(&other).ok() == Some(to));
            let to = one.canonicalize().ok().filter(|to| to.starts_with(root));
            return is_missing || is_as_it_was || to.is_some_and(|to| if to.is_dir() { is_in(&to, &other, root, left_out, deep + 1) } else { is_the_file(&to, &other) });
        }
        if one.is_dir() { is_in(one, &other, root, left_out, deep + 1) } else { is_the_file(one, &other) }
    })
}

/// What is in a folder; `None` when it can't be read.
fn entries(folder: &Path) -> Option<Vec<PathBuf>> {
    let mut found = read_dir(folder).ok()?.map(|entry| entry.map(|entry| entry.path())).collect::<Result<Vec<_>, _>>().ok()?;
    found.sort();
    Some(found)
}

fn is_the_file(one: &Path, other: &Path) -> bool {
    let plain = |file: &Path| File::open(file).ok().filter(|file| file.metadata().is_ok_and(|about| about.is_file()));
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

fn of_file(file: &Path) -> Option<String> {
    let (mut file, mut mark) = (File::open(file).ok()?, String::new());
    loop {
        let part = part(&mut file)?;
        if part.is_empty() {
            return Some(mark);
        }
        mark = sha256::hex(&[mark.as_bytes(), &part].concat());
    }
}

/// A mark of every file in `folder`, without its history.
pub(super) fn mark(folder: &Path) -> String {
    let mut lines = Vec::new();
    let mut left = vec![folder.to_path_buf()];
    while let Some(at) = left.pop() {
        for one in entries(&at).unwrap_or_default().into_iter().filter(|one| !one.ends_with(".git")) {
            let what = match () {
                () if one.is_symlink() => format!("to {:?}", read_link(&one).ok()),
                () if one.is_dir() => {
                    left.push(one.clone());
                    "folder".into()
                }
                () => of_file(&one).unwrap_or_default(),
            };
            lines.push(format!("{:?} {what}", one.strip_prefix(folder).unwrap_or(&one)));
        }
    }
    sha256::hex(lines.join("\n").as_bytes())
}
