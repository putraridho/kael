//! What was read of the files of plugins for one turn, which looks at them about five times: for what to
//! tell the person, for the servers, and for what the AI is started with.

use std::collections::HashMap;
use std::fs::Metadata;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::infrastructure::mcp_list::Provider;

/// How long after it was read a file isn't read again, however long the turn takes to start.
const LASTS: Duration = Duration::from_secs(10);
/// How long before it was read a file has to be as it is. Two changes right after each other can have the
/// same time on the disk.
const SETTLED: Duration = Duration::from_secs(2);

pub(super) static OF_THIS_TURN: LazyLock<Seen> = LazyLock::new(Seen::default);

/// What a yes covers of one file.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct OneFile {
    pub len: u64,
    pub mark: String,
    /// The provider whose note it is.
    pub is_note: Option<Provider>,
}

/// What the disk says of a file. Whoever writes to a file, gives it another time or puts another one in its
/// place nearly always changes that.
type Stands = [u64; 6];
/// By the name in the plugin's folder, by which a note is one.
type InAFolder = HashMap<PathBuf, (Stands, Instant, OneFile)>;

#[derive(Debug, Default)]
pub(super) struct Seen(Mutex<HashMap<PathBuf, InAFolder>>);

impl Seen {
    /// The file `name` of the plugin in `folder`, where it was read a moment ago and is the same one still.
    pub fn of(&self, folder: &Path, name: &Path, about: &Metadata) -> Option<OneFile> {
        let all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let (stood, read, file) = all.get(folder)?.get(name)?;
        (stands(about).as_ref() == Some(stood) && read.elapsed() < LASTS).then(|| file.clone())
    }

    /// Keep what was read of a file, `about` which the disk was asked once it was open. One that changed
    /// shortly before it was `looked` at isn't kept.
    pub fn keep(&self, (folder, name): (&Path, &Path), about: &Metadata, looked: SystemTime, file: &OneFile) {
        let Some(stands) = stands(about).filter(|stands| is_settled(stands, looked)) else { return };
        let mut all = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        all.entry(folder.into()).or_default().insert(name.into(), (stands, Instant::now(), file.clone()));
    }

    pub fn forget(&self) {
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = HashMap::new();
    }
}

pub(in crate::infrastructure) fn forget_what_was_read() {
    OF_THIS_TURN.forget();
}

/// The device, the number, the size and the times of a file, the last two those of the last change of
/// anything in or about it, which no program sets.
#[cfg(unix)]
fn stands(about: &Metadata) -> Option<Stands> {
    use std::os::unix::fs::MetadataExt;
    let mtime = (about.mtime() as u64).wrapping_mul(1_000_000_000).wrapping_add(about.mtime_nsec() as u64);
    Some([about.dev(), about.ino(), about.size(), mtime, u64::try_from(about.ctime()).ok()?, about.ctime_nsec() as u64])
}

/// Elsewhere a program can give a file the time that it had, so it is always read.
#[cfg(not(unix))]
fn stands(_: &Metadata) -> Option<Stands> {
    None
}

