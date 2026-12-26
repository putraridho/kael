//! Reading the files of a project that bring MCP servers, which anybody may have written.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use crate::infrastructure::mcp_new_server::without_comments;
use kael_shared::application::file_of_anybody;
pub(super) use kael_shared::infrastructure::project_folders::{in_main_repository, main_repositories, main_repository, plain, real, trusted_repository, up_to, upwards};

/// The largest file that is read. The servers go to a provider on its command line, which holds
/// little more than this for one argument.
const MOST_BYTES: u64 = 64 * 1024;

/// The same for a file of the person's own, or of a program they installed.
const MOST_OF_THEIRS: u64 = 64 * 1024 * 1024;

/// The text of a file that is not the project's; nothing when it is missing or cannot be read.
pub(in crate::infrastructure) fn own_text(path: &Path) -> Option<String> {
    text_up_to(path, MOST_OF_THEIRS).ok().flatten()
}

/// The text of a settings file, the project's or the person's `own`.
pub(in crate::infrastructure) fn settings_text(path: &Path, own: bool) -> Result<Option<String>, String> {
    text_up_to(path, if own { MOST_OF_THEIRS } else { MOST_BYTES })
}

/// The settings in a TOML or JSON file, see [`settings_text`]; `Ok(None)` when it is missing or
/// empty. Antigravity reads its file with comments and last commas.
pub(in crate::infrastructure) fn settings(path: &Path, own: bool) -> Result<Option<serde_json::Value>, String> {
    settings_up_to(path, if own { MOST_OF_THEIRS } else { MOST_BYTES })
}

/// [`settings`] of a file of `most` bytes at most.
pub(in crate::infrastructure) fn settings_up_to(path: &Path, most: u64) -> Result<Option<serde_json::Value>, String> {
    let Some(text) = text_up_to(path, most)?.filter(|text| !text.trim().is_empty()) else { return Ok(None) };
    let (config, kind) = if path.extension().is_some_and(|ext| ext == "toml") {
        (text.parse::<toml::Table>().ok().and_then(|table| serde_json::to_value(table).ok()), "TOML")
    } else {
        let antigravitys = path.file_name().is_some_and(|name| name == "mcp_config.json");
        let text = if antigravitys { without_comments(&text) } else { text };
        (serde_json::from_str(&text).ok(), "JSON")
    };
    config.map(Some).ok_or_else(|| format!("{} is not valid {kind}", path.display()))
}

/// How far a folder of the project is searched.
const DEEPEST: usize = 8;
const MOST_ENTRIES: usize = 4000;

/// The text of a file that may be missing (`Ok(None)`), without a byte order mark, which Claude
/// Code reads past too. `Err` says why it cannot be told what the file holds.
pub(super) fn text(path: &Path) -> Result<Option<String>, String> {
    text_up_to(path, MOST_BYTES)
}

/// [`text`] of a file of `most` bytes at most.
pub(in crate::infrastructure) fn text_up_to(path: &Path, most: u64) -> Result<Option<String>, String> {
    let missing = |e: &std::io::Error| matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory);
    let cannot = |e: std::io::Error| format!("{} cannot be read ({e})", path.display());
    match file_of_anybody::read_up_to(path, most).map(String::from_utf8) {
        Ok(Ok(text)) => Ok(Some(text.trim_start_matches('\u{feff}').to_string())),
        Ok(Err(why)) => Err(cannot(std::io::Error::new(ErrorKind::InvalidData, why))),
        Err(e) if missing(&e) => Ok(None),
        Err(e) if e.kind() == ErrorKind::FileTooLarge => Err(format!("{} is larger than {} KB", path.display(), most / 1024)),
        Err(e) if matches!(e.kind(), ErrorKind::IsADirectory | ErrorKind::Unsupported) => Err(format!("{} is not a regular file", path.display())),
        Err(e) => Err(cannot(e)),
    }
}

/// Every file below `dir` whose name ends in `suffix`, links followed; none when it is missing.
/// `Err` when there is too much below it to say.
pub(super) fn below(dir: &Path, suffix: &str) -> Result<Vec<PathBuf>, String> {
    let (mut files, mut seen, mut folders) = (Vec::new(), 0, vec![(dir.to_path_buf(), 0)]);
    while let Some((folder, depth)) = folders.pop() {
        for entry in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
            seen += 1;
            if seen > MOST_ENTRIES || depth > DEEPEST {
                return Err(format!("{} holds too many files to look through", dir.display()));
            }
            let path = entry.path();
            if path.is_dir() {
                folders.push((path, depth + 1));
            } else if entry.file_name().to_string_lossy().to_lowercase().ends_with(suffix) {
                files.push(path);
            }
        }
    }
    Ok(files)
}
