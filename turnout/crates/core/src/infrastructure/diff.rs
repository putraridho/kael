//! The diff of the files a session changed, read from git in the session's folder.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use kael_embed::no_repo_programs;

use crate::domain::diff::{parse_unified, DiffLine, FileDiff, LineKind, Unshown};
use crate::domain::paths::{in_full, relative};

/// What git says about the folder's changes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Diffs {
    /// What git has to say about them.
    Files {
        /// The diff of each changed file, in the order asked.
        changed: Vec<FileDiff>,
        /// The files that lie outside the folder's repository, relative to the folder: git knows nothing of
        /// them, and no commit here has them.
        outside: Vec<String>,
    },
    /// The folder isn't in a git repository, so only the counts are known.
    NotGit,
    /// Git couldn't read the changes, so only the counts are known.
    Unread,
}

/// A new file larger than this is named, not read.
const LARGEST_NEW: u64 = 1_000_000;

/// How a diff is asked for: with no program of the person's or the repository's in it, every file
/// under its own name, and as [`parse_unified`] reads it whatever git's settings say.
const DIFF: [&str; 10] = [
    "diff",
    "--no-color",
    "--no-ext-diff",
    "--no-textconv",
    "--no-renames",
    "--submodule=short",
    "--ignore-submodules=dirty",
    "--src-prefix=a/",
    "--dst-prefix=b/",
    "-U3",
];

/// Git in `folder`, run without the programs its repository may name: a file edit the person
/// allowed must not become a command they did not.
struct Git<'a> {
    folder: &'a str,
    guard: Vec<String>,
}

impl<'a> Git<'a> {
    fn new(folder: &'a str) -> Self {
        Self { folder, guard: no_repo_programs(Path::new(folder)) }
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut git = Command::new("git");
        git.args(["--literal-pathspecs", "-C", self.folder])
            .args(&self.guard)
            .args(["-c", "core.quotePath=false", "-c", "diff.relative=false"])
            .args(args);
        git
    }

    fn run(&self, args: &[&str]) -> std::io::Result<Output> {
        self.command(args).output()
    }

    /// What `args` print, when git did them.
    fn says(&self, args: &[&str]) -> Option<String> {
        let out = self.run(args).ok().filter(|out| out.status.success())?;
        Some(String::from_utf8_lossy(&out.stdout).into_owned())
    }

    /// The top of the repository, as the folder's own path names it: git itself names it with
    /// every link on the way followed. `None` outside a repository.
    fn top(&self) -> Option<PathBuf> {
        let said = self.says(&["rev-parse", "--show-toplevel", "--show-prefix"])?;
        let mut lines = said.lines();
        let real = Path::new(lines.next()?);
        let depth = Path::new(lines.next().unwrap_or_default()).components().count();
        let named = Path::new(self.folder).ancestors().nth(depth);
        let same = |p: &&Path| matches!((p.canonicalize(), real.canonicalize()), (Ok(a), Ok(b)) if a == b);
        Some(named.filter(same).unwrap_or(real).to_path_buf())
    }
}

/// `paths`, which git named from the top of the repository, in full; `None` outside one.
pub fn from_the_top<'p>(folder: &str, paths: impl Iterator<Item = &'p str>) -> Option<Vec<String>> {
    let top = Git::new(folder).top()?;
    Some(paths.map(|p| top.join(p).to_string_lossy().into_owned()).collect())
}

