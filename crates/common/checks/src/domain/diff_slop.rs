//! Deterministic diff-level slop & test-tampering checks (zero LLM tokens).

use std::collections::BTreeSet;

/// One deterministic slop or test-tampering finding; `line` 0 means the whole file or diff.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SlopFinding {
    pub path: String,
    pub line: usize,
    pub reason: String,
}

/// What the work was asked to be: how long its brief was and which files it named. The default
/// (no brief, no files) turns the size and scope checks off.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DiffScope {
    pub brief_words: usize,
    pub files: Vec<String>,
}

impl DiffScope {
    #[must_use]
    pub fn new(brief: &str, files: &[String]) -> Self {
        Self { brief_words: brief.split_whitespace().count(), files: files.to_vec() }
    }
}

const MAX_SHOWN: usize = 12;
const MIN_CHANGED_LINES: usize = 400;
const CHANGED_LINES_PER_BRIEF_WORD: usize = 20;
const MAX_WRAPPER_LINES: usize = 5;
const WHOLE_DIFF: &str = "(whole diff)";

struct FileLines<'a> {
    path: &'a str,
    added: Vec<(usize, &'a str)>,
    removed: Vec<(usize, &'a str)>,
}

/// Scans a unified `git diff` for unambiguous slop tells, test weakening, a diff far bigger
/// than its brief, files outside the ones the brief named, and thin private Rust functions
/// called exactly once. Returns findings in diff order; empty means clean.
#[must_use]
pub fn scan_unified_diff(diff: &str, scope: &DiffScope) -> Vec<SlopFinding> {
    let files = parse(diff);
    let mut findings = Vec::new();
    for file in &files {
        for (line, code) in &file.added {
            if let Some(reason) = check_added_line(file.path, code) {
                findings.push(finding(file.path, *line, reason));
            }
        }
    }
    findings.extend(removed_assertions(&files));
    findings.extend(oversized(&files, scope));
    findings.extend(out_of_scope(&files, scope));
    findings.extend(single_use_wrappers(&files));
    findings
}

/// Formats findings into a compact, machine-readable block for review/rejection.
#[must_use]
pub fn format_findings(findings: &[SlopFinding]) -> String {
    let mut lines: Vec<String> = findings
        .iter()
        .take(MAX_SHOWN)
        .map(|f| if f.line == 0 { format!("{}: {}", f.path, f.reason) } else { format!("{}:{}: {}", f.path, f.line, f.reason) })
        .collect();
    if findings.len() > MAX_SHOWN {
        lines.push(format!("(+{} more)", findings.len() - MAX_SHOWN));
    }
    lines.join("\n")
}

fn finding(path: &str, line: usize, reason: impl Into<String>) -> SlopFinding {
    SlopFinding { path: path.to_string(), line, reason: reason.into() }
}

fn parse(diff: &str) -> Vec<FileLines<'_>> {
    let mut files: Vec<FileLines<'_>> = Vec::new();
    let mut old_path: Option<&str> = None;
    let (mut old_left, mut new_left, mut line_no) = (0usize, 0usize, 0usize);
    for raw in diff.lines() {
        if old_left > 0 || new_left > 0 {
            let Some(file) = files.last_mut() else { break };
            if let Some(code) = raw.strip_prefix('+') {
                file.added.push((line_no, code));
                line_no += 1;
                new_left = new_left.saturating_sub(1);
            } else if let Some(code) = raw.strip_prefix('-') {
                file.removed.push((line_no, code));
                old_left = old_left.saturating_sub(1);
            } else if !raw.starts_with('\\') {
                line_no += 1;
                old_left = old_left.saturating_sub(1);
                new_left = new_left.saturating_sub(1);
            }
            continue;
        }
        if let Some(rest) = raw.strip_prefix("--- ") {
            old_path = Some(rest.strip_prefix("a/").unwrap_or(rest)).filter(|p| *p != "/dev/null");
        } else if let Some(rest) = raw.strip_prefix("+++ ") {
            let new_path = Some(rest.strip_prefix("b/").unwrap_or(rest)).filter(|p| *p != "/dev/null");
            if let Some(path) = new_path.or(old_path) {
                files.push(FileLines { path, added: Vec::new(), removed: Vec::new() });
            }
        } else if let Some((old, new, start)) = parse_hunk(raw) {
            (old_left, new_left, line_no) = (old, new, start.max(1));
        }
    }
    files
}

