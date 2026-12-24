//! Reading the files of a project that bring MCP servers, which anybody may have written.

use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};

pub(super) use kael_shared::infrastructure::project_folders::{known_main_repository, main_repository, plain, real, up_to, upwards};

/// The largest file that is read. The servers go to a provider on its command line, which holds
/// little more than this for one argument.
const MOST_BYTES: u64 = 64 * 1024;

/// How far a folder of the project is searched.
const DEEPEST: usize = 8;
const MOST_ENTRIES: usize = 4000;

/// The text of a file that may be missing (`Ok(None)`), without a byte order mark, which Claude
/// Code reads past too. `Err` says why it cannot be told what the file holds.
pub(super) fn text(path: &Path) -> Result<Option<String>, String> {
    let missing = |e: &std::io::Error| matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory);
    let cannot = |e: std::io::Error| format!("{} cannot be read ({e})", path.display());
    match std::fs::metadata(path) {
        Err(e) if missing(&e) => return Ok(None),
        Err(e) => return Err(cannot(e)),
        Ok(m) if !m.is_file() => return Err(format!("{} is not a regular file", path.display())),
        Ok(_) => {}
    }
    let mut text = String::new();
    let file = std::fs::File::open(path).map_err(cannot)?;
    file.take(MOST_BYTES + 1).read_to_string(&mut text).map_err(cannot)?;
    if text.len() as u64 > MOST_BYTES {
        return Err(format!("{} is larger than {} KB", path.display(), MOST_BYTES / 1024));
    }
    Ok(Some(text.trim_start_matches('\u{feff}').to_string()))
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
