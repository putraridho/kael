//! A long `!command` output kept whole on disk, with a digest for the next message: the
//! message carries what it always did (the end of the output) plus the lines that look like
//! errors or warnings from anywhere in it, its first lines, and the file with all of it, which
//! the model can read for anything else. Nothing is lost: the file is the whole output.

use std::io::Write;
use std::path::{Path, PathBuf};

use kael_shared::infrastructure::private_file::{new_private_file, real_dir};

use super::{SHELL_KEEP_BYTES, SHELL_KEEP_LINES};

/// Lines that look like trouble, kept from anywhere in the output.
const NOTABLE_MAX: usize = 40;
/// The first lines of the output, kept for the digest.
const HEAD_LINES: usize = 10;
/// Characters of one digest line.
const LINE_CHARS: usize = 300;
/// The file stops growing here; the note says so.
const FILE_MAX_BYTES: u64 = 50 * 1024 * 1024;
/// Output files older than this are removed when a new one is written.
const KEEP_FOR: std::time::Duration = std::time::Duration::from_secs(7 * 24 * 3600);

/// What a long output left behind: the file and the digest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FullOutput {
    /// The file with the whole output, as the model should name it (relative to the project).
    pub path: String,
    pub lines: usize,
    pub bytes: u64,
    /// The file stopped growing at [`FILE_MAX_BYTES`].
    pub capped: bool,
    /// Lines that look like errors, warnings or failures, oldest first, and how many there were.
    pub notable: Vec<String>,
    pub notable_total: usize,
    /// The first lines.
    pub head: Vec<String>,
}

/// Collects a running output; writes it to a file once it is longer than the tail kept in the
/// message (a short output stays as it is, with no file).
pub struct Keeper {
    /// `<project>/.kael/outputs`, or `.jev/outputs` in a project from before the rename.
    dir: PathBuf,
    /// The project folder's name: `.kael` or `.jev`.
    folder: &'static str,
    project: PathBuf,
    /// Everything so far, while it is short enough to need no file.
    early: Vec<String>,
    early_bytes: usize,
    file: Option<(std::io::BufWriter<std::fs::File>, PathBuf)>,
    /// Bytes written to the file so far.
    written: u64,
    failed: bool,
    lines: usize,
    bytes: u64,
    capped: bool,
    notable: Vec<String>,
    notable_total: usize,
    head: Vec<String>,
    /// The last piece ended mid-line.
    unfinished: bool,
}

impl Keeper {
    pub fn new(project: &Path) -> Self {
        let folder = kael_shared::application::kael_paths::project_folder_name(project);
        Self {
            dir: project.join(folder).join("outputs"),
            folder,
            project: project.to_path_buf(),
            early: Vec::new(),
            early_bytes: 0,
            file: None,
            written: 0,
            failed: false,
            lines: 0,
            bytes: 0,
            capped: false,
            notable: Vec::new(),
            notable_total: 0,
            head: Vec::new(),
            unfinished: false,
        }
    }

    /// One piece as read (a line with its `\n`, or part of a very long line).
    pub fn push(&mut self, piece: &str, command: &str) {
        let starts_line = !self.unfinished;
        self.unfinished = !piece.ends_with('\n');
        self.bytes += piece.len() as u64;
        if starts_line {
            self.lines += 1;
            let line = piece.trim_end_matches(['\n', '\r']);
            if self.head.len() < HEAD_LINES {
                self.head.push(clip(line));
            }
            if notable(line) {
                self.notable_total += 1;
                if self.notable.len() < NOTABLE_MAX {
                    self.notable.push(clip(line));
                }
            }
        }
        if self.failed {
            return;
        }
        if self.file.is_none() {
            self.early_bytes += piece.len();
            self.early.push(piece.to_string());
            if self.early.len() <= SHELL_KEEP_LINES && self.early_bytes <= SHELL_KEEP_BYTES {
                return;
            }
            match self.open(command) {
                Some(f) => self.file = Some(f),
                None => {
                    self.failed = true;
                    self.early.clear();
                    return;
                }
            }
            let early = std::mem::take(&mut self.early);
            for p in early {
                self.write(&p);
            }
            return;
        }
        self.write(piece);
    }

