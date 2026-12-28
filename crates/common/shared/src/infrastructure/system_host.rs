//! The real [`Host`]: the process environment and key file, the system clock, the state
//! directory under `$XDG_STATE_HOME`, and the files and git calls of this machine.

use std::path::{Path, PathBuf};

use crate::application::host::Host;

use super::{env_file, git_guard, jsonl_log, private_file};

pub struct SystemHost;

impl Host for SystemHost {
    fn env(&self, name: &str) -> Option<String> {
        env_file::lookup(name)
    }

    fn home(&self) -> Option<String> {
        std::env::var("HOME").ok()
    }

    fn process_id(&self) -> u32 {
        std::process::id()
    }

    fn temp_dir(&self) -> PathBuf {
        std::env::temp_dir()
    }

    fn now_ms(&self) -> u64 {
        jsonl_log::now_ms()
    }

    fn state_dir(&self) -> Option<PathBuf> {
        jsonl_log::state_dir()
    }

    fn read_text(&self, path: &Path) -> std::io::Result<String> {
        read_text(path)
    }
    fn exists(&self, path: &Path) -> bool {
        std::fs::symlink_metadata(path).is_ok()
    }

    fn write_private(&self, path: &Path, text: &str) -> std::io::Result<()> {
        private_file::write_atomic(path, text)
    }

    fn write_private_under(&self, root: &Path, dirs: &[&str], name: &str, text: &str) -> std::io::Result<PathBuf> {
        let path = private_file::real_dir(root, dirs)?.join(name);
        private_file::write_atomic(&path, text)?;
        Ok(path)
    }

    fn append_line(&self, path: &str, text: &str) {
        jsonl_log::append_line(path, text);
    }

    fn no_repo_programs(&self, dir: &Path) -> Vec<String> {
        git_guard::no_repo_programs(dir)
    }
}

/// The text of the file at `path`. A link to a file that is gone, as in a folder that isn't mounted
/// now, is no missing file: whoever put it there meant what it said.
pub fn read_text(path: &Path) -> std::io::Result<String> {
    crate::application::file_of_anybody::read_to_string(path).map_err(|e| match e.kind() {
        std::io::ErrorKind::NotFound if std::fs::symlink_metadata(path).is_ok() => std::io::Error::other("it is a link to a file that isn't there"),
        _ => e,
    })
}