/// `@@ -a,b +c,d @@` as (old count, new count, new start); a missing count is 1.
fn parse_hunk(line: &str) -> Option<(usize, usize, usize)> {
    let after = line.strip_prefix("@@ ")?;
    let mut toks = after.split_whitespace();
    let (old, new) = (toks.next()?.strip_prefix('-')?, toks.next()?.strip_prefix('+')?);
    let count = |range: &str| range.split_once(',').map_or(Some(1), |(_, n)| n.parse().ok());
    let start = new.split(',').next()?.parse().ok()?;
    Some((count(old)?, count(new)?, start))
}

fn check_added_line(path: &str, code: &str) -> Option<&'static str> {
    let trimmed = code.trim_start();
    let test_file = is_test_file(path);

    if is_rust_file(path) {
        if test_file && trimmed.starts_with("#[ignore") {
            return Some("added #[ignore] to test");
        }
        if !test_file {
            if trimmed.starts_with("#[allow(") {
                return Some("added #[allow(...)] lint suppression");
            }
            if contains_call(code, "todo!(") || contains_call(code, "unimplemented!(") {
                return Some("left todo!/unimplemented! stub");
            }
        }
    } else if is_js_ts_file(path) {
        if test_file && (trimmed.contains(".skip(") || trimmed.starts_with("xit(") || trimmed.starts_with("xtest(")) {
            return Some("skipped test");
        }
        if !test_file {
            if trimmed.contains("@ts-ignore") || trimmed.contains("@ts-expect-error") {
                return Some("added TypeScript suppression comment");
            }
            if contains_as_any(code) {
                return Some("added `as any` type escape");
            }
        }
    } else if is_python_file(path) {
        if test_file && (trimmed.starts_with("@pytest.mark.skip") || trimmed.starts_with("@unittest.skip")) {
            return Some("skipped test");
        }
        if !test_file && code.contains("# type: ignore") {
            return Some("added `# type: ignore` suppression");
        }
    }
    None
}

