//! Reading a file that a project brings, which anybody may have written: it can lead to something that
//! never ends, or be far too large.

use std::io::{Error, ErrorKind, Read, Result};
use std::path::Path;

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
    let about = std::fs::metadata(path)?;
    if about.is_dir() {
        return Err(Error::new(ErrorKind::IsADirectory, "it is a folder"));
    }
    if !about.is_file() {
        return Err(Error::new(ErrorKind::Unsupported, "it is not a regular file"));
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path)?.take(most + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > most {
        return Err(Error::new(ErrorKind::FileTooLarge, format!("it is larger than {} KB", most / 1024)));
    }
    Ok(bytes)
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
        }
        std::fs::write(&file, [0xff]).unwrap();
        assert_eq!(read_to_string(&file).unwrap_err().kind(), ErrorKind::InvalidData);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
