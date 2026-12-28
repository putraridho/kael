//! Creating, diffing and removing real worktrees.

#[cfg(unix)]
use std::path::{ Path, PathBuf };

use super::{ run_git, temp_dir, temp_repo };
use crate::application::ports::Worktrees;
use crate::domain::file_patch::patch_paths;
use crate::infrastructure::git_worktrees::GitWorktrees;

#[test]
fn real_worktrees_are_isolated_and_diff_includes_new_files() {
    let repo = temp_repo();
    let wt = GitWorktrees::new(&repo, temp_dir("wt-root")).unwrap();
    let (a, b) = (wt.create("wa").unwrap().path, wt.create("wb").unwrap().path);
    assert_ne!(a, b);
    std::fs::write(a.join("f.txt"), "a\nB-from-a\nc\nd\ne\n").unwrap();
    std::fs::write(b.join("new.txt"), "hello\n").unwrap();
    assert_eq!(
        std::fs::read_to_string(b.join("f.txt")).unwrap(),
        "a\nb\nc\nd\ne\n",
        "b does not see a's edit"
    );
    assert!(!a.join("new.txt").exists(), "a does not see b's file");
    assert_eq!(
        std::fs::read_to_string(repo.join("f.txt")).unwrap(),
        "a\nb\nc\nd\ne\n",
        "the main tree is untouched"
    );
    let (da, db) = (wt.diff(&a).unwrap(), wt.diff(&b).unwrap());
    assert_eq!(patch_paths(&da), ["f.txt"]);
    assert_eq!(patch_paths(&db), ["new.txt"]);
    wt.remove(&a).unwrap();
    assert!(!a.exists() && b.exists());
}

#[test]
fn the_last_change_is_the_newest_changed_or_new_file_and_none_before_any() {
    let repo = temp_repo();
    let wt = GitWorktrees::new(&repo, temp_dir("wt-root")).unwrap();
    let path = wt.create("wl").unwrap().path;
    assert_eq!(wt.last_change_ms(&path), None, "nothing changed yet");
    std::fs::write(path.join("new.txt"), "hello\n").unwrap();
    let written = std::fs::metadata(path.join("new.txt")).unwrap().modified().unwrap();
    let ms = written.duration_since(std::time::UNIX_EPOCH).unwrap().as_millis() as u64;
    assert_eq!(wt.last_change_ms(&path), Some(ms));
    assert!(wt.diff(&path).is_ok() && wt.last_change_ms(&path).is_some(), "a staged change still counts");
}

#[test]
fn worktrees_need_a_git_repository() {
    let not_a_repo = temp_dir("plain");
    let err = GitWorktrees::new(&not_a_repo, temp_dir("root")).err().expect("not a repository");
    assert!(format!("{err:#}").contains("not inside a git repository"));
}

#[test]
fn a_real_checkout_that_is_gone_is_cleaned_by_remove_and_prune() {
    let repo = temp_repo();
    let root = temp_dir("wt-root");
    let wt = GitWorktrees::new(&repo, root.clone()).unwrap();
    let (gone, kept) = (wt.create("wgone").unwrap().path, wt.create("wkept").unwrap().path);
    std::fs::remove_dir_all(&gone).unwrap();
    assert!(
        run_git(&repo, &["worktree", "list"]).contains("wgone"),
        "git still lists the vanished checkout"
    );
    wt.prune(&repo).unwrap();
    let list = run_git(&repo, &["worktree", "list"]);
    assert!(!list.contains("wgone") && list.contains("wkept"), "{list}");
    let stray = root.join("wstray");
    std::fs::create_dir_all(&stray).unwrap();
    wt.remove(&stray).unwrap();
    assert!(!stray.exists());
    let outside = temp_dir("outside");
    assert!(wt.remove(&outside).is_err() && outside.exists(), "never deletes outside its root");
    wt.remove(&kept).unwrap();
}