    fn write(&mut self, piece: &str) {
        let Some((f, _)) = self.file.as_mut() else { return };
        if self.written >= FILE_MAX_BYTES {
            self.capped = true;
            return;
        }
        if f.write_all(piece.as_bytes()).is_err() {
            self.failed = true;
        }
        self.written += piece.len() as u64;
    }

    /// Make `<project>/.kael/outputs/<time>-<command>.log` (owner-only), with a `.gitignore`
    /// that keeps the folder out of git, and remove week-old outputs. Nothing is written
    /// through a symlink: a repository could commit `.kael` or `.kael/outputs` as one to make
    /// this write, or delete, somewhere else.
    fn open(&self, command: &str) -> Option<(std::io::BufWriter<std::fs::File>, PathBuf)> {
        real_dir(&self.project, &[self.folder, "outputs"]).ok()?;
        let _ = new_private_file(&self.dir.join(".gitignore")).and_then(|mut f| f.write_all(b"*\n"));
        prune(&self.dir);
        let ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis());
        let path = self.dir.join(format!("{ms}-{}.log", slug(command)));
        let f = new_private_file(&path).ok()?;
        Some((std::io::BufWriter::new(f), path))
    }

    /// The file and digest, or `None` when the output was short (or no file could be written).
    pub fn finish(self) -> Option<FullOutput> {
        let (mut f, path) = self.file?;
        if f.flush().is_err() || self.failed {
            return None;
        }
        let shown = path.strip_prefix(&self.project).map_or_else(|_| path.display().to_string(), |p| p.to_string_lossy().replace('\\', "/"));
        Some(FullOutput { path: shown, lines: self.lines, bytes: self.bytes, capped: self.capped, notable: self.notable, notable_total: self.notable_total, head: self.head })
    }
}

/// Looks like an error, a warning or a failure.
fn notable(line: &str) -> bool {
    let l = line.to_ascii_lowercase();
    ["error", "warning", "warn:", "fail", "panic", "exception", "traceback", "fatal", "assert", "denied", "not found", "undefined"].iter().any(|w| l.contains(w))
}

fn clip(line: &str) -> String {
    if line.chars().count() > LINE_CHARS {
        format!("{}…", line.chars().take(LINE_CHARS).collect::<String>())
    } else {
        line.to_string()
    }
}

/// A file-name piece from the command: `cargo-test`.
fn slug(command: &str) -> String {
    let s: String = command.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' }).collect();
    let s: Vec<&str> = s.split('-').filter(|w| !w.is_empty()).take(4).collect();
    if s.is_empty() { "output".to_string() } else { s.join("-").chars().take(40).collect() }
}

