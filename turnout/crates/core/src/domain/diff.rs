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

/// Reads `git diff` output (one or more files) into files and lines.
pub fn parse_unified(text: &str) -> Vec<FileDiff> {
    let mut files: Vec<FileDiff> = Vec::new();
    let (mut old, mut new) = (0u32, 0u32);
    for line in text.lines() {
        if line.starts_with("diff --git ") {
            files.push(FileDiff::default());
            continue;
        }
        let Some(file) = files.last_mut() else {
            continue;
        };
        if line.starts_with("new file mode") {
            file.new_file = true;
        } else if line.starts_with("deleted file mode") {
            file.deleted = true;
        } else if let Some(path) = line.strip_prefix("+++ ") {
            if path != "/dev/null" {
                file.path = strip_side(path);
            }
        } else if let Some(path) = line.strip_prefix("--- ") {
            if path != "/dev/null" && file.path.is_empty() {
                file.path = strip_side(path);
            }
            if path == "/dev/null" {
                file.new_file = true;
            }
        } else if let Some(rest) = line.strip_prefix("@@ ") {
            let (o, n, context) = hunk_header(rest);
            old = o;
            new = n;
            file.lines.push(DiffLine {
                kind: LineKind::Hunk,
                old: None,
                new: None,
                text: context,
            });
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
        } else if let Some(text) = line.strip_prefix(' ') {
            file.lines.push(DiffLine {
                kind: LineKind::Context,
                old: Some(old),
                new: Some(new),
                text: text.to_owned(),
            });
            old += 1;
            new += 1;
        } else if line.is_empty() && !file.lines.is_empty() {
            file.lines.push(DiffLine {
                kind: LineKind::Context,
                old: Some(old),
                new: Some(new),
                text: String::new(),
            });
            old += 1;
            new += 1;
        }
    }
    files.retain(|f| !f.path.is_empty());
    files
}

/// `b/src/x.rs` → `src/x.rs`.
fn strip_side(path: &str) -> String {
    let path = path.split('\t').next().unwrap_or(path);
    path.strip_prefix("a/")
        .or_else(|| path.strip_prefix("b/"))
        .unwrap_or(path)
        .to_owned()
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
    fn nothing_in_nothing_out() {
        assert!(parse_unified("").is_empty());
    }
}