#[cfg(unix)]
#[test]
fn installed_dependencies_are_linked_in_and_kept_out_of_the_diff() {
    let repo = temp_dir("repo");
    kael_testkit::git_repo::init_with_commit(
        &repo,
        &[(".gitignore", "node_modules/\n.venv/\n"), ("packages/a/index.js", "main a\n"), ("packages/b/index.js", "b\n")]
    );
    let put = |rel: &str| {
        let p = repo.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, "dep\n").unwrap();
    };
    put("node_modules/pkg/index.js");
    put("node_modules/.vite/cache.json");
    put("node_modules/.tmp/tsconfig.tsbuildinfo");
    put(".venv/bin/python");
    std::fs::create_dir_all(repo.join("node_modules/@s")).unwrap();
    std::os::unix::fs::symlink("../../packages/a", repo.join("node_modules/@s/a")).unwrap();
    std::os::unix::fs::symlink(repo.join("packages/a"), repo.join("node_modules/absolute-a")).unwrap();
    std::fs::create_dir_all(repo.join("packages/b/node_modules")).unwrap();
    std::os::unix::fs::symlink("../../../node_modules/pkg", repo.join("packages/b/node_modules/pkg")).unwrap();
    std::os::unix::fs::symlink("../../a", repo.join("packages/b/node_modules/a")).unwrap();

    let wt = GitWorktrees::new(&repo, temp_dir("wt-root")).unwrap();
    let w = wt.create("wdeps").unwrap().path;
    let is_link = |p: &std::path::Path| std::fs::symlink_metadata(p).unwrap().file_type().is_symlink();
    assert!(!is_link(&w.join("node_modules")), "node_modules is the worker's own folder");
    assert!(is_link(&w.join("node_modules/pkg")));
    assert_eq!(std::fs::read_to_string(w.join("packages/b/node_modules/pkg/index.js")).unwrap(), "dep\n");
    std::fs::write(w.join("packages/a/index.js"), "worker a\n").unwrap();
    assert_eq!(
        std::fs::read_to_string(w.join("node_modules/@s/a/index.js")).unwrap(),
        "worker a\n",
        "a workspace package resolves to the worker's copy, not the main tree's"
    );
    assert_eq!(std::fs::read_to_string(w.join("packages/b/node_modules/a/index.js")).unwrap(), "worker a\n");
    assert_eq!(std::fs::read_to_string(w.join("node_modules/absolute-a/index.js")).unwrap(), "worker a\n");
    assert!(!w.join("node_modules/.vite").exists() && !w.join("node_modules/.tmp").exists(), "written entries are not shared");
    assert!(!w.join(".venv").exists(), "a virtual environment is not linked: an editable install would point at the main tree");
    std::fs::create_dir_all(w.join("node_modules/.vite")).unwrap();
    std::fs::write(w.join("node_modules/.vite/cache.json"), "worker\n").unwrap();
    assert_eq!(std::fs::read_to_string(repo.join("node_modules/.vite/cache.json")).unwrap(), "dep\n");
    std::fs::write(w.join("new.txt"), "hello\n").unwrap();
    let mut paths = patch_paths(&wt.diff(&w).unwrap());
    paths.sort();
    assert_eq!(paths, ["new.txt", "packages/a/index.js"]);
    wt.remove(&w).unwrap();
    assert!(!w.exists());
    assert!(repo.join("node_modules/pkg/index.js").exists(), "removing the worktree keeps the main tree's dependencies");
    assert_eq!(std::fs::read_to_string(repo.join("packages/a/index.js")).unwrap(), "main a\n");
}

#[test]
fn links_are_kept_out_of_the_diff_even_without_an_ignore_rule_for_them() {
    let repo = temp_dir("repo");
    kael_testkit::git_repo::init_with_commit(&repo, &[("f.txt", "x\n")]);
    std::fs::write(repo.join(".gitignore"), "node_modules/\n").unwrap();
    std::fs::create_dir_all(repo.join("node_modules/pkg")).unwrap();
    let wt = GitWorktrees::new(&repo, temp_dir("wt-root")).unwrap();
    let w = wt.create("wnoignore").unwrap().path;
    assert!(w.join("node_modules/pkg").exists(), "the main tree's untracked .gitignore is not in the worktree");
    std::fs::write(w.join("f.txt"), "y\n").unwrap();
    assert_eq!(patch_paths(&wt.diff(&w).unwrap()), ["f.txt"]);
}

#[test]
fn a_repository_without_dependencies_gets_a_plain_worktree() {
    let repo = temp_repo();
    let wt = GitWorktrees::new(&repo, temp_dir("wt-root")).unwrap();
    let w = wt.create("wplain").unwrap().path;
    assert!(!w.join("node_modules").exists());
    std::fs::write(w.join("f.txt"), "changed\n").unwrap();
    assert_eq!(patch_paths(&wt.diff(&w).unwrap()), ["f.txt"]);
}

#[test]
fn a_node_modules_tracked_in_head_is_left_alone_and_never_deleted_by_the_diff() {
    let repo = temp_dir("repo");
    kael_testkit::git_repo::init_with_commit(&repo, &[("f.txt", "x\n"), ("node_modules/pkg/index.js", "tracked\n")]);
    std::fs::write(repo.join(".gitignore"), "node_modules/\n").unwrap();
    run_git(&repo, &["rm", "-r", "-q", "--cached", "node_modules"]);
    let wt = GitWorktrees::new(&repo, temp_dir("wt-root")).unwrap();
    let w = wt.create("wtracked").unwrap().path;
    std::fs::write(w.join("f.txt"), "y\n").unwrap();
    assert_eq!(patch_paths(&wt.diff(&w).unwrap()), ["f.txt"], "the patch must not delete the tracked packages");
}