/// Whether `name` is one Kael gives an output: `<millis>-<slug>.log`.
fn our_output(name: &str) -> bool {
    let Some((ms, rest)) = name.strip_suffix(".log").and_then(|n| n.split_once('-')) else { return false };
    !ms.is_empty() && ms.bytes().all(|b| b.is_ascii_digit()) && !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// Remove week-old outputs Kael wrote: plain files named as it names them, nothing else.
fn prune(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let now = std::time::SystemTime::now();
    for e in entries.flatten() {
        let ours = e.file_name().to_str().is_some_and(our_output);
        let old = e.metadata().ok().filter(std::fs::Metadata::is_file).and_then(|m| m.modified().ok()).and_then(|t| now.duration_since(t).ok()).is_some_and(|age| age > KEEP_FOR);
        if ours && old {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// The digest part of the note: where the whole output is and what in it looks like trouble.
pub fn digest(full: &FullOutput) -> String {
    let size = if full.bytes >= 1024 * 1024 { format!("{:.1} MB", full.bytes as f64 / 1_048_576.0) } else { format!("{} KB", full.bytes.div_ceil(1024)) };
    let capped = if full.capped { " (cut at 50 MB)" } else { "" };
    let mut out = format!(
        "It printed {} lines ({size}); only the end is shown below. The whole output is in `{}`{capped}: read it (or search it) for anything not shown here.",
        full.lines, full.path
    );
    if !full.notable.is_empty() {
        let of = if full.notable_total > full.notable.len() { format!(", the first {} of {}", full.notable.len(), full.notable_total) } else { String::new() };
        out.push_str(&format!("\nLines that look like errors or warnings, from anywhere in it{of}:\n```\n{}\n```", full.notable.join("\n")));
    }
    if !full.head.is_empty() {
        out.push_str(&format!("\nIts first lines:\n```\n{}\n```", full.head.join("\n")));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("jev-full-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn a_short_output_leaves_no_file() {
        let dir = scratch("short");
        let mut k = Keeper::new(&dir);
        k.push("ok\n", "true");
        assert!(k.finish().is_none());
        assert!(!dir.join(".kael").exists());
    }

    #[test]
    fn a_long_output_is_kept_whole_with_its_notable_lines() {
        let dir = scratch("long");
        let mut k = Keeper::new(&dir);
        let mut all = String::new();
        for i in 0..1000 {
            let line = if i == 3 { "error[E0308]: mismatched types\n".to_string() } else if i == 700 { "warning: unused variable\n".to_string() } else { format!("line {i}\n") };
            all.push_str(&line);
            k.push(&line, "cargo build --all");
        }
        let full = k.finish().unwrap();
        assert_eq!((full.lines, full.bytes), (1000, all.len() as u64));
        assert!(full.path.starts_with(".kael/outputs/") && full.path.ends_with("-cargo-build-all.log"), "{}", full.path);
        assert_eq!(std::fs::read_to_string(dir.join(&full.path)).unwrap(), all, "the file is the whole output");
        assert_eq!(full.notable, ["error[E0308]: mismatched types", "warning: unused variable"]);
        assert_eq!(full.head.len(), HEAD_LINES);
        assert_eq!(std::fs::read_to_string(dir.join(".kael/outputs/.gitignore")).unwrap(), "*\n");
        let text = digest(&full);
        assert!(text.contains("It printed 1000 lines") && text.contains(&full.path) && text.contains("mismatched types") && text.contains("line 0"), "{text}");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(dir.join(&full.path)).unwrap().permissions().mode() & 0o777, 0o600);
        }
    }

    #[cfg(unix)]
    fn long_output(k: &mut Keeper) {
        for i in 0..(SHELL_KEEP_LINES + 10) {
            k.push(&format!("line {i}\n"), "grep -r x");
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_symlinked_outputs_folder_is_never_written_or_pruned() {
        let dir = scratch("symlinked");
        let victim = scratch("symlinked-victim");
        let old = victim.join("app.log");
        std::fs::write(&old, "keep me").unwrap();
        let week_ago = std::time::SystemTime::now() - KEEP_FOR - std::time::Duration::from_secs(3600);
        std::fs::File::options().write(true).open(&old).unwrap().set_modified(week_ago).unwrap();
        std::os::unix::fs::symlink(victim.join("dangling"), victim.join(".gitignore")).unwrap();
        std::fs::create_dir_all(dir.join(".jev")).unwrap();
        std::os::unix::fs::symlink(&victim, dir.join(".jev/outputs")).unwrap();
        let mut k = Keeper::new(&dir);
        long_output(&mut k);
        assert!(k.finish().is_none(), "no file kept through the symlink");
        assert!(old.exists(), "nothing deleted in the folder it points to");
        assert!(!victim.join("dangling").exists(), "nothing created through a dangling symlink");
        assert_eq!(std::fs::read_dir(&victim).unwrap().count(), 2);
        let dir2 = scratch("symlinked-jev");
        std::os::unix::fs::symlink(&victim, dir2.join(".jev")).unwrap();
        let mut k = Keeper::new(&dir2);
        long_output(&mut k);
        assert!(k.finish().is_none());
        assert!(!victim.join("outputs").exists());
    }

    #[test]
    fn only_old_outputs_jev_named_are_pruned() {
        assert!(our_output("1795963939077-cargo-test.log"));
        for other in ["app.log", "1795-.log", "-x.log", "12-A.log", "12-x.txt", "audit.log"] {
            assert!(!our_output(other), "{other}");
        }
    }
}
