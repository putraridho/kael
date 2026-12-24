//! A unified diff, read into files and lines for the changes view.

/// What a line of a diff is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineKind {
    /// Unchanged, shown for context.
    Context,
    /// Added.
    Added,
    /// Removed.
    Removed,
    /// The start of a hunk: `@@ fn parse(input: &str)`.
    Hunk,
}

/// One line of a file's diff, with its numbers in the old and new file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffLine {
    pub kind: LineKind,
    pub old: Option<u32>,
    pub new: Option<u32>,
    pub text: String,
}

/// Why a file that changed has no lines to show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unshown {
    /// It isn't text.
    Binary,
    /// It is new and too large to read: its size in bytes.
    Large(u64),
}

/// One file's diff.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FileDiff {
    /// The path, relative to the folder.
    pub path: String,
    /// Whether the file is new.
    pub new_file: bool,
    /// Whether the file was deleted.
    pub deleted: bool,
    pub added: u32,
    pub removed: u32,
    pub lines: Vec<DiffLine>,
    pub unshown: Option<Unshown>,
}

/// Most line pairs compared to count an edit's changed lines exactly; a bigger edit counts
/// only the lines it kept at its start and end, so it may count more than git would.
const MOST_PAIRS: usize = 4_000_000;

/// How many lines an edit that took out `removed` and put in `added` really adds and removes,
/// as `git diff` counts them: lines the two sides share are left out, so replacing one line
/// with itself and three more is `(3, 0)`, not `(4, 1)`.
pub fn changed_lines<S: AsRef<str>>(removed: &[S], added: &[S]) -> (u32, u32) {
    let same = |a: &S, b: &S| a.as_ref() == b.as_ref();
    let head = removed
        .iter()
        .zip(added)
        .take_while(|(a, b)| same(a, b))
        .count();
    let (removed, added) = (
        removed.get(head..).unwrap_or_default(),
        added.get(head..).unwrap_or_default(),
    );
    let tail = removed
        .iter()
        .rev()
        .zip(added.iter().rev())
        .take_while(|(a, b)| same(a, b))
        .count();
    let removed = removed.get(..removed.len() - tail).unwrap_or_default();
    let added = added.get(..added.len() - tail).unwrap_or_default();
    let kept = if removed.len().saturating_mul(added.len()) <= MOST_PAIRS {
        longest_common(removed, added)
    } else {
        0
    };
    let count = |n: usize| u32::try_from(n - kept).unwrap_or(u32::MAX);
    (count(added.len()), count(removed.len()))
}

/// How many lines `a` and `b` share in order (the longest common subsequence).
fn longest_common<S: AsRef<str>>(a: &[S], b: &[S]) -> usize {
    let mut row = vec![0usize; b.len() + 1];
    for x in a {
        let mut diagonal = 0;
        for (j, y) in b.iter().enumerate() {
            let above = row[j + 1];
            row[j + 1] = if x.as_ref() == y.as_ref() {
                diagonal + 1
            } else {
                above.max(row[j])
            };
            diagonal = above;
        }
    }
    row[b.len()]
}

/// Reads `git diff` output (one or more files, no renames) into files and lines.
pub fn parse_unified(text: &str) -> Vec<FileDiff> {
    let mut files: Vec<FileDiff> = Vec::new();
    let (mut old, mut new) = (0u32, 0u32);
    // The first "@@" of a file ends its headers. From there on "--- x" is a line "-- x" that was
    // taken out, and "+++ x" one that came in: only the next file's "diff --git" is no line.
    let mut in_lines = false;
    for line in text.lines() {
        if let Some(names) = line.strip_prefix("diff --git ") {
            files.push(FileDiff { path: same_name(names).unwrap_or_default(), ..FileDiff::default() });
            in_lines = false;
            continue;
        }
        let Some(file) = files.last_mut() else {
            continue;
        };
        if let Some(rest) = line.strip_prefix("@@ ") {
            let (o, n, context) = hunk_header(rest);
            old = o;
            new = n;
            in_lines = true;
            file.lines.push(DiffLine {
                kind: LineKind::Hunk,
                old: None,
                new: None,
                text: context,
            });
        } else if !in_lines {
            header(file, line);
        } else if let Some(text) = line.strip_prefix('+') {
            file.added += 1;
            file.lines.push(DiffLine {
                kind: LineKind::Added,
                old: None,
                new: Some(new),
                text: text.to_owned(),
            });
            new += 1;
        } else if let Some(text) = line.strip_prefix('-') {
            file.removed += 1;
            file.lines.push(DiffLine {
                kind: LineKind::Removed,
                old: Some(old),
                new: None,
                text: text.to_owned(),
            });
            old += 1;
        } else if line.is_empty() || line.starts_with(' ') {
            file.lines.push(DiffLine {
                kind: LineKind::Context,
                old: Some(old),
                new: Some(new),
                text: line.get(1..).unwrap_or_default().to_owned(),
            });
            old += 1;
            new += 1;
        }
    }
    files.retain(|f| !f.path.is_empty());
    files
}

