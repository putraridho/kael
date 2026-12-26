//! Reading a file that a project brings, which anybody may have written: it can lead to something that
//! never ends, or be far too large.

use std::io::{Error, ErrorKind, Read, Result};
use std::path::{Component, Path, PathBuf};

/// The largest one that is read: far more than any settings, command or skill has.
const MOST_BYTES: u64 = 16 * 1024 * 1024;

/// What is in the file at `path`. One that is no regular file, or a larger one than Kael reads, is an
/// error: see [`is_refused`].
pub fn read(path: &Path) -> Result<Vec<u8>> {
    read_up_to(path, MOST_BYTES)
}

/// [`read`] as text.
pub fn read_to_string(path: &Path) -> Result<String> {
    String::from_utf8(read(path)?).map_err(|why| Error::new(ErrorKind::InvalidData, why))
}

/// [`read`] of a file of `most` bytes at most.
pub fn read_up_to(path: &Path, most: u64) -> Result<Vec<u8>> {
    if is_of_one_program(path) {
        return Err(Error::new(ErrorKind::Unsupported, "Kael can't tell which file it leads to"));
    }
    let about = std::fs::metadata(path)?;
    if about.is_dir() {
        return Err(Error::new(ErrorKind::IsADirectory, "it is a folder"));
    }
    if !about.is_file() {
        return Err(Error::new(ErrorKind::Unsupported, "it is not a regular file"));
    }
    let mut bytes = Vec::new();
    open(path)?.take(most + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > most {
        return Err(Error::new(ErrorKind::FileTooLarge, format!("it is larger than {} KB", most / 1024)));
    }
    Ok(bytes)
}

/// Opens what was a regular file a moment ago, without waiting where it is a pipe by now.
fn open(path: &Path) -> Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::custom_flags(&mut options, libc::O_NONBLOCK);
    let file = options.open(path)?;
    if file.metadata()?.is_file() { Ok(file) } else { Err(Error::new(ErrorKind::Unsupported, "it is not a regular file")) }
}

/// Whether a link on the way to `path` leads to what the system keeps for each program.
fn is_of_one_program(path: &Path) -> bool {
    let (mut at, mut links) = (PathBuf::new(), 0);
    let mut left: Vec<PathBuf> = parts(path);
    while let Some(part) = left.pop() {
        if part == Path::new("..") {
            at.pop();
            continue;
        }
        at.push(part);
        let Ok(to) = std::fs::read_link(&at) else { continue };
        links += 1;
        if links > 40 {
            return false;
        }
        at.pop();
        let to = at.join(to);
        if ["/proc", "/dev/fd"].iter().any(|of_a_program| to.starts_with(of_a_program)) {
            return true;
        }
        left.extend(parts(&to));
        at = PathBuf::new();
    }
    false
}

/// The parts of `path`, the last one first.
fn parts(path: &Path) -> Vec<PathBuf> {
    path.components().rev().filter(|part| *part != Component::CurDir).map(|part| PathBuf::from(part.as_os_str())).collect()
}

/// Whether Kael didn't want to read the file, which another program may well read.
pub fn is_refused(why: &Error) -> bool {
    matches!(why.kind(), ErrorKind::Unsupported | ErrorKind::FileTooLarge)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_is_read_up_to_its_limit_and_nothing_else_is() {
        let dir = std::env::temp_dir().join(format!("kael-file-of-anybody-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("a");
        std::fs::write(&file, "12345").unwrap();
        assert_eq!((read(&file).unwrap(), read_to_string(&file).unwrap()), (b"12345".to_vec(), "12345".to_string()));
        assert_eq!(read_up_to(&file, 5).unwrap(), b"12345");
        let kind = |path: &Path, most: u64| read_up_to(path, most).map_err(|why| (why.kind(), is_refused(&why)));
        assert_eq!(kind(&file, 4), Err((ErrorKind::FileTooLarge, true)));
        assert_eq!(kind(&dir.join("b"), 4), Err((ErrorKind::NotFound, false)));
        assert_eq!(kind(&dir, 4), Err((ErrorKind::IsADirectory, false)));
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("/dev/zero", dir.join("endless")).unwrap();
            assert_eq!(kind(&dir.join("endless"), 4), Err((ErrorKind::Unsupported, true)));
            for (link, to) in [("own", "/proc/self/cwd/nothing-there"), ("around", "../../../../../../../../proc/self/cwd/Cargo.toml"), ("folder", "/proc/self/cwd")] {
                std::os::unix::fs::symlink(to, dir.join(link)).unwrap();
            }
            for file in ["own", "around", "folder/Cargo.toml"] {
                assert_eq!(kind(&dir.join(file), 1 << 20), Err((ErrorKind::Unsupported, true)), "{file}");
            }
            std::os::unix::fs::symlink("a", dir.join("plain")).unwrap();
            assert_eq!(read(&dir.join("plain")).unwrap(), b"12345", "other links are followed");
        }
        std::fs::write(&file, [0xff]).unwrap();
        assert_eq!(read_to_string(&file).unwrap_err().kind(), ErrorKind::InvalidData);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
