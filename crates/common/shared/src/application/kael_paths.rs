//! Finds the user's folders under their Kael names or the older jev ones
//! ([`crate::domain::kael_names`] holds the names and the rules), asking the disk. The state and
//! config folders in the home folder move to their Kael names at start-up, leaving a link at the
//! old name so an older version still finds them; a project's `.jev/` is read where it is.

use std::path::{Path, PathBuf};

use crate::domain::kael_names;

fn exists(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok()
}

/// The name of the folder a project keeps its files in: `.jev` when only that older one
/// exists, else `.kael` ([`kael_names::project_folder_name_with`]).
pub fn project_folder_name(project: &Path) -> &'static str {
    kael_names::project_folder_name_with(project, &exists)
}

/// `<project>/.kael`, or `<project>/.jev` when only that one exists. New files go here.
pub fn project_folder(project: &Path) -> PathBuf {
    project.join(project_folder_name(project))
}

/// The file at `rel` in the project's folder, for reading: `.kael/<rel>`, else `.jev/<rel>`,
/// else where a new one would go ([`kael_names::project_file_with`]).
pub fn project_file(project: &Path, rel: &str) -> PathBuf {
    kael_names::project_file_with(project, rel, &exists)
}

/// `<base>/<new>`, after moving `<base>/<old>` there when only the old folder exists. On Unix
/// the move leaves a link at the old name so an older version still finds the files. Where
/// the move cannot happen (Windows, where a link needs rights most people do not have, or a
/// failed rename), `<base>/<old>` is used where it is.
pub fn moved_folder(base: &Path, old: &str, new: &str) -> PathBuf {
    let (old_dir, new_dir) = (base.join(old), base.join(new));
    if exists(&new_dir) || !exists(&old_dir) {
        return new_dir;
    }
    if cfg!(not(unix)) {
        return old_dir;
    }
    match std::fs::rename(&old_dir, &new_dir) {
        Ok(()) => {
            #[cfg(unix)]
            let _ = std::os::unix::fs::symlink(new, &old_dir);
            new_dir
        }
        Err(_) if exists(&new_dir) => new_dir,
        Err(_) => old_dir,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_old_folder_moves_and_leaves_a_link() {
        let root = std::env::temp_dir().join(format!("kael-paths-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("jev-router")).unwrap();
        std::fs::write(root.join("jev-router/audit.jsonl"), "{}\n").unwrap();
        let dir = moved_folder(&root, "jev-router", "kael");
        if cfg!(unix) {
            assert_eq!(dir, root.join("kael"));
            assert_eq!(std::fs::read_to_string(root.join("kael/audit.jsonl")).unwrap(), "{}\n");
            assert_eq!(std::fs::read_link(root.join("jev-router")).unwrap(), PathBuf::from("kael"));
            assert_eq!(std::fs::read_to_string(root.join("jev-router/audit.jsonl")).unwrap(), "{}\n", "older versions still find it");
            assert_eq!(moved_folder(&root, "jev-router", "kael"), root.join("kael"), "a second start changes nothing");
        } else {
            assert_eq!(dir, root.join("jev-router"));
        }
        assert_eq!(moved_folder(&root, "nothing-here", "fresh"), root.join("fresh"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_project_with_only_jev_keeps_using_it() {
        let root = std::env::temp_dir().join(format!("kael-project-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join(".jev")).unwrap();
        std::fs::write(root.join(".jev/team.json"), "{}").unwrap();
        assert_eq!(project_folder(&root), root.join(".jev"));
        assert_eq!(project_file(&root, "team.json"), root.join(".jev/team.json"));
        std::fs::create_dir_all(root.join(".kael")).unwrap();
        assert_eq!(project_folder(&root), root.join(".kael"));
        assert_eq!(project_file(&root, "team.json"), root.join(".jev/team.json"), "the committed file stays in force");
        let _ = std::fs::remove_dir_all(&root);
    }
}