/// Assertions are counted over the whole diff, so tests moved between files are not flagged.
fn removed_assertions(files: &[FileLines<'_>]) -> Option<SlopFinding> {
    let count = |lines: &[(usize, &str)]| lines.iter().filter(|(_, code)| is_assertion(code)).count();
    let removed: usize = files.iter().map(|f| count(&f.removed)).sum();
    let added: usize = files.iter().map(|f| count(&f.added)).sum();
    if removed <= added {
        return None;
    }
    let worst = files.iter().max_by_key(|f| count(&f.removed))?;
    let line = worst.removed.iter().find(|(_, code)| is_assertion(code)).map_or(0, |(line, _)| *line);
    Some(finding(worst.path, line, format!("removed {removed} assertion line(s) but added only {added}: tests got weaker")))
}

fn is_assertion(code: &str) -> bool {
    let trimmed = code.trim_start();
    !trimmed.starts_with("//") && !trimmed.starts_with('#') && (trimmed.contains("assert") || trimmed.contains("expect(") || trimmed.contains(".should"))
}

fn oversized(files: &[FileLines<'_>], scope: &DiffScope) -> Option<SlopFinding> {
    if scope.brief_words == 0 {
        return None;
    }
    let changed: usize = files.iter().map(|f| f.added.len() + f.removed.len()).sum();
    let limit = (scope.brief_words * CHANGED_LINES_PER_BRIEF_WORD).max(MIN_CHANGED_LINES);
    (changed > limit).then(|| {
        finding(WHOLE_DIFF, 0, format!("{changed} changed lines for a {}-word brief (limit {limit}): split it or cut what was not asked for", scope.brief_words))
    })
}

fn out_of_scope(files: &[FileLines<'_>], scope: &DiffScope) -> Vec<SlopFinding> {
    let hints: Vec<&str> = scope.files.iter().map(|h| h.trim_start_matches("./").trim_end_matches('/')).filter(|h| !h.is_empty()).collect();
    if hints.is_empty() {
        return Vec::new();
    }
    files
        .iter()
        .filter(|f| !is_test_file(f.path) && !is_lock_file(f.path) && !hints.iter().any(|h| near_hint(f.path, h)))
        .map(|f| finding(f.path, 0, "changed outside the files the brief named"))
        .collect()
}

fn near_hint(path: &str, hint: &str) -> bool {
    path == hint || path.strip_prefix(hint).is_some_and(|rest| rest.starts_with('/')) || parent(path) == parent(hint)
}

fn parent(path: &str) -> &str {
    path.rsplit_once('/').map_or("", |(dir, _)| dir)
}

fn is_lock_file(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path);
    name.ends_with(".lock") || name == "package-lock.json" || name == "pnpm-lock.yaml"
}

/// A new private function of at most [`MAX_WRAPPER_LINES`] lines that the diff calls
/// exactly once: a single-use wrapper that should be inlined. A new function cannot be called
/// from unchanged code, so the added lines hold all its callers.
fn single_use_wrappers(files: &[FileLines<'_>]) -> Vec<SlopFinding> {
    let removed_defs: Vec<&str> = files.iter().flat_map(|f| f.removed.iter()).filter_map(|(_, code)| any_fn_name(code)).collect();
    let mut findings = Vec::new();
    for file in files.iter().filter(|f| (is_rust_file(f.path) || is_js_ts_file(f.path) || is_python_file(f.path)) && !is_test_file(f.path)) {
        for (idx, (line, code)) in file.added.iter().enumerate() {
            if is_rust_file(file.path) && code.trim_start().starts_with("#[cfg(test)]") {
                break;
            }
            let Some(name) = private_fn_name(file.path, code) else { continue };
            if name == "main" || removed_defs.contains(&name) {
                continue;
            }
            let thin = if is_python_file(file.path) { is_thin_python(&file.added[idx..]) } else { is_thin(&file.added[idx..]) };
            if !thin {
                continue;
            }
            let mentions: usize = files.iter().flat_map(|f| f.added.iter()).map(|(_, c)| word_count(c, name)).sum();
            if mentions == 2 {
                findings.push(finding(file.path, *line, format!("new private fn `{name}` is a thin wrapper called once: inline it")));
            }
        }
    }
    findings
}

/// Returns `(path, line, name)` for newly added top-level helper functions in the diff
/// (excluding functions that also appeared in removed lines, and short/generic names).
#[must_use]
pub fn added_free_fn_names(diff: &str) -> Vec<(String, usize, String)> {
    let files = parse(diff);
    let removed_defs: BTreeSet<&str> = files.iter().flat_map(|f| f.removed.iter().filter_map(|(_, code)| top_level_fn_name(f.path, code))).collect();
    let mut out = Vec::new();
    for file in files.iter().filter(|f| !is_test_file(f.path)) {
        for (line, code) in &file.added {
            if is_rust_file(file.path) && code.trim_start().starts_with("#[cfg(test)]") {
                break;
            }
            if let Some(name) = top_level_fn_name(file.path, code) {
                if is_distinct_helper_name(name) && !removed_defs.contains(name) {
                    out.push((file.path.to_string(), *line, name.to_string()));
                }
            }
        }
    }
    out
}

/// Extracts top-level helper function names from a source file (`path` selects the language).
#[must_use]
pub fn extract_free_fn_names(source: &str, path: &str) -> BTreeSet<String> {
    if is_test_file(path) {
        return BTreeSet::new();
    }
    source
        .lines()
        .take_while(|line| !(is_rust_file(path) && line.trim_start().starts_with("#[cfg(test)]")))
        .filter_map(|line| top_level_fn_name(path, line))
        .filter(|name| is_distinct_helper_name(name))
        .map(str::to_string)
        .collect()
}

/// Flags newly added helper functions whose names already exist in `existing_names` (for example
/// from sibling files or already-merged workers).
#[must_use]
pub fn scan_duplicate_helpers(diff: &str, existing_names: &BTreeSet<String>) -> Vec<SlopFinding> {
    if existing_names.is_empty() {
        return Vec::new();
    }
    added_free_fn_names(diff)
        .into_iter()
        .filter(|(_, _, name)| existing_names.contains(name))
        .map(|(path, line, name)| finding(&path, line, format!("new helper `{name}` duplicates an existing function: reuse or consolidate")))
        .collect()
}

fn is_distinct_helper_name(name: &str) -> bool {
    name.len() >= 6 && !matches!(name, "helper" | "default" | "handle" | "create" | "update" | "delete" | "render" | "format")
}

fn top_level_fn_name<'a>(path: &str, code: &'a str) -> Option<&'a str> {
    if code.starts_with(char::is_whitespace) {
        return None;
    }
    if is_rust_file(path) {
        let rest = ["pub(crate) fn ", "pub(super) fn ", "pub fn ", "pub async fn ", "async fn ", "const fn ", "fn "]
            .iter()
            .find_map(|p| code.strip_prefix(p))?;
        ident(rest)
    } else if is_js_ts_file(path) {
        let rest = ["export async function ", "export function ", "async function ", "function "].iter().find_map(|p| code.strip_prefix(p))?;
        ident(rest)
    } else if is_python_file(path) {
        let rest = ["async def ", "def "].iter().find_map(|p| code.strip_prefix(p))?;
        let name = ident(rest)?;
        (!name.starts_with("__")).then_some(name)
    } else {
        None
    }
}

fn private_fn_name<'a>(path: &str, code: &'a str) -> Option<&'a str> {
    let trimmed = code.trim_start();
    if is_rust_file(path) {
        let rest = ["fn ", "async fn ", "const fn ", "unsafe fn "].iter().find_map(|p| trimmed.strip_prefix(p))?;
        ident(rest)
    } else if is_js_ts_file(path) {
        let rest = ["function ", "async function "].iter().find_map(|p| trimmed.strip_prefix(p))?;
        ident(rest)
    } else if is_python_file(path) {
        let rest = ["def ", "async def "].iter().find_map(|p| trimmed.strip_prefix(p))?;
        let name = ident(rest)?;
        (!name.starts_with("__")).then_some(name)
    } else {
        None
    }
}