/// Takes in one line of what `git diff` says of a file ahead of its lines.
fn header(file: &mut FileDiff, line: &str) {
    if line.starts_with("new file mode") {
        file.new_file = true;
    } else if line.starts_with("deleted file mode") {
        file.deleted = true;
    } else if line.starts_with("Binary files ") {
        file.unshown = Some(Unshown::Binary);
    } else if let Some(path) = line.strip_prefix("+++ ") {
        if path != "/dev/null" {
            file.path = strip_side(path);
        }
    } else if let Some(path) = line.strip_prefix("--- ") {
        if path == "/dev/null" {
            file.new_file = true;
        } else if file.path.is_empty() {
            file.path = strip_side(path);
        }
    }
}

/// The one name in `a/src/x.rs b/src/x.rs`. A file with no lines (not text, empty, or changed in
/// its mode only) is named nowhere else.
fn same_name(names: &str) -> Option<String> {
    let half = names.len().checked_sub(1)? / 2;
    let (old, new) = (names.get(..half)?, names.get(half + 1..)?);
    let (old, new) = (unquoted(old), unquoted(new));
    let name = new.strip_prefix("b/")?;
    (old.strip_prefix("a/")? == name).then(|| name.to_owned())
}

/// `b/src/x.rs` → `src/x.rs`.
fn strip_side(path: &str) -> String {
    let path = unquoted(path.split('\t').next().unwrap_or(path));
    path.strip_prefix("a/")
        .or_else(|| path.strip_prefix("b/"))
        .unwrap_or(&path)
        .to_owned()
}