/// Workers start from the working tree, where `apps` is a plain folder, so the checkout of `HEAD`
/// a worker gets when that snapshot cannot be made is built by hand here.
#[cfg(unix)]
#[test]
fn nothing_is_made_outside_the_worktree_through_a_symlinked_folder_in_head() {
    let outside = temp_dir("outside");
    std::fs::create_dir_all(outside.join("web")).unwrap();
    let repo = temp_dir("repo");
    kael_testkit::git_repo::init_with_commit(&repo, &[("f.txt", "x\n")]);
    std::os::unix::fs::symlink(&outside, repo.join("apps")).unwrap();
    run_git(&repo, &["add", "apps"]);
    run_git(&repo, &["-c", "user.name=Test", "-c", "user.email=test@example.com", "commit", "-q", "-m", "apps link"]);
    run_git(&repo, &["rm", "-q", "--cached", "apps"]);
    std::fs::remove_file(repo.join("apps")).unwrap();
    std::fs::create_dir_all(repo.join("apps/web/node_modules/pkg")).unwrap();
    std::fs::write(repo.join(".gitignore"), "node_modules/\n").unwrap();
    let w = temp_dir("wt-root").join("wlinkedparent");
    std::fs::create_dir_all(w.parent().unwrap()).unwrap();
    run_git(&repo, &["worktree", "add", "--detach", &w.to_string_lossy(), "HEAD"]);
    super::super::dependencies::setup(&repo, &w);
    assert!(std::fs::symlink_metadata(w.join("apps")).unwrap().file_type().is_symlink());
    assert!(!outside.join("web/node_modules").exists(), "no folder is made in the link's target");
}

#[test]
fn a_copy_holds_the_workers_changes_and_nothing_done_in_it_reaches_the_worker() {
    let repo = temp_repo();
    let w = GitWorktrees::new(&repo, temp_dir("trees")).unwrap();
    let built = w.create("w1").unwrap().path;
    std::fs::write(built.join("f.txt"), "a\nB\nc\nd\ne\n").unwrap();
    std::fs::write(built.join("new.bin"), [0u8, 159, 146, 150]).unwrap();
    std::fs::write(repo.join("f.txt"), "the person's own edit\n").unwrap();
    let made = w.diff(&built).unwrap();

    let copy = w.copy("w2", &built).unwrap().path;
    assert_eq!(std::fs::read_to_string(copy.join("f.txt")).unwrap(), "a\nB\nc\nd\ne\n");
    assert_eq!(std::fs::read(copy.join("new.bin")).unwrap(), [0u8, 159, 146, 150]);
    assert_eq!(w.diff(&copy).unwrap(), made, "the reviewer sees exactly what would merge");

    std::fs::write(copy.join("f.txt"), "broken on purpose\n").unwrap();
    std::fs::remove_file(copy.join("new.bin")).unwrap();
    assert_eq!(w.diff(&built).unwrap(), made);
    w.remove(&copy).unwrap();
    assert!(!copy.exists() && built.is_dir());
    assert_eq!(std::fs::read_to_string(repo.join("f.txt")).unwrap(), "the person's own edit\n");

    let empty = w.create("w3").unwrap().path;
    let copy = w.copy("w4", &empty).unwrap().path;
    assert!(w.diff(&copy).unwrap().trim().is_empty(), "nothing changed, nothing to carry over");
}

/// Git reads the notes of all worktrees when it makes one, and fails on those of one that it is
/// making at that moment: "failed to read .git/worktrees/<id>/commondir: Success". Here they are whole
/// only once a git has read them half written, however long it takes to come to that.
#[cfg(unix)]
fn while_git_makes_another_one(repo: &Path) -> PathBuf {
    let other = repo.join(".git/worktrees/other");
    std::fs::create_dir_all(&other).unwrap();
    std::fs::write(other.join("gitdir"), format!("{}\n", temp_dir("other").join(".git").display())).unwrap();
    std::fs::write(other.join("HEAD"), run_git(repo, &["rev-parse", "HEAD"])).unwrap();
    std::fs::write(other.join("whole"), "../..\n").unwrap();
    let notes = other.join("commondir");
    assert!(std::process::Command::new("mkfifo").arg(&notes).status().unwrap().success());
    let its = notes.clone();
    std::thread::spawn(move || {
        let _read_as_empty = std::fs::File::options().write(true).open(&its).unwrap();
        std::fs::rename(other.join("whole"), its).unwrap();
    });
    notes
}

#[cfg(unix)]
#[test]
fn a_worktree_is_made_also_while_git_makes_another_one() {
    let repo = temp_repo();
    let trees = GitWorktrees::new(&repo, temp_dir("wt-root")).unwrap();
    let notes = while_git_makes_another_one(&repo);
    assert!(trees.create("w1").unwrap().path.join("f.txt").is_file());
    assert!(notes.is_file(), "a git read them half written");
}

#[cfg(unix)]
#[test]
fn a_worktree_is_copied_also_while_git_makes_another_one() {
    let repo = temp_repo();
    let trees = GitWorktrees::new(&repo, temp_dir("wt-root")).unwrap();
    let built = trees.create("w1").unwrap().path;
    std::fs::write(built.join("new.txt"), "hello\n").unwrap();
    let notes = while_git_makes_another_one(&repo);
    assert!(trees.copy("w2", &built).unwrap().path.join("new.txt").is_file());
    assert!(notes.is_file(), "a git read them half written");
}