/// The diff, against the last commit, of `paths` (absolute or relative to `folder`). Files
/// that git doesn't track yet come back whole, as added lines; a tracked file that is as it was
/// committed has no diff and is left out, and so is a file outside the repository that is gone.
/// A file that was moved is one that is gone and one that is new.
pub fn diffs(folder: &str, paths: &[String]) -> Diffs {
    let git = Git::new(folder);
    let Some(top) = git.top() else { return Diffs::NotGit };
    // Git refuses every path when one lies outside the repository, so those go apart first.
    let (rel, mut outside): (Vec<String>, Vec<String>) = paths
        .iter()
        .map(|p| relative(folder, p))
        .partition(|p| lies_in(&top, &Path::new(folder).join(p)));
    outside.retain(|p| Path::new(folder).join(p).is_file());
    // One file may be asked for under two names, and git names it from the top, which the folder
    // may be below: each is known by where it really is.
    let mut asked: HashMap<PathBuf, &String> = HashMap::new();
    let mut rel_once = Vec::with_capacity(rel.len());
    for path in &rel {
        if let std::collections::hash_map::Entry::Vacant(new) = asked.entry(real_place(&in_full(folder, path))) {
            new.insert(path);
            rel_once.push(path.clone());
        }
    }
    let as_asked = |named: &str| {
        let full = top.join(named);
        let known = asked.get(&real_place(&full)).map(|p| (*p).clone());
        known.unwrap_or_else(|| relative(folder, &full.to_string_lossy()))
    };
    let mut found: Vec<FileDiff> = Vec::new();
    let mut known: HashSet<String> = HashSet::new();
    // Some at a time: a command line holds only so much.
    for some in rel_once.chunks(200) {
        let some = || some.iter().map(String::as_str);
        let args: Vec<&str> = DIFF.into_iter().chain(["HEAD", "--"]).chain(some()).collect();
        match git.says(&args) {
            Some(text) => {
                let ask: Vec<&str> = ["ls-files", "-z", "--full-name", "--"].into_iter().chain(some()).collect();
                // Unknown which files git tracks: call none of them new.
                let Some(names) = git.says(&ask) else { return Diffs::Unread };
                found.extend(parse_unified(&text).into_iter().map(|f| FileDiff { path: as_asked(&f.path), ..f }));
                known.extend(names.split('\0').filter(|p| !p.is_empty()).map(as_asked));
            }
            // Before the first commit there is nothing to compare with, and every file is new.
            None if git
                .run(&["rev-parse", "-q", "--verify", "HEAD"])
                .is_ok_and(|out| !out.status.success()) => {}
            None => return Diffs::Unread,
        }
    }
    known.extend(found.iter().map(|f| f.path.clone()));
    for path in rel_once.iter().filter(|p| !known.contains(*p)) {
        let full = Path::new(folder).join(path);
        let there = full.symlink_metadata().ok().filter(|m| !m.is_dir());
        let Some(size) = there.map(|m| m.len()) else { continue };
        let as_new = |f: FileDiff| FileDiff { path: path.clone(), new_file: true, ..f };
        // Git would look at what a link leads to.
        if let Ok(to) = full.read_link() {
            let text = to.to_string_lossy().into_owned();
            let line = DiffLine { kind: LineKind::Added, old: None, new: Some(1), text };
            found.push(as_new(FileDiff { added: 1, lines: vec![line], ..FileDiff::default() }));
            continue;
        }
        if size > LARGEST_NEW {
            found.push(as_new(FileDiff { unshown: Some(Unshown::Large(size)), ..FileDiff::default() }));
            continue;
        }
        let args: Vec<&str> = DIFF.into_iter().chain(["--no-index", "--", "/dev/null", path]).collect();
        // It says that the two differ, so not that it went well.
        if let Ok(out) = git.run(&args) {
            found.extend(parse_unified(&String::from_utf8_lossy(&out.stdout)).into_iter().map(as_new));
        }
    }
    Diffs::Files { changed: sorted(found, &rel_once), outside }
}

/// Whether git counts `file` to the repository at `top`: by the folder it is really in, for a
/// link on the way may lead out of it.
fn lies_in(top: &Path, file: &Path) -> bool {
    let real = |path: &Path| path.ancestors().find_map(|p| p.canonicalize().ok());
    match (top.canonicalize(), file.parent().and_then(real)) {
        (Ok(top), Some(folder)) => folder.starts_with(top),
        _ => true,
    }
}