/// A path as it is: git puts one with a quote, a backslash or a control character in it in
/// quotes, those written as in C.
fn unquoted(path: &str) -> String {
    let Some(inner) = path.strip_prefix('"').and_then(|p| p.strip_suffix('"')) else {
        return path.to_owned();
    };
    let mut bytes = inner.bytes().peekable();
    let mut out = Vec::with_capacity(inner.len());
    while let Some(byte) = bytes.next() {
        if byte != b'\\' {
            out.push(byte);
            continue;
        }
        match bytes.next() {
            Some(b'n') => out.push(b'\n'),
            Some(b'a') => out.push(7),
            Some(b'b') => out.push(8),
            Some(b'v') => out.push(11),
            Some(b'f') => out.push(12),
            Some(b't') => out.push(b'\t'),
            Some(b'r') => out.push(b'\r'),
            Some(digit @ b'0'..=b'7') => {
                let mut code = u32::from(digit - b'0');
                for _ in 0..2 {
                    if let Some(next) = bytes.next_if(|b| (b'0'..=b'7').contains(b)) {
                        code = code * 8 + u32::from(next - b'0');
                    }
                }
                out.push(u8::try_from(code).unwrap_or(b'?'));
            }
            Some(other) => out.push(other),
            None => {}
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// `-41,5 +41,8 @@ fn parse(…)` → (41, 41, "fn parse(…)").
fn hunk_header(rest: &str) -> (u32, u32, String) {
    let mut parts = rest.splitn(3, ' ');
    let start = |s: Option<&str>| {
        s.and_then(|s| s[1..].split(',').next())
            .and_then(|n| n.parse().ok())
            .unwrap_or(1)
    };
    let old = start(parts.next());
    let new = start(parts.next());
    let context = parts
        .next()
        .unwrap_or("")
        .trim_start_matches("@@")
        .trim()
        .to_owned();
    (old, new, context)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_edit_counts_only_the_lines_it_really_changed() {
        assert_eq!(
            changed_lines(&["a"], &["a", "b", "c", "d"]),
            (3, 0),
            "one line kept, three added"
        );
        assert_eq!(changed_lines(&["x", "a", "y"], &["x", "b", "y"]), (1, 1));
        assert_eq!(
            changed_lines(&["a", "b", "c"], &["c", "a", "b"]),
            (1, 1),
            "a moved line is one out, one in"
        );
        assert_eq!(changed_lines::<&str>(&[], &["new"]), (1, 0));
        assert_eq!(changed_lines(&["gone", "too"], &[]), (0, 2));
        assert_eq!(changed_lines(&["same"], &["same"]), (0, 0));
        let old: Vec<String> = (0..3_000).map(|i| format!("old {i}")).collect();
        let new: Vec<String> = (0..3_000).map(|i| format!("new {i}")).collect();
        assert_eq!(
            changed_lines(&old, &new),
            (3_000, 3_000),
            "too big to compare pair by pair, still counted"
        );
    }

    const DIFF: &str = "diff --git a/src/parser.rs b/src/parser.rs
index 1..2 100644
--- a/src/parser.rs
+++ b/src/parser.rs
@@ -41,3 +41,4 @@ fn parse(input: &str)
 pub fn parse(input: &str) {
-    let tokens = lex(input).expect(\"input\");
+    if input.trim().is_empty() {
+        return Err(ParseError::EmptyInput);
+    }
 }
diff --git a/tests/empty.rs b/tests/empty.rs
new file mode 100644
--- /dev/null
+++ b/tests/empty.rs
@@ -0,0 +1,2 @@
+use parser::parse;
+
";

    #[test]
    fn reads_files_counts_and_line_numbers() {
        let files = parse_unified(DIFF);
        assert_eq!(files.len(), 2);
        let parser = &files[0];
        assert_eq!(parser.path, "src/parser.rs");
        assert_eq!((parser.added, parser.removed), (3, 1));
        assert!(!parser.new_file);
        assert_eq!(
            parser.lines[0],
            DiffLine {
                kind: LineKind::Hunk,
                old: None,
                new: None,
                text: "fn parse(input: &str)".into()
            }
        );
        assert_eq!(
            (parser.lines[1].old, parser.lines[1].new),
            (Some(41), Some(41))
        );
        assert_eq!(
            (parser.lines[2].kind, parser.lines[2].old),
            (LineKind::Removed, Some(42))
        );
        assert_eq!(
            (parser.lines[3].kind, parser.lines[3].new),
            (LineKind::Added, Some(42))
        );
        assert_eq!(parser.lines[6].new, Some(45));
        let empty = &files[1];
        assert_eq!(empty.path, "tests/empty.rs");
        assert!(empty.new_file);
        assert_eq!(empty.added, 2);
    }

    #[test]
    fn lines_that_look_like_headers_are_lines() {
        let text = "diff --git a/q.sql b/q.sql
--- a/q.sql
+++ b/q.sql
@@ -1,4 +1,3 @@
--- drop the old table
+++ a plus line
 select 1;
---
-diff --git a/x b/x
@@ -9 +8 @@
--- /dev/null
\\ No newline at end of file
+++ /dev/null
diff --git a/b.txt b/b.txt
--- a/b.txt
+++ b/b.txt
@@ -1 +1 @@
-one
+two
";
        let files = parse_unified(text);
        let seen: Vec<_> = files.iter().map(|f| (f.path.as_str(), f.new_file, f.added, f.removed)).collect();
        assert_eq!(seen, [("q.sql", false, 2, 4), ("b.txt", false, 1, 1)]);
        let line = |i: usize| (files[0].lines[i].kind, files[0].lines[i].text.as_str());
        assert_eq!(line(1), (LineKind::Removed, "-- drop the old table"));
        assert_eq!(line(2), (LineKind::Added, "++ a plus line"));
        assert_eq!(line(4), (LineKind::Removed, "--"));
        assert_eq!(line(7), (LineKind::Removed, "-- /dev/null"));
    }

    #[test]
    fn a_file_without_lines_is_still_named() {
        let text = "diff --git a/my pic.bin b/my pic.bin
index 1..2 100644
Binary files a/my pic.bin and b/my pic.bin differ
diff --git a/run.sh b/run.sh
old mode 100644
new mode 100755
diff --git a/empty b/empty
new file mode 100644
index 0000000..e69de29
diff --git \"a/say \\\"hi\\\"\\303\\251\\a\" \"b/say \\\"hi\\\"\\303\\251\\a\"
deleted file mode 100644
";
        let files = parse_unified(text);
        let seen: Vec<_> = files.iter().map(|f| (f.path.as_str(), f.unshown, f.new_file, f.deleted)).collect();
        assert_eq!(
            seen,
            [
                ("my pic.bin", Some(Unshown::Binary), false, false),
                ("run.sh", None, false, false),
                ("empty", None, true, false),
                ("say \"hi\"é\u{7}", None, false, true),
            ]
        );
    }

    #[test]
    fn nothing_in_nothing_out() {
        assert!(parse_unified("").is_empty());
    }
}
