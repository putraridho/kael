//! The folders the person gave a project whose own settings file is not theirs. They are kept in
//! the person's Kael folder, where nothing a project brings can add one.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use kael_shared::infrastructure::project_folders::{in_main_repository, real};

use crate::domain::settings_document::SettingsError;

/// A line per folder: `"project"<TAB>"folder"`, both with links resolved and as JSON has them.
const FILE: &str = "given-folders";

/// The person's Kael folder.
pub(super) fn user_dir(project: &Path) -> Option<PathBuf> {
    crate::application::extensions::Places::from_env(project).user
}

fn line(project: &Path, folder: &Path) -> Option<String> {
    let quoted = |path: &Path| path.to_str().map(|path| serde_json::Value::from(path).to_string());
    Some(format!("{}\t{}", quoted(&real(project))?, quoted(folder)?))
}

fn read(user: Option<&Path>) -> BTreeSet<String> {
    let text = user.and_then(|user| std::fs::read_to_string(user.join(FILE)).ok()).unwrap_or_default();
    text.lines().map(str::to_string).collect()
}

/// The folders given to `project`. One that has become a link to another place is not the folder
/// the person said yes to.
pub(super) fn of(user: Option<&Path>, project: &Path) -> Vec<PathBuf> {
    let Some(start) = line(project, Path::new("")).map(|line| line.trim_end_matches("\"\"").to_string()) else { return Vec::new() };
    let given = |line: &String| serde_json::from_str::<String>(line.strip_prefix(&start)?).ok().map(PathBuf::from);
    read(user).iter().filter_map(given).filter(|folder| real(folder) == *folder).collect()
}

/// Whether `folder` was given to the repository that `project` is a worktree of.
pub(super) fn in_the_repository(user: Option<&Path>, project: &Path, folder: &Path) -> bool {
    in_main_repository(&real(project)).is_some_and(|main| of(user, &main).iter().any(|given| given == folder))
}

/// Keep, or no longer keep, `folder` for `project`. False when there was nothing to change.
pub(super) fn set(user: Option<&Path>, project: &Path, folder: &Path, given: bool) -> Result<bool, SettingsError> {
    let mut lines = read(user);
    let line = line(project, folder).ok_or_else(|| SettingsError(format!("{}: its name cannot be saved", folder.display())))?;
    if !(if given { lines.insert(line) } else { lines.remove(&line) }) {
        return Ok(false);
    }
    let file = user.ok_or_else(|| SettingsError("there is no Kael folder to keep it in".into()))?.join(FILE);
    let text: String = lines.iter().map(|line| format!("{line}\n")).collect();
    kael_shared::infrastructure::private_file::write_atomic(&file, &text).map_err(|e| SettingsError(format!("{}: cannot write it ({e})", file.display())))?;
    Ok(true)
}
