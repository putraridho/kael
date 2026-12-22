//! What Turnout shows about files on disk (whether a path is a file, its size, the start of a
//! text file) read off the UI thread. Drawing only looks the facts up; a fact not known yet is
//! noted as wanted, read in the background after the frame, and the window redraws once it
//! is in. A path found missing is looked at again now and then while it shows, since the AI
//! may still be writing it.

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::time::{Duration, Instant};

use gpui::SharedString;

/// The most of a text file a preview reads.
pub const TEXT_LIMIT: u64 = 256 * 1024;

/// What is known of one path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fact {
    /// A file of this many bytes.
    File(u64),
    /// A folder.
    Folder,
    /// Nothing there, or it can't be read.
    Missing,
}

/// Something to read about a path.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Want {
    /// Whether it is a file, and its size.
    Fact(String),
    /// The start of it as text.
    Text(String),
}

/// What was read for a [`Want`].
#[derive(Debug, Clone)]
pub enum Learned {
    /// What a path is.
    Fact(String, Fact),
    /// The start of a file as text, or `None` when it doesn't read as text.
    Text(String, Option<SharedString>),
}

/// The facts known so far, and those asked for while drawing.
#[derive(Default)]
pub struct FileFacts {
    facts: HashMap<String, Fact>,
    /// When each missing path was last found missing.
    missing_since: HashMap<String, Instant>,
    texts: HashMap<String, Option<SharedString>>,
    /// Asked for while drawing, not yet sent to be read.
    wanted: RefCell<BTreeSet<Want>>,
    /// Sent to be read, not back yet.
    pending: HashSet<Want>,
}

/// Text previews kept before the oldest are let go.
const TEXTS_KEPT: usize = 8;
/// How long a path found missing stays so before it is looked at again.
const MISSING_FOR: Duration = Duration::from_secs(2);

impl FileFacts {
    /// What is known of `path`; `None` until it has been read.
    pub fn fact(&self, path: &str) -> Option<Fact> {
        let known = self.facts.get(path).copied();
        let stale = known == Some(Fact::Missing)
            && self
                .missing_since
                .get(path)
                .is_none_or(|at| at.elapsed() >= MISSING_FOR);
        if known.is_none() || stale {
            self.want(Want::Fact(path.to_owned()));
        }
        known
    }

    /// The size of the file at `path`, once known.
    pub fn size(&self, path: &str) -> Option<u64> {
        match self.fact(path)? {
            Fact::File(size) => Some(size),
            Fact::Folder | Fact::Missing => None,
        }
    }

    /// The start of the text file at `path`: `None` until read, then `Some(None)` when it
    /// doesn't read as text.
    pub fn text(&self, path: &str) -> Option<Option<SharedString>> {
        let known = self.texts.get(path).cloned();
        if known.is_none() {
            self.want(Want::Text(path.to_owned()));
        }
        known
    }

    fn want(&self, want: Want) {
        if !self.pending.contains(&want) {
            self.wanted.borrow_mut().insert(want);
        }
    }

    /// The facts asked for since the last call, now marked as being read.
    pub fn take_wanted(&mut self) -> Vec<Want> {
        let wanted: Vec<Want> = std::mem::take(self.wanted.get_mut()).into_iter().collect();
        self.pending.extend(wanted.iter().cloned());
        wanted
    }

    /// Keeps what was read.
    pub fn learn(&mut self, learned: Vec<Learned>) {
        for l in learned {
            match l {
                Learned::Fact(path, fact) => {
                    self.pending.remove(&Want::Fact(path.clone()));
                    if fact == Fact::Missing {
                        self.missing_since.insert(path.clone(), Instant::now());
                    } else {
                        self.missing_since.remove(&path);
                    }
                    self.facts.insert(path, fact);
                }
                Learned::Text(path, text) => {
                    self.pending.remove(&Want::Text(path.clone()));
                    if self.texts.len() >= TEXTS_KEPT {
                        self.texts.clear();
                    }
                    self.texts.insert(path, text);
                }
            }
        }
    }

    /// Lets go of what is known of `paths`, so it is read again the next time it shows: a file
    /// attached again may have changed since.
    pub fn forget<'a>(&mut self, paths: impl IntoIterator<Item = &'a str>) {
        for p in paths {
            self.facts.remove(p);
            self.missing_since.remove(p);
            self.texts.remove(p);
        }
    }
}

