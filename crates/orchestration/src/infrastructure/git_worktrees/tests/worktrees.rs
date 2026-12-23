//! Creating, diffing and removing real worktrees.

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
    let wt = GitWorktrees::new(&repo, temp_dir("wt-root")).unwrap();
    let w = wt.create("wlinkedparent").unwrap().path;
    assert!(std::fs::symlink_metadata(w.join("apps")).unwrap().file_type().is_symlink());
    assert!(!outside.join("web/node_modules").exists(), "no folder is made in the link's target");
}

#[test]
fn a_reader_gets_the_files_as_they_are_now_and_only_its_own_changes_count() {
    let repo = temp_repo();
    std::fs::write(repo.join("gone.txt"), "old\n").unwrap();
    std::fs::write(repo.join(".gitignore"), "ignored.txt\n").unwrap();
    run_git(&repo, &["add", "-A"]);
    run_git(&repo, &["commit", "-qm", "more"]);
    std::fs::write(repo.join("f.txt"), "a\nEDITED\nc\nd\ne\n").unwrap();
    std::fs::remove_file(repo.join("gone.txt")).unwrap();
    std::fs::write(repo.join("staged.txt"), "staged\n").unwrap();
    run_git(&repo, &["add", "staged.txt"]);
    std::fs::create_dir(repo.join("odd [dir]")).unwrap();
    std::fs::write(repo.join("odd [dir]/new *.txt"), "new\n").unwrap();
    std::fs::write(repo.join("ignored.txt"), "secret\n").unwrap();
    std::fs::write(repo.join("huge.bin"), vec![0u8; (2 << 20) + 1]).unwrap();
    let before = run_git(&repo, &["status", "--porcelain"]);
    let wt = GitWorktrees::new(&repo, temp_dir("wt-root")).unwrap();
    let path = wt.create_for_reading("wr").unwrap().path;
    let read = |name: &str| std::fs::read_to_string(path.join(name)).ok();
    assert_eq!(read("f.txt").as_deref(), Some("a\nEDITED\nc\nd\ne\n"));
    assert_eq!((read("staged.txt").as_deref(), read("odd [dir]/new *.txt").as_deref()), (Some("staged\n"), Some("new\n")));
    assert!(!path.join("gone.txt").exists() && !path.join("ignored.txt").exists() && !path.join("huge.bin").exists());
    assert!(run_git(&path, &["diff"]).contains("+EDITED"), "git diff there shows the uncommitted edits");
    assert_eq!(wt.diff(&path).unwrap(), "", "what it was given is not its change");
    std::fs::write(path.join("made.txt"), "x\n").unwrap();
    assert_eq!(patch_paths(&wt.diff(&path).unwrap()), ["made.txt"]);
    assert_eq!(run_git(&repo, &["status", "--porcelain"]), before, "the main tree and its index are as they were");
    wt.remove(&path).unwrap();
}