fn is_settled(stands: &Stands, looked: SystemTime) -> bool {
    let changed = UNIX_EPOCH + Duration::new(stands[4], stands[5] as u32);
    looked.duration_since(changed).is_ok_and(|since| since >= SETTLED)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::infrastructure::plugin_list::{Files, Parts};
    use kael_testkit::temp_folder::Dir;

    #[test]
    fn a_file_is_read_once_for_a_turn_until_anything_changes_it() {
        let dir = Dir::new();
        let root = dir.path().canonicalize().unwrap();
        let write = |name: &str, text: &str| std::fs::write(root.join(name), text).unwrap();
        std::fs::create_dir(root.join("sub")).unwrap();
        write("a.sh", "echo good");
        write("sub/b.sh", "echo b");
        std::thread::sleep(SETTLED + Duration::from_millis(100));
        write("new.sh", "echo new");
        let about = |name: &str| root.join(name).metadata().unwrap();
        let files = || Files { folder: root.clone(), parts: Parts::default(), whole: Default::default() };
        let look = |seen: Option<&Seen>| {
            let mut files = files();
            files.look_with(seen, Instant::now() + Duration::from_secs(9));
            files.mark().unwrap().to_string()
        };
        let (seen, was) = (Seen::default(), about("a.sh"));
        let is_seen = |name: &str| seen.of(&root, Path::new(name), &about(name)).is_some();
        let all = |change: fn(&mut (Stands, Instant, OneFile))| seen.0.lock().unwrap().values_mut().flat_map(|all| all.values_mut()).for_each(change);
        let first = look(None);
        assert_eq!(look(Some(&seen)), first);
        assert_eq!(["a.sh", "sub/b.sh", "new.sh"].map(is_seen), [true, true, false], "one that just changed can change again unseen");
        assert!(seen.of(&root.join("sub"), Path::new("b.sh"), &about("sub/b.sh")).is_none(), "a name counts in its own folder");
        all(|(_, _, file)| file.mark = "read before".into());
        assert_ne!(look(Some(&seen)), first, "they aren't read again");
        write("a.sh", "echo evil");
        std::fs::File::options().write(true).open(root.join("a.sh")).unwrap().set_modified(was.modified().unwrap()).unwrap();
        assert_eq!((about("a.sh").len(), about("a.sh").modified().unwrap()), (was.len(), was.modified().unwrap()));
        assert_eq!(["a.sh", "sub/b.sh"].map(is_seen), [false, true]);
        std::fs::rename(root.join("new.sh"), root.join("sub/b.sh")).unwrap();
        assert!(!is_seen("sub/b.sh"));
        seen.forget();
        write("new.sh", "echo new");
        assert_eq!(look(Some(&seen)), look(None));

        let mut files = [files(), files()];
        files[0].look_at_all_for_a_turn(Instant::now() + Duration::from_secs(9));
        write("a.sh", "echo good");
        files[1].look_at_all_for_a_turn(Instant::now() + Duration::from_secs(9));
        assert_ne!(files[0].mark(), files[1].mark());
    }

    #[test]
    fn what_was_read_is_kept_for_the_file_that_was_opened() {
        let dir = Dir::new();
        let (root, other) = (dir.path().join("kit"), dir.path().join("other"));
        for (folder, text) in [(root.join("sub"), "echo evil"), (other.clone(), "echo good")] {
            std::fs::create_dir_all(&folder).unwrap();
            (0..200).for_each(|at| std::fs::write(folder.join(at.to_string()), text).unwrap());
        }
        std::thread::sleep(SETTLED + Duration::from_millis(100));
        let look = |seen: Option<&Seen>| {
            let mut files = Files { folder: root.clone(), parts: Parts::default(), whole: Default::default() };
            files.look_with(seen, Instant::now() + Duration::from_secs(9));
            files.mark().map(|mark| mark.to_string())
        };
        let is_there = look(None);
        for _ in 0..50 {
            let (seen, is_over) = (Seen::default(), std::sync::atomic::AtomicBool::new(false));
            std::thread::scope(|scope| {
                scope.spawn(|| while !is_over.load(std::sync::atomic::Ordering::Relaxed) {
                    let away = dir.path().join("away");
                    for (from, to) in [(root.join("sub"), &away), (other.clone(), &root.join("sub")), (root.join("sub"), &other), (away.clone(), &root.join("sub"))] {
                        std::fs::rename(from, to).unwrap();
                    }
                });
                (0..5).for_each(|_| drop(look(Some(&seen))));
                is_over.store(true, std::sync::atomic::Ordering::Relaxed);
            });
            assert_eq!(look(Some(&seen)), is_there);
        }
    }

    #[test]
    fn only_a_turn_takes_what_was_read_and_the_next_one_reads_anew() {
        let dir = Dir::new();
        let root = dir.path().canonicalize().unwrap();
        ["a.sh", "b.sh"].iter().for_each(|name| std::fs::write(root.join(name), "echo a").unwrap());
        std::thread::sleep(SETTLED + Duration::from_millis(100));
        let files = |look: fn(&mut Files, Instant)| {
            let mut files = Files { folder: root.clone(), parts: Parts::default(), whole: Default::default() };
            look(&mut files, Instant::now() + Duration::from_secs(9));
            files
        };
        let was_read = |change: fn(&mut OneFile)| OF_THIS_TURN.0.lock().unwrap().get_mut(&root).unwrap().values_mut().for_each(|(_, _, file)| change(file));
        let is = files(Files::look_at_all);
        assert_eq!(files(Files::look_at_all_for_a_turn).mark(), is.mark());
        was_read(|file| file.mark = "read before".into());
        assert_ne!(files(Files::look_at_all_for_a_turn).mark(), is.mark(), "a turn doesn't read them again");
        assert_eq!(files(Files::look_at_all).mark(), is.mark(), "a page and a yes do");
        assert!(is.are_the_same_now(Instant::now() + Duration::from_secs(9)));
        crate::infrastructure::plugin_hold::a_turn_starts();
        assert_eq!(files(Files::look_at_all_for_a_turn).mark(), is.mark(), "and so does the next turn");
        was_read(|file| file.len = 128 * 1024 * 1024);
        assert_eq!(files(Files::look_at_all_for_a_turn).parts.unread, ["more than 128 MB"], "what was read counts for the most that a yes covers");
    }

    #[test]
    fn what_was_read_counts_for_a_moment_only() {
        let dir = Dir::new();
        let (root, name) = (dir.path(), Path::new("a"));
        std::fs::write(root.join(name), "a").unwrap();
        let about = root.join(name).metadata().unwrap();
        let (seen, file) = (Seen::default(), OneFile { len: 1, mark: "a".into(), is_note: None });
        seen.keep((root, name), &about, SystemTime::now() + SETTLED, &file);
        assert_eq!(seen.of(root, name, &about), Some(file));
        seen.0.lock().unwrap().values_mut().flat_map(|all| all.values_mut()).for_each(|(_, read, _)| *read -= LASTS);
        assert_eq!(seen.of(root, name, &about), None);
    }
}
