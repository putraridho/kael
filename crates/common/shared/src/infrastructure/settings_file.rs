//! Changing a settings file that the person, a project or another program keeps, so that a crash
//! never leaves half of it and two Kaels never undo each other. Must not know what is in it.

use std::path::Path;

use super::env_file::{link_target, lock, retry_while_held};
use super::private_file;
use crate::application::file_of_anybody;

/// The largest one that is changed. Claude Code's own grows with each project.
const MOST_BYTES: u64 = 64 * 1024 * 1024;

/// Changes the file at `path` with `edit`, which gets its text, empty when there is none. A link
/// is written through, the byte order mark and who may read the file stay, and a new one is
/// readable by its owner only when it is `private`. A file that is read-only, or that somebody
/// else changed meanwhile, is an error.
pub fn update(path: &Path, private: bool, edit: impl FnOnce(&str) -> Result<String, String>) -> Result<(), String> {
    let failed = |e: std::io::Error| format!("{} could not be changed: {e}", path.display());
    let target = link_target(path);
    if let Some(dir) = target.parent().filter(|dir| !dir.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir).map_err(failed)?;
    }
    if std::fs::metadata(&target).is_ok_and(|file| file.permissions().readonly()) {
        return Err(format!("{} is read-only", path.display()));
    }
    let _lock = lock(&target).map_err(failed)?;
    let read = || match file_of_anybody::read_up_to(&target, MOST_BYTES).map(String::from_utf8) {
        Ok(text) => text.map_err(|why| std::io::Error::new(std::io::ErrorKind::InvalidData, why)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(e),
    };
    let text = read().map_err(failed)?;
    let (mark, plain) = text.strip_prefix('\u{feff}').map_or(("", text.as_str()), |plain| ("\u{feff}", plain));
    let new = format!("{mark}{}", edit(plain)?);
    if new == text {
        return Ok(());
    }
    if !read().is_ok_and(|now| now == text) {
        return Err(format!("{} was changed at the same moment: try again", path.display()));
    }
    retry_while_held(|| if private { private_file::write_atomic(&target, &new) } else { private_file::replace(&target, &new) }).map_err(failed)?;
    if read().is_ok_and(|now| now == new) { Ok(()) } else { Err(format!("{} was changed at the same moment: look at what it holds", path.display())) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("kael-settings-file-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn a_change_keeps_the_mark_and_an_error_changes_nothing() {
        let dir = folder("one");
        let file = dir.join("sub/a.json");
        update(&file, false, |text| Ok(format!("{text}one"))).unwrap();
        std::fs::write(&file, "\u{feff}one").unwrap();
        update(&file, false, |text| Ok(format!("{text} two"))).unwrap();
        assert_eq!(update(&file, false, |_| Err("no".into())), Err("no".into()));
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "\u{feff}one two");
        assert_eq!(std::fs::read_dir(dir.join("sub")).unwrap().count(), 1, "nothing else is left there");
        let mut read_only = std::fs::metadata(&file).unwrap().permissions();
        read_only.set_readonly(true);
        std::fs::set_permissions(&file, read_only).unwrap();
        assert!(update(&file, true, |_| Ok("x".into())).unwrap_err().contains("read-only"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn changes_at_the_same_moment_are_all_kept() {
        let dir = folder("many");
        let file = dir.join("list");
        std::thread::scope(|scope| {
            for n in 0..8 {
                let file = &file;
                scope.spawn(move || update(file, false, |text| Ok(format!("{text}{n}\n"))).unwrap());
            }
        });
        assert_eq!(std::fs::read_to_string(&file).unwrap().lines().count(), 8);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_lock_that_was_left_behind_is_cleared_and_a_folder_in_its_place_is_an_error() {
        let dir = folder("lock");
        std::fs::create_dir_all(&dir).unwrap();
        let (file, lock) = (dir.join("a.json"), dir.join("a.json.lock"));
        let long_ago = std::time::SystemTime::now() - std::time::Duration::from_secs(60);
        for left_at in [long_ago, std::time::SystemTime::now() + std::time::Duration::from_secs(3600)] {
            std::fs::File::create(&lock).unwrap().set_modified(left_at).unwrap();
            update(&file, false, |text| Ok(format!("{text}x"))).unwrap();
            assert!(!lock.exists());
        }
        #[cfg(unix)]
        {
            std::fs::create_dir(&lock).unwrap();
            std::fs::File::open(&lock).unwrap().set_modified(long_ago).unwrap();
            assert!(update(&file, false, |_| Ok("y".into())).unwrap_err().contains("in the way"));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_link_stays_a_link_and_the_mode_stays() {
        use std::os::unix::fs::PermissionsExt;
        let dir = folder("link");
        std::fs::create_dir_all(&dir).unwrap();
        let (file, link) = (dir.join("real"), dir.join("link"));
        std::os::unix::fs::symlink("real", &link).unwrap();
        update(&link, true, |_| Ok("a".into())).unwrap();
        let mode = || std::fs::metadata(&file).unwrap().permissions().mode() & 0o777;
        assert_eq!((std::fs::read_to_string(&file).unwrap().as_str(), mode()), ("a", 0o600), "one that is not there yet");
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o664)).unwrap();
        update(&link, false, |_| Ok("b".into())).unwrap();
        assert_eq!(mode(), 0o664);
        assert!(link.symlink_metadata().unwrap().is_symlink());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