fn any_fn_name(code: &str) -> Option<&str> {
    if let Some(idx) = code.find("fn ") {
        return ident(&code[idx + 3..]);
    }
    if let Some(idx) = code.find("function ") {
        return ident(&code[idx + 9..]);
    }
    code.find("def ").and_then(|idx| ident(&code[idx + 4..]))
}

fn ident(rest: &str) -> Option<&str> {
    let end = rest.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).unwrap_or(rest.len());
    (end > 0).then(|| &rest[..end])
}

/// Whether the function starting at `lines[0]` closes within [`MAX_WRAPPER_LINES`] consecutive
/// added lines.
fn is_thin(lines: &[(usize, &str)]) -> bool {
    let mut depth = 0i32;
    let mut opened = false;
    for (i, (line, code)) in lines.iter().enumerate().take(MAX_WRAPPER_LINES) {
        if i > 0 && *line != lines[i - 1].0 + 1 {
            return false;
        }
        for c in code.chars() {
            match c {
                '{' => (depth, opened) = (depth + 1, true),
                '}' => depth -= 1,
                ';' if !opened => return false,
                _ => {}
            }
        }
        if opened && depth <= 0 {
            return true;
        }
    }
    false
}

fn is_thin_python(lines: &[(usize, &str)]) -> bool {
    let Some((first_line, first_code)) = lines.first() else {
        return false;
    };
    let base_indent = first_code.len() - first_code.trim_start().len();
    let mut body_lines = 0usize;
    for (i, (line, code)) in lines.iter().enumerate().skip(1) {
        if *line != *first_line + i {
            return false;
        }
        let trimmed = code.trim();
        if trimmed.is_empty() {
            continue;
        }
        let indent = code.len() - code.trim_start().len();
        if indent <= base_indent {
            return body_lines > 0 && body_lines < MAX_WRAPPER_LINES;
        }
        body_lines += 1;
        if body_lines >= MAX_WRAPPER_LINES {
            return false;
        }
    }
    body_lines > 0 && body_lines < MAX_WRAPPER_LINES
}