/// Reads the wanted facts. Touches the disk: call it off the UI thread.
pub fn read(wanted: Vec<Want>) -> Vec<Learned> {
    wanted
        .into_iter()
        .map(|w| match w {
            Want::Fact(path) => {
                let fact = match std::fs::metadata(&path) {
                    Ok(m) if m.is_file() => Fact::File(m.len()),
                    Ok(m) if m.is_dir() => Fact::Folder,
                    _ => Fact::Missing,
                };
                Learned::Fact(path, fact)
            }
            Want::Text(path) => {
                let text = read_text(&path).map(SharedString::from);
                Learned::Text(path, text)
            }
        })
        .collect()
}

/// The start of a text file, as long as it reads as text.
pub fn read_text(path: &str) -> Option<String> {
    use std::io::Read;
    let file = std::fs::File::open(path).ok()?;
    let mut bytes = Vec::new();
    file.take(TEXT_LIMIT).read_to_end(&mut bytes).ok()?;
    String::from_utf8(bytes).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fact_is_asked_for_once_and_kept_once_read() -> std::io::Result<()> {
        let dir = std::env::temp_dir().join(format!("turnout-facts-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        let file = dir.join("a.txt");
        std::fs::write(&file, "hello")?;
        let file = file.display().to_string();
        let folder = dir.display().to_string();
        let gone = dir.join("gone").display().to_string();

        let mut facts = FileFacts::default();
        // Drawing asks; nothing is known yet and the disk isn't touched.
        assert_eq!(facts.size(&file), None);
        assert_eq!(facts.fact(&folder), None);
        assert_eq!(facts.fact(&gone), None);
        assert_eq!(facts.text(&file), None);
        assert_eq!(facts.size(&file), None, "asked twice, wanted once");
        let wanted = facts.take_wanted();
        assert_eq!(wanted.len(), 4);
        // While it's being read, drawing again doesn't ask again.
        assert_eq!(facts.size(&file), None);
        assert!(facts.take_wanted().is_empty());

        facts.learn(read(wanted));
        assert_eq!(facts.size(&file), Some(5));
        assert_eq!(facts.fact(&folder), Some(Fact::Folder));
        assert_eq!(facts.fact(&gone), Some(Fact::Missing));
        assert_eq!(facts.text(&file), Some(Some("hello".into())));
        assert!(
            facts.take_wanted().is_empty(),
            "known facts aren't asked for"
        );

        // A file attached again is read again.
        std::fs::write(dir.join("a.txt"), "hello again")?;
        facts.forget([file.as_str()]);
        assert_eq!(facts.size(&file), None);
        let wanted = facts.take_wanted();
        facts.learn(read(wanted));
        assert_eq!(facts.size(&file), Some(11));

        // A missing path is looked at again once it has been missing a while: the AI may
        // write it after the answer names it.
        assert_eq!(facts.fact(&gone), Some(Fact::Missing));
        assert!(facts.take_wanted().is_empty(), "not right away");
        let long_ago = Instant::now()
            .checked_sub(MISSING_FOR)
            .unwrap_or_else(Instant::now);
        facts.missing_since.insert(gone.clone(), long_ago);
        std::fs::write(&gone, "now here")?;
        assert_eq!(facts.fact(&gone), Some(Fact::Missing));
        let wanted = facts.take_wanted();
        assert_eq!(wanted, vec![Want::Fact(gone.clone())]);
        facts.learn(read(wanted));
        assert_eq!(facts.fact(&gone), Some(Fact::File(8)));
        std::fs::remove_dir_all(&dir)
    }

    #[test]
    fn a_file_that_isnt_text_has_no_preview() -> std::io::Result<()> {
        let path = std::env::temp_dir().join(format!("turnout-facts-bin-{}", std::process::id()));
        std::fs::write(&path, [0xff, 0xfe, 0x00])?;
        let p = path.display().to_string();
        let learned = read(vec![Want::Text(p.clone())]);
        assert!(matches!(&learned[0], Learned::Text(q, None) if *q == p));
        std::fs::remove_file(&path)
    }
}