/// `path` with every link on the way to it followed, but not one that it is itself. What isn't
/// there any more is under the nearest folder that is.
fn real_place(path: &Path) -> PathBuf {
    let folders = path.ancestors().skip(1);
    let real = folders.filter_map(|dir| Some(dir.canonicalize().ok()?.join(path.strip_prefix(dir).ok()?))).next();
    real.unwrap_or_else(|| path.to_path_buf())
}

/// `found` in the order the paths were asked.
fn sorted(mut found: Vec<FileDiff>, rel: &[String]) -> Vec<FileDiff> {
    let at: HashMap<&str, usize> = rel.iter().enumerate().map(|(i, p)| (p.as_str(), i)).collect();
    found.sort_by_key(|f| at.get(f.path.as_str()).copied().unwrap_or(usize::MAX));
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_outside_git_says_so() {
        let dir = std::env::temp_dir().join(format!("turnout-nogit-{}", std::process::id()));
        if std::fs::create_dir_all(&dir).is_err() {
            return;
        }
        let folder = dir.to_string_lossy().into_owned();
        // The temp dir may itself sit in a repository on some machines; only check when it doesn't.
        let inside = Command::new("git")
            .arg("-C")
            .arg(&folder)
            .args(["rev-parse", "--is-inside-work-tree"])
            .output();
        if !inside.is_ok_and(|o| o.status.success()) {
            assert_eq!(diffs(&folder, &["a.rs".into()]), Diffs::NotGit);
        }
        let _ = std::fs::remove_dir(&dir);
    }

    /// A fresh repository with `a.txt` and `b.txt` committed, or `None` where git can't run.
    fn repo(name: &str) -> Option<String> {
        let dir = std::env::temp_dir().join(format!("turnout-diff-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).ok()?;
        let folder = dir.to_string_lossy().into_owned();
        let git = |args: &[&str]| {
            Command::new("git")
                .arg("-C")
                .arg(&folder)
                .args(["-c", "user.email=t@t", "-c", "user.name=t"])
                .args(args)
                .output()
                .is_ok_and(|o| o.status.success())
        };
        std::fs::write(dir.join("a.txt"), "one\ntwo\nthree\n").ok()?;
        std::fs::write(dir.join("b.txt"), "same\n").ok()?;
        (git(&["init", "-q"]) && git(&["add", "."]) && git(&["commit", "-qm", "init"])).then_some(folder)
    }

    fn changed(folder: &str, asked: &[&str]) -> Vec<(String, bool, bool, u32, u32)> {
        let asked: Vec<String> = asked.iter().map(|p| (*p).to_owned()).collect();
        let Diffs::Files { changed, .. } = diffs(folder, &asked) else {
            panic!("the folder is a repository");
        };
        changed.into_iter().map(|f| (f.path, f.new_file, f.deleted, f.added, f.removed)).collect()
    }

    fn named(name: &str, new: bool, deleted: bool, added: u32, removed: u32) -> (String, bool, bool, u32, u32) {
        (name.to_owned(), new, deleted, added, removed)
    }

    #[test]
    fn a_folder_below_the_top_names_its_files_from_itself() {
        let Some(top) = repo("below") else { return };
        let git = |args: &[&str]| Command::new("git").arg("-C").arg(&top).args(args).output();
        let at = Path::new(&top);
        let _ = std::fs::create_dir_all(at.join("src/deep"));
        for file in ["src/main.rs", "src/same.rs", "src/deep/x.rs"] {
            let _ = std::fs::write(at.join(file), "one\n");
        }
        let _ = (git(&["add", "."]), git(&["-c", "user.email=t@t", "-c", "user.name=t", "commit", "-qm", "more"]));
        for file in ["src/main.rs", "src/deep/x.rs", "a.txt", "src/new.rs"] {
            let _ = std::fs::write(at.join(file), "two\n");
        }
        // Whatever the person's git is set to.
        let _ = (git(&["config", "diff.relative", "true"]), git(&["config", "diff.noprefix", "true"]));
        let above = format!("{top}/a.txt");
        let asked = ["main.rs", &above, "deep/x.rs", "same.rs", "../b.txt", "new.rs"];
        assert_eq!(
            changed(&format!("{top}/src"), &asked),
            [
                named("main.rs", false, false, 1, 1),
                named(&above, false, false, 0, 2),
                named("deep/x.rs", false, false, 1, 1),
                named("new.rs", true, false, 1, 0),
            ]
        );
        let _ = std::fs::remove_dir_all(&top);
    }

    #[cfg(unix)]
    #[test]
    fn a_file_reached_through_a_link_is_one_file() {
        let Some(top) = repo("linked") else { return };
        let at = Path::new(&top);
        let _ = std::fs::create_dir_all(at.join("src"));
        let _ = std::fs::write(at.join("src/a.rs"), "one\n");
        let git = |args: &[&str]| Command::new("git").arg("-C").arg(&top).args(args).output();
        let _ = (git(&["add", "."]), git(&["-c", "user.email=t@t", "-c", "user.name=t", "commit", "-qm", "more"]));
        let _ = std::fs::write(at.join("src/a.rs"), "two\n");
        let link = format!("{top}-link");
        let _ = std::fs::remove_file(&link);
        let _ = std::os::unix::fs::symlink(at.join("src"), &link);
        let asked = [format!("{link}/a.rs"), "./a.rs".to_owned(), format!("{top}/src/a.rs")];
        let asked: Vec<&str> = asked.iter().map(String::as_str).collect();
        assert_eq!(changed(&link, &asked), [named("a.rs", false, false, 1, 1)]);
        // Named as the person's folder is, not as git has it.
        let in_full = from_the_top(&format!("{top}-top/src"), ["src/a.rs"].into_iter());
        assert_eq!(in_full, None, "no such folder");
        let way = format!("{top}-top");
        let _ = std::fs::remove_file(&way);
        let _ = std::os::unix::fs::symlink(&top, &way);
        let in_full = from_the_top(&format!("{way}/src"), ["src/a.rs"].into_iter());
        assert_eq!(in_full, Some(vec![format!("{way}/src/a.rs")]));
        let _ = std::fs::remove_file(&way);
        // A new link shows where it leads, whatever is there.
        let _ = std::os::unix::fs::symlink("src", at.join("way"));
        assert_eq!(changed(&top, &["way"]), [named("way", true, false, 1, 0)]);
        let _ = std::fs::remove_file(&link);
        let _ = std::fs::remove_dir_all(&top);
    }

    #[test]
    fn a_moved_file_and_an_accented_one_are_all_there() {
        let Some(folder) = repo("moved") else { return };
        let at = Path::new(&folder);
        let git = |args: &[&str]| Command::new("git").arg("-C").arg(&folder).args(args).output();
        let _ = std::fs::write(at.join("caf\u{e9}.txt"), "one\n");
        let _ = std::fs::write(at.join("say \"hi\".txt"), "one\n");
        let _ = (git(&["add", "."]), git(&["-c", "user.email=t@t", "-c", "user.name=t", "commit", "-qm", "more"]));
        let _ = std::fs::write(at.join("caf\u{e9}.txt"), "two\n");
        let _ = std::fs::write(at.join("say \"hi\".txt"), "two\n");
        let _ = git(&["mv", "a.txt", "z.txt"]);
        assert_eq!(
            changed(&folder, &["a.txt", "z.txt", "caf\u{e9}.txt", "say \"hi\".txt"]),
            [
                named("a.txt", false, true, 0, 3),
                named("z.txt", true, false, 3, 0),
                named("caf\u{e9}.txt", false, false, 1, 1),
                named("say \"hi\".txt", false, false, 1, 1),
            ]
        );
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn files_with_no_lines_to_show_are_named() {
        let Some(folder) = repo("nolines") else { return };
        let at = Path::new(&folder);
        let _ = std::fs::write(at.join("a.txt"), [0u8, 1, 2, 0]);
        let _ = std::fs::write(at.join("empty.txt"), "");
        let _ = std::fs::write(at.join("big.log"), "x\n".repeat(600_000));
        let asked = ["a.txt".to_owned(), "empty.txt".to_owned(), "big.log".to_owned()];
        let Diffs::Files { changed, .. } = diffs(&folder, &asked) else {
            panic!("the folder is a repository");
        };
        let seen: Vec<_> = changed.iter().map(|f| (f.path.as_str(), f.new_file, f.unshown)).collect();
        let large = Some(Unshown::Large(1_200_000));
        assert_eq!(seen, [("a.txt", false, Some(Unshown::Binary)), ("empty.txt", true, None), ("big.log", true, large)]);
        let _ = std::fs::remove_dir_all(&folder);
    }

    /// `core.fsmonitor`, a filter and a diff driver each name a program git runs by itself.
    #[cfg(unix)]
    #[test]
    fn a_repositorys_own_programs_do_not_run() {
        let Some(folder) = repo("programs") else { return };
        let at = Path::new(&folder);
        let git = |args: &[&str]| Command::new("git").arg("-C").arg(&folder).args(args).output();
        let ran = format!("{folder}-ran");
        let _ = std::fs::remove_file(&ran);
        let program = format!("sh -c 'echo ran >> {ran}; cat'");
        for key in ["core.fsmonitor", "filter.x.clean", "diff.x.textconv", "diff.x.command", "diff.external"] {
            let _ = git(&["config", key, &program]);
        }
        let _ = std::fs::write(at.join(".gitattributes"), "*.txt filter=x diff=x\n");
        let _ = std::fs::write(at.join("a.txt"), "one\nTWO\nthree\n");
        let _ = std::fs::write(at.join("c.txt"), "new\n");
        let seen = changed(&folder, &["a.txt", "c.txt"]);
        assert_eq!(seen, [named("a.txt", false, false, 1, 1), named("c.txt", true, false, 1, 0)]);
        assert!(!Path::new(&ran).exists(), "a program ran");
        // Also where git itself is one that would not run them.
        let command = Git::new(&folder).command(&DIFF);
        let args: Vec<_> = command.get_args().map(|a| a.to_string_lossy().into_owned()).collect();
        let at = |arg: &str| args.iter().position(|a| a == arg);
        let ahead = ["core.fsmonitor=", "core.hooksPath=/dev/null", "filter.x.clean="];
        assert!(ahead.iter().all(|a| at(a).is_some() && at(a) < at("diff")), "{args:?}");
        assert!(["--no-ext-diff", "--no-textconv"].iter().all(|a| at(a) > at("diff")), "{args:?}");
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn only_files_git_does_not_track_are_new() {
        let Some(folder) = repo("new") else { return };
        let at = Path::new(&folder);
        let _ = std::fs::write(at.join("a.txt"), "one\nTWO\nthree\n");
        let _ = std::fs::write(at.join("c.txt"), "fresh\nfile\n");
        let asked = [format!("{folder}/a.txt"), "b.txt".to_owned(), "c.txt".to_owned()];
        let Diffs::Files { changed: files, .. } = diffs(&folder, &asked) else {
            panic!("the folder is a repository");
        };
        let seen: Vec<(&str, bool, u32, u32)> = files
            .iter()
            .map(|f| (f.path.as_str(), f.new_file, f.added, f.removed))
            .collect();
        // b.txt is tracked and as committed: not new, and no diff at all.
        assert_eq!(seen, [("a.txt", false, 1, 1), ("c.txt", true, 2, 0)]);
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn a_file_put_back_as_committed_drops_out() {
        let Some(folder) = repo("back") else { return };
        let at = Path::new(&folder);
        let _ = std::fs::write(at.join("a.txt"), "one\nTWO\nthree\n");
        let asked = ["a.txt".to_owned()];
        assert!(matches!(diffs(&folder, &asked), Diffs::Files { changed, .. } if changed.len() == 1));
        let _ = std::fs::write(at.join("a.txt"), "one\ntwo\nthree\n");
        assert_eq!(diffs(&folder, &asked), Diffs::Files { changed: vec![], outside: vec![] });
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn a_file_outside_the_repository_hides_none_of_the_ones_in_it() {
        let Some(folder) = repo("outside") else { return };
        let at = Path::new(&folder);
        let _ = std::fs::write(at.join("a.txt"), "one\nTWO\nthree\n");
        let _ = std::fs::write(at.join("c.txt"), "fresh\n");
        let note = format!("{folder}-note.md");
        let _ = std::fs::write(&note, "a note\n");
        let gone = format!("{folder}-gone.md");
        let asked = [note.clone(), "a.txt".to_owned(), gone, "c.txt".to_owned()];
        let Diffs::Files { changed, outside } = diffs(&folder, &asked) else {
            panic!("the folder is a repository");
        };
        let seen: Vec<&str> = changed.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(seen, ["a.txt", "c.txt"]);
        assert_eq!(outside, std::slice::from_ref(&note), "the one that is gone is left out");
        // Alone, it is still one that changed.
        let alone = diffs(&folder, std::slice::from_ref(&note));
        assert_eq!(alone, Diffs::Files { changed: vec![], outside: vec![note.clone()] });
        let _ = std::fs::remove_file(&note);
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[cfg(unix)]
    #[test]
    fn a_file_behind_a_link_out_of_the_repository_lies_outside() {
        let Some(folder) = repo("link") else { return };
        let at = Path::new(&folder);
        let docs = format!("{folder}-docs");
        let _ = std::fs::create_dir_all(&docs);
        let _ = std::os::unix::fs::symlink(&docs, at.join("docs"));
        let _ = std::fs::write(at.join("docs/note.md"), "a note\n");
        let _ = std::fs::write(at.join("a.txt"), "one\nTWO\nthree\n");
        // The folder itself may be reached through a link.
        let project = format!("{folder}-project");
        let _ = std::os::unix::fs::symlink(&folder, &project);
        let asked = [format!("{project}/docs/note.md"), format!("{project}/a.txt")];
        let Diffs::Files { changed, outside } = diffs(&project, &asked) else {
            panic!("the folder is a repository");
        };
        let seen: Vec<&str> = changed.iter().map(|f| f.path.as_str()).collect();
        assert_eq!((seen, outside), (vec!["a.txt"], vec!["docs/note.md".to_owned()]));
        for left in [&project, &docs] {
            let _ = std::fs::remove_file(left).or_else(|_| std::fs::remove_dir_all(left));
        }
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn changes_git_cannot_read_are_not_called_none() {
        let Some(folder) = repo("unread") else { return };
        let at = Path::new(&folder);
        let _ = std::fs::write(at.join("a.txt"), "one\nTWO\nthree\n");
        let _ = std::fs::write(at.join(".git/index"), "not an index");
        assert_eq!(diffs(&folder, &["a.txt".to_owned()]), Diffs::Unread);
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn before_the_first_commit_a_file_is_new() {
        let Some(folder) = repo("unborn") else { return };
        let at = Path::new(&folder);
        let _ = std::fs::remove_dir_all(at.join(".git"));
        let git = |args: &[&str]| Command::new("git").arg("-C").arg(&folder).args(args).output();
        let _ = (git(&["init", "-q"]), git(&["add", "b.txt"]));
        let Diffs::Files { changed, outside } = diffs(&folder, &["a.txt".to_owned(), "b.txt".to_owned()]) else {
            panic!("the folder is a repository");
        };
        let seen: Vec<(&str, bool)> = changed.iter().map(|f| (f.path.as_str(), f.new_file)).collect();
        assert_eq!((seen, outside.len()), (vec![("a.txt", true), ("b.txt", true)], 0), "also one that is added");
        let _ = std::fs::remove_dir_all(&folder);
    }
}
