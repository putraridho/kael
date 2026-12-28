//! Owns writing a file privately: atomically (a temporary file with mode 0600, then a
//! rename), or as a new owner-only file that is never opened through a symlink, inside
//! folders that are checked not to be symlinks. This module must not depend on any other
//! crate module.

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

/// `<root>/<dirs…>`, each folder under `root` made if missing. Refused when any of them is a
/// symlink or not a folder: a repository could commit `.jev` (or a folder in it) as a symlink
/// so that a write, or a clean-up, lands somewhere else.
pub fn real_dir(root: &Path, dirs: &[&str]) -> std::io::Result<PathBuf> {
    let mut dir = root.to_path_buf();
    for part in dirs {
        dir.push(part);
        match std::fs::symlink_metadata(&dir) {
            Ok(m) if m.is_dir() => {}
            Ok(_) => return Err(std::io::Error::new(std::io::ErrorKind::InvalidInput, format!("{} is not a plain folder", dir.display()))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => std::fs::create_dir(&dir)?,
            Err(e) => return Err(e),
        }
    }
    Ok(dir)
}

/// A new file at `path`, readable by the owner only. Fails when anything is there already,
/// a symlink included.
pub fn new_private_file(path: &Path) -> std::io::Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    }
    options.open(path)
}

/// A new folder at `path` that only the owner may enter (0700). Fails when anything is there
/// already, a symlink included, so a folder another user made in its place is never used.
/// The folders above it must exist.
pub fn new_private_dir(path: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    let builder = {
        use std::os::unix::fs::DirBuilderExt;
        let mut builder = std::fs::DirBuilder::new();
        builder.mode(0o700);
        builder
    };
    #[cfg(not(unix))]
    let builder = std::fs::DirBuilder::new();
    builder.create(path)
}

/// Write `text` to `path` through a temp file and a rename, so a crash never leaves half a
/// file; owner-only, because prompts can be private.
pub fn write_atomic(path: &Path, text: &str) -> std::io::Result<()> {
    write_through(path, text, Some(0o600))
}

/// [`write_atomic`] for a file that others may read as well: it stays as readable as it is.
pub fn replace(path: &Path, text: &str) -> std::io::Result<()> {
    write_through(path, text, None)
}

fn write_through(path: &Path, text: &str, mode: Option<u32>) -> std::io::Result<()> {
    let dir = path.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir)?;
    static NEXT: AtomicU32 = AtomicU32::new(0);
    let tmp = path.with_extension(format!("tmp-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(mode.unwrap_or(0o666)).custom_flags(libc::O_NOFOLLOW);
    }
    let shared = std::fs::metadata(path).ok().filter(|_| mode.is_none()).map(|file| file.permissions());
    let written = opts.open(&tmp).and_then(|mut f| {
        if let Some(shared) = shared {
            f.set_permissions(shared)?;
        }
        f.write_all(text.as_bytes()).and_then(|()| f.sync_all())
    });
    match written.and_then(|()| std::fs::rename(&tmp, path)) {
        Ok(()) => Ok(()),
        Err(e) => {
            let _ = std::fs::remove_file(&tmp);
            Err(e)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn real_dir_makes_missing_folders_and_refuses_symlinks() {
        let root = std::env::temp_dir().join(format!("jev-real-dir-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let made = real_dir(&root, &[".jev", "handoff"]).unwrap();
        assert!(made.is_dir());
        #[cfg(unix)]
        {
            let elsewhere = root.join("elsewhere");
            std::fs::create_dir(&elsewhere).unwrap();
            std::os::unix::fs::symlink(&elsewhere, root.join(".jev").join("outputs")).unwrap();
            assert!(real_dir(&root, &[".jev", "outputs"]).is_err(), "a symlinked folder is refused");
            std::os::unix::fs::symlink(elsewhere.join("gone"), made.join("x")).unwrap();
            assert!(new_private_file(&made.join("x")).is_err(), "never through a symlink, dangling or not");
            assert!(!elsewhere.join("gone").exists());
            use std::os::unix::fs::PermissionsExt;
            let f = new_private_file(&made.join("y")).unwrap();
            assert_eq!(f.metadata().unwrap().permissions().mode() & 0o777, 0o600);
            new_private_dir(&made.join("z")).unwrap();
            assert_eq!(std::fs::metadata(made.join("z")).unwrap().permissions().mode() & 0o777, 0o700);
            assert!(new_private_dir(&made.join("z")).is_err(), "a folder already there is never taken over");
            std::os::unix::fs::symlink(&elsewhere, made.join("w")).unwrap();
            assert!(new_private_dir(&made.join("w")).is_err(), "nor a symlink");
        }
        let _ = std::fs::remove_dir_all(&root);
    }
}