fn word_count(hay: &str, word: &str) -> usize {
    let bytes = hay.as_bytes();
    let is_word = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    hay.match_indices(word)
        .filter(|(i, _)| {
            let before = *i == 0 || !is_word(bytes[i - 1]);
            let after = bytes.get(i + word.len()).is_none_or(|b| !is_word(*b));
            before && after
        })
        .count()
}

fn contains_call(code: &str, needle: &str) -> bool {
    let Some(idx) = code.find(needle) else {
        return false;
    };
    idx == 0 || !code.as_bytes()[idx - 1].is_ascii_alphanumeric() && code.as_bytes()[idx - 1] != b'_'
}

fn contains_as_any(code: &str) -> bool {
    let Some(idx) = code.find(" as any") else {
        return false;
    };
    let after = &code[idx + " as any".len()..];
    after.is_empty() || !after.as_bytes()[0].is_ascii_alphanumeric() && after.as_bytes()[0] != b'_'
}

fn is_test_file(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    lower.starts_with("tests/")
        || lower.contains("/tests/")
        || lower.contains("_test.")
        || lower.contains(".test.")
        || lower.contains(".spec.")
        || lower.ends_with("/tests.rs")
        || lower == "tests.rs"
}

fn is_rust_file(path: &str) -> bool {
    path.ends_with(".rs")
}

fn is_js_ts_file(path: &str) -> bool {
    path.ends_with(".ts") || path.ends_with(".tsx") || path.ends_with(".js") || path.ends_with(".jsx")
}

