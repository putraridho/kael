//! The names of the user's folders from before and after the rename to Kael, and the pure
//! rules for choosing between them; [`crate::application::kael_paths`] asks the disk. A project
//! keeps its own files in `.kael/`, or in `.jev/` when only that older folder exists: a team may
//! have committed `.jev/` to its repository, so it is read where it is and never moved.

use std::path::{Path, PathBuf};

/// The project folder's name after the rename.
pub const PROJECT_FOLDER: &str = ".kael";
/// The project folder's name before the rename, still read in projects that have it.
pub const OLD_PROJECT_FOLDER: &str = ".jev";
/// The state folder's name after the rename (sessions, logs, the audit log).
pub const STATE_FOLDER: &str = "kael";
/// The state folder's name before the rename.
pub const OLD_STATE_FOLDER: &str = "jev-router";
/// The config folder's name after the rename (extensions, skills, hooks, keybindings).
pub const CONFIG_FOLDER: &str = "kael";
/// The config folder's name before the rename.
pub const OLD_CONFIG_FOLDER: &str = "jev-code";
/// The older config folder that held only the keybindings file.
pub const OLD_KEYBINDINGS_FOLDER: &str = "jev-router";

/// The name of the folder a project keeps its files in: `.jev` when only that older one
/// exists, else `.kael`. New files go here.
pub fn project_folder_name_with(project: &Path, exists: &dyn Fn(&Path) -> bool) -> &'static str {
    if !exists(&project.join(PROJECT_FOLDER)) && exists(&project.join(OLD_PROJECT_FOLDER)) {
        OLD_PROJECT_FOLDER
    } else {
        PROJECT_FOLDER
    }
}

/// The file at `rel` in the project's folder, for reading: `.kael/<rel>` when it exists, else
/// `.jev/<rel>` when that exists, else where a new one would go. Looking file by file keeps a
/// committed `.jev/team.json` in force after someone adds a `.kael/`.
pub fn project_file_with(project: &Path, rel: &str, exists: &dyn Fn(&Path) -> bool) -> PathBuf {
    let kael = project.join(PROJECT_FOLDER).join(rel);
    let jev = project.join(OLD_PROJECT_FOLDER).join(rel);
    if exists(&kael) {
        kael
    } else if exists(&jev) {
        jev
    } else {
        project.join(project_folder_name_with(project, exists)).join(rel)
    }
}

/// `<project>/.kael/<rel>` and `<project>/.jev/<rel>`, the Kael one first, for listings that
/// read every file in a folder (skills, commands, recipes). Either may be missing.
pub fn project_dirs(project: &Path, rel: &str) -> [PathBuf; 2] {
    [project.join(PROJECT_FOLDER).join(rel), project.join(OLD_PROJECT_FOLDER).join(rel)]
}

/// The base of the per-user state folder: `$XDG_STATE_HOME`, else `~/.local/state`.
pub fn state_base(xdg: Option<String>, home: Option<String>) -> Option<PathBuf> {
    match xdg.filter(|s| !s.is_empty()) {
        Some(x) => Some(PathBuf::from(x)),
        None => Some(PathBuf::from(home.filter(|h| !h.is_empty())?).join(".local").join("state")),
    }
}

/// The base of the per-user config folder: `$XDG_CONFIG_HOME`, else `~/.config`.
pub fn config_base(xdg: Option<String>, home: Option<String>) -> Option<PathBuf> {
    match xdg.filter(|s| !s.is_empty()) {
        Some(x) => Some(PathBuf::from(x)),
        None => Some(PathBuf::from(home.filter(|h| !h.is_empty())?).join(".config")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn only(paths: &'static [&'static str]) -> impl Fn(&Path) -> bool {
        move |p: &Path| paths.iter().any(|q| p == Path::new(q))
    }

    #[test]
    fn a_new_project_gets_kael_and_an_old_one_keeps_jev() {
        let p = Path::new("/p");
        assert_eq!(project_folder_name_with(p, &only(&[])), ".kael");
        assert_eq!(project_folder_name_with(p, &only(&["/p/.jev"])), ".jev");
        assert_eq!(project_folder_name_with(p, &only(&["/p/.kael"])), ".kael");
        assert_eq!(project_folder_name_with(p, &only(&["/p/.jev", "/p/.kael"])), ".kael");
    }

    #[test]
    fn a_file_is_read_from_kael_first_then_jev() {
        let p = Path::new("/p");
        let both = only(&["/p/.jev", "/p/.kael", "/p/.jev/team.json", "/p/.kael/checks"]);
        assert_eq!(project_file_with(p, "team.json", &both), PathBuf::from("/p/.jev/team.json"), "a committed .jev file stays in force");
        assert_eq!(project_file_with(p, "checks", &both), PathBuf::from("/p/.kael/checks"));
        assert_eq!(project_file_with(p, "routing.rules", &both), PathBuf::from("/p/.kael/routing.rules"));
        assert_eq!(project_file_with(p, "routing.rules", &only(&["/p/.jev"])), PathBuf::from("/p/.jev/routing.rules"));
        assert_eq!(project_file_with(p, "routing.rules", &only(&[])), PathBuf::from("/p/.kael/routing.rules"));
    }

    #[test]
    fn listings_read_both_folders_kael_first() {
        assert_eq!(project_dirs(Path::new("/p"), "skills"), [PathBuf::from("/p/.kael/skills"), PathBuf::from("/p/.jev/skills")]);
    }

    #[test]
    fn bases_follow_xdg_then_home() {
        assert_eq!(state_base(Some("/x".into()), Some("/h".into())), Some(PathBuf::from("/x")));
        assert_eq!(state_base(Some(String::new()), Some("/h".into())), Some(PathBuf::from("/h/.local/state")));
        assert_eq!(state_base(None, None), None);
        assert_eq!(config_base(None, Some("/h".into())), Some(PathBuf::from("/h/.config")));
        assert_eq!(config_base(None, Some(String::new())), None);
    }
}