fn is_python_file(path: &str) -> bool {
    path.ends_with(".py")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scan(diff: &str) -> Vec<SlopFinding> {
        scan_unified_diff(diff, &DiffScope::default())
    }

    #[test]
    fn flags_rust_allow_todo_and_test_ignore() {
        let diff = "\
diff --git a/src/lib.rs b/src/lib.rs
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -10,0 +11,4 @@
+#[allow(dead_code)]
+fn helper() {
+    todo!(\"later\");
+}
diff --git a/tests/auth.rs b/tests/auth.rs
--- a/tests/auth.rs
+++ b/tests/auth.rs
@@ -5,0 +6,3 @@
+#[ignore]
+#[test]
+fn broken_case() {}
";
        let findings = scan(diff);
        assert_eq!(findings.len(), 3, "{findings:?}");
        assert_eq!(findings[0], finding("src/lib.rs", 11, "added #[allow(...)] lint suppression"));
        assert_eq!(findings[1], finding("src/lib.rs", 13, "left todo!/unimplemented! stub"));
        assert_eq!(findings[2], finding("tests/auth.rs", 6, "added #[ignore] to test"));
    }

    #[test]
    fn flags_ts_and_python_escapes_and_skips() {
        let diff = "\
diff --git a/src/app.ts b/src/app.ts
--- a/src/app.ts
+++ b/src/app.ts
@@ -1,0 +2,2 @@
+const x = val as any;
+// @ts-ignore
diff --git a/src/app.test.ts b/src/app.test.ts
--- a/src/app.test.ts
+++ b/src/app.test.ts
@@ -3,0 +4,1 @@
+it.skip('works', () => {});
diff --git a/app/main.py b/app/main.py
--- a/app/main.py
+++ b/app/main.py
@@ -1,0 +2,1 @@
+x = bad_call()  # type: ignore
";
        assert_eq!(scan(diff).len(), 4, "{:?}", scan(diff));
    }

    #[test]
    fn allows_clean_rust_code() {
        let diff = "\
diff --git a/src/lib.rs b/src/lib.rs
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,0 +2,3 @@
+pub fn add(a: i32, b: i32) -> i32 {
+    a + b
+}
";
        assert!(scan(diff).is_empty());
    }

    #[test]
    fn a_removed_line_starting_with_dashes_is_not_a_file_header() {
        let diff = "\
diff --git a/src/a.sql b/src/a.sql
--- a/src/a.sql
+++ b/src/a.sql
@@ -1,2 +1,1 @@
--- old comment
 select 1;
";
        let files = parse(diff);
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].removed, vec![(1, "-- old comment")]);
    }

    #[test]
    fn flags_net_removed_assertions_but_not_moved_ones() {
        let weakened = "\
diff --git a/tests/auth.rs b/tests/auth.rs
--- a/tests/auth.rs
+++ b/tests/auth.rs
@@ -3,2 +3,1 @@
-    assert_eq!(login(\"\"), Err(Empty));
-    assert!(login(\"x\").is_ok());
+    assert!(login(\"x\").is_ok() || true);
";
        let findings = scan(weakened);
        assert_eq!(findings.len(), 1, "{findings:?}");
        assert_eq!(findings[0].path, "tests/auth.rs");
        assert_eq!(findings[0].line, 3);

        let moved = "\
diff --git a/tests/a.rs b/tests/a.rs
--- a/tests/a.rs
+++ b/tests/a.rs
@@ -1,1 +0,0 @@
-    assert!(ok());
diff --git a/tests/b.rs b/tests/b.rs
--- a/tests/b.rs
+++ b/tests/b.rs
@@ -0,0 +1,1 @@
+    assert!(ok());
";
        assert!(scan(moved).is_empty(), "{:?}", scan(moved));
    }

    #[test]
    fn a_deleted_test_file_counts_as_removed_assertions() {
        let diff = "\
diff --git a/tests/auth.rs b/tests/auth.rs
deleted file mode 100644
--- a/tests/auth.rs
+++ /dev/null
@@ -1,1 +0,0 @@
-    assert!(ok());
";
        assert_eq!(scan(diff).len(), 1, "{:?}", scan(diff));
    }

    #[test]
    fn flags_a_diff_far_bigger_than_its_brief() {
        let body: String = (0..401).map(|i| format!("+let v{i} = {i};\n")).collect();
        let diff = format!("diff --git a/src/a.rs b/src/a.rs\n--- a/src/a.rs\n+++ b/src/a.rs\n@@ -0,0 +1,401 @@\n{body}");
        let short = DiffScope::new("fix the typo", &[]);
        let found = scan_unified_diff(&diff, &short);
        assert!(found.iter().any(|f| f.path == WHOLE_DIFF), "{found:?}");
        let long = DiffScope::new(&"word ".repeat(30), &[]);
        assert!(scan_unified_diff(&diff, &long).is_empty());
        assert!(scan_unified_diff(&diff, &DiffScope::default()).is_empty(), "no brief, no size check");
    }

    #[test]
    fn flags_files_outside_the_named_ones_but_not_neighbours_tests_or_locks() {
        let touch = |path: &str| format!("diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -1,0 +2,1 @@\n+x\n");
        let diff = ["src/auth/login.rs", "src/auth/mod.rs", "tests/login.rs", "Cargo.lock", "src/billing/tax.rs"].map(touch).concat();
        let scope = DiffScope::new("fix login", &["src/auth/login.rs".into()]);
        let found = scan_unified_diff(&diff, &scope);
        assert_eq!(found, vec![finding("src/billing/tax.rs", 0, "changed outside the files the brief named")]);
        let by_dir = DiffScope::new("fix billing", &["./src/billing/".into()]);
        assert!(!scan_unified_diff(&diff, &by_dir).iter().any(|f| f.path == "src/billing/tax.rs"));
    }

    #[test]
    fn flags_a_thin_private_fn_called_once() {
        let diff = "\
diff --git a/src/lib.rs b/src/lib.rs
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,0 +1,8 @@
+fn wrap(x: u8) -> u8 {
+    inner(x)
+}
+pub fn run() -> u8 {
+    wrap(1) + twice(2) + twice(3)
+}
+fn twice(x: u8) -> u8 { x * 2 }
+fn unused() -> u8 { 0 }
";
        let found = scan(diff);
        assert_eq!(found, vec![finding("src/lib.rs", 1, "new private fn `wrap` is a thin wrapper called once: inline it")]);
    }

    #[test]
    fn a_rewritten_or_long_fn_called_once_is_not_flagged() {
        let rewritten = "\
diff --git a/src/lib.rs b/src/lib.rs
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -1,1 +1,2 @@
-fn wrap(x: u8) -> u8 { x }
+fn wrap(x: u8) -> u8 { x + 1 }
+pub fn run() -> u8 { wrap(1) }
";
        assert!(scan(rewritten).is_empty(), "{:?}", scan(rewritten));
        let long = "\
diff --git a/src/lib.rs b/src/lib.rs
--- a/src/lib.rs
+++ b/src/lib.rs
@@ -0,0 +1,8 @@
+fn step(x: u8) -> u8 {
+    let a = x + 1;
+    let b = a * 2;
+    let c = b - 3;
+    c / 4
+}
+pub fn run() -> u8 { step(1) }
+
";
        assert!(scan(long).is_empty(), "{:?}", scan(long));
    }

    #[test]
    fn flags_js_and_python_thin_wrappers_and_duplicate_helpers() {
        let js_diff = "\
diff --git a/src/app.ts b/src/app.ts
--- a/src/app.ts
+++ b/src/app.ts
@@ -1,0 +1,6 @@
+function wrapVal(x: number) {
+    return inner(x);
+}
+export function runApp() {
+    return wrapVal(1);
+}
";
        assert_eq!(scan(js_diff), vec![finding("src/app.ts", 1, "new private fn `wrapVal` is a thin wrapper called once: inline it")]);

        let py_diff = "\
diff --git a/app/mod.py b/app/mod.py
--- a/app/mod.py
+++ b/app/mod.py
@@ -1,0 +1,4 @@
+def wrap_py(x):
+    return inner(x)
+def run_py():
+    return wrap_py(1)
";
        assert_eq!(scan(py_diff), vec![finding("app/mod.py", 1, "new private fn `wrap_py` is a thin wrapper called once: inline it")]);

        let dup_diff = "\
diff --git a/src/new_mod.rs b/src/new_mod.rs
--- a/src/new_mod.rs
+++ b/src/new_mod.rs
@@ -1,0 +1,3 @@
+fn parse_config_line(s: &str) -> &str {
+    s.trim()
+}
";
        let existing = extract_free_fn_names("pub fn parse_config_line(s: &str) -> &str { s }", "src/old_mod.rs");
        let dup_found = scan_duplicate_helpers(dup_diff, &existing);
        assert_eq!(dup_found, vec![finding("src/new_mod.rs", 1, "new helper `parse_config_line` duplicates an existing function: reuse or consolidate")]);
    }
}
