//! What the agent changed: the per-file list, coloured diffs and tool-call lines, in the
//! look (`render::look`): paths secondary, counts green and alert, changed lines tinted.

use std::path::Path;

use crate::render::look::{dashed, Look};
use crate::render::style::Style;
use crate::render::text::one_line;
use crate::render::width::{clamp_width, display_width, truncate_start_to_width, truncate_to_width};

/// One changed file, from `git status`/`git diff --numstat`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileChange {
    /// `A`, `M`, `D`, `R` (or `?` for untracked, shown like `A`).
    pub status: char,
    pub path: String,
    pub added: u32,
    pub removed: u32,
}

/// Most files [`changes_block`] lists before saying "… and N more".
pub const MAX_CHANGE_ROWS: usize = 8;

/// Line counts as the look writes them: `+12` in green, `−4` in alert. A zero side is left
/// out (`+24`, `−3`); nothing at all when both are zero. Plain with colour off.
pub fn line_counts(added: usize, removed: usize, lk: &Look) -> String {
    let plus = (added > 0).then(|| lk.added(&format!("+{added}")));
    let minus = (removed > 0).then(|| lk.alert(&format!("−{removed}")));
    [plus, minus].into_iter().flatten().collect::<Vec<_>>().join(" ")
}

/// The compact per-file list under the summary: faint status letter, path italic and underlined
/// (cut from the left to fit), a dashed leader, then `+n −n` in green and alert, the
/// counts aligned. At most [`MAX_CHANGE_ROWS`] files, then `… and N more`. Empty string for
/// no files. No line is wider than `width`.
pub fn changes_block(files: &[FileChange], style: Style, width: usize) -> String {
    if files.is_empty() {
        return String::new();
    }
    let lk = Look::new(style);
    let width = clamp_width(width);
    let shown = &files[..files.len().min(MAX_CHANGE_ROWS)];
    let plain: Vec<(String, String)> = shown
        .iter()
        .map(|f| {
            let side = |n: u32, sign: char| if n == 0 { String::new() } else { format!("{sign}{n}") };
            (side(f.added, '+'), side(f.removed, '−'))
        })
        .collect();
    let plus_w = plain.iter().map(|(a, _)| display_width(a)).max().unwrap_or(0);
    let minus_w = plain.iter().map(|(_, r)| display_width(r)).max().unwrap_or(0);
    let counts_w = plus_w + minus_w + usize::from(plus_w > 0 && minus_w > 0);
    let fixed = 4 + if counts_w > 0 { 4 + counts_w } else { 0 };
    let budget = width.saturating_sub(fixed).max(1);
    let paths: Vec<String> = shown.iter().map(|f| truncate_start_to_width(&one_line(&f.path), budget)).collect();
    let path_w = paths.iter().map(|p| display_width(p)).max().unwrap_or(0);
    let mut lines: Vec<String> = Vec::new();
    for ((f, path), (plus, minus)) in shown.iter().zip(&paths).zip(&plain) {
        let mut line = format!("  {} {}", lk.faint(&f.status.to_string()), lk.link(path));
        if !plus.is_empty() || !minus.is_empty() {
            let leader = 2 + path_w - display_width(path);
            let pad_plus = " ".repeat(plus_w - display_width(plus));
            let gap = if plus_w > 0 && minus_w > 0 { " " } else { "" };
            let counts = format!("{pad_plus}{}{gap}{}", lk.added(plus), lk.alert(minus));
            line.push_str(&format!(" {} {}", dashed(leader, &lk), counts.trim_end()));
        }
        lines.push(truncate_to_width(&line, width));
    }
    if files.len() > shown.len() {
        lines.push(lk.faint(&format!("  … and {} more", files.len() - shown.len())));
    }
    lines.join("\n")
}

/// A unified diff in the look: file headers secondary, `@@` hunks faint, `+` lines in green
/// on the added tint, `-` lines in alert on the removed tint. Line structure (including a
/// trailing newline) is preserved; a disabled style returns the text unchanged.
pub fn diff_colorize(text: &str, style: Style) -> String {
    if !style.enabled {
        return text.to_string();
    }
    let lk = Look::new(style);
    const HEADERS: [&str; 8] = ["diff ", "index ", "--- ", "+++ ", "new file", "deleted file", "similarity ", "rename "];
    text.split('\n')
        .map(|line| {
            let body = line.strip_suffix('\r').unwrap_or(line);
            if HEADERS.iter().any(|h| body.starts_with(h)) {
                lk.secondary(line)
            } else if body.starts_with("@@") {
                lk.faint(line)
            } else if body.starts_with('+') {
                lk.add_line(line)
            } else if body.starts_with('-') {
                lk.del_line(line)
            } else {
                line.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}


fn is_path_char(c: char) -> bool {
    c.is_alphanumeric() || "/._-~+@%".contains(c)
}

/// `text` with absolute paths inside `project_dir` made relative to it (`/p/src/a.rs` →
/// `src/a.rs`, `/p` → `.`). A sibling directory that merely starts with the same name
/// (`/p2/x`) is left alone.
pub fn relativize_paths(text: &str, project_dir: &Path) -> String {
    let dir = project_dir.to_string_lossy();
    let dir = dir.trim_end_matches('/');
    if dir.is_empty() {
        return text.to_string();
    }
    let (mut out, mut last) = (String::new(), 0);
    for (i, _) in text.match_indices(dir) {
        if i < last || text[..i].chars().next_back().is_some_and(is_path_char) {
            continue;
        }
        let after = &text[i + dir.len()..];
        match after.chars().next() {
            Some('/') => {
                out.push_str(&text[last..i]);
                if after[1..].chars().next().is_none_or(|c| !is_path_char(c)) {
                    out.push('.');
                }
                last = i + dir.len() + 1;
            }
            Some(c) if is_path_char(c) => {}
            _ => {
                out.push_str(&text[last..i]);
                out.push('.');
                last = i + dir.len();
            }
        }
    }
    out.push_str(&text[last..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::{strip_ansi, MIN_WIDTH};
    use crate::render::test_facts::*;

    #[test]
    fn changes_block_lists_and_aligns() {
        let files = vec![fc('M', "src/a.rs", 12, 4), fc('A', "src/very_long_name.rs", 3, 0), fc('D', "old.txt", 0, 20)];
        assert_eq!(
            changes_block(&files, OFF, 80),
            "  M src/a.rs ┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄ +12 −4\n  A src/very_long_name.rs ┄┄  +3\n  D old.txt ┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄┄     −20"
        );
        assert_eq!(changes_block(&[], OFF, 80), "");
        assert_eq!(changes_block(&[fc('M', "logo.png", 0, 0)], OFF, 80), "  M logo.png");
    }

    #[test]
    fn changes_block_caps_at_eight() {
        let files: Vec<FileChange> = (0..11).map(|i| fc('M', &format!("f{i}.rs"), 1, 1)).collect();
        let s = changes_block(&files, OFF, 60);
        let ls = lines(&s);
        assert_eq!(ls.len(), MAX_CHANGE_ROWS + 1);
        assert_eq!(ls[MAX_CHANGE_ROWS], "  … and 3 more");
        assert!(!s.contains("f8.rs"));
        let exact: Vec<FileChange> = files.into_iter().take(8).collect();
        assert!(!changes_block(&exact, OFF, 60).contains("more"));
    }

    #[test]
    fn changes_block_respects_width() {
        let files = vec![
            fc('M', "src/some/really/deep/directory/structure/with/a/file_name.rs", 120, 400),
            fc('A', "日本語/ファイル.rs", 1, 0),
            fc('M', "a\x1b[31m.rs", 1, 1),
        ];
        for w in [MIN_WIDTH, 24, 30, 40, 60, 100] {
            for style in [ON, OFF] {
                for l in changes_block(&files, style, w).split('\n') {
                    assert!(display_width(l) <= w, "{l:?} at {w}");
                }
            }
        }
        let s = changes_block(&files[..1], OFF, 40);
        assert!(s.contains("…") && s.contains("file_name.rs"), "{s}");
        no_esc(&changes_block(&files, OFF, 40));
    }

    #[test]
    fn changes_block_colours_only_the_counts() {
        let files = vec![fc('A', "a", 1, 0), fc('M', "m", 1, 0), fc('D', "d", 0, 1), fc('?', "u", 0, 0), fc('R', "r", 0, 0)];
        let s = changes_block(&files, ON, 60);
        let lk = Look::new(ON);
        for letter in ["A", "M", "D", "?", "R"] {
            assert!(s.contains(&lk.faint(letter)), "status {letter} is faint: {s:?}");
        }
        assert!(s.contains(&lk.link("a")), "paths are italic and underlined: {s:?}");
        assert!(s.contains(&lk.added("+1")) && s.contains(&lk.alert("−1")), "{s:?}");
        assert!(!s.contains("−0"), "a zero side is left out: {s:?}");
        assert_eq!(strip_ansi(&s), changes_block(&files, OFF, 60));
    }

    #[test]
    fn line_counts_leave_out_a_zero_side() {
        let lk = Look::new(OFF);
        assert_eq!(line_counts(18, 4, &lk), "+18 −4");
        assert_eq!(line_counts(24, 0, &lk), "+24");
        assert_eq!(line_counts(0, 3, &lk), "−3");
        assert_eq!(line_counts(0, 0, &lk), "");
    }

    #[test]
    fn diff_colours() {
        let diff = "diff --git a/x b/x\nindex 1..2 100644\n--- a/x\n+++ b/x\n@@ -1,2 +1,2 @@\n context\n-old\n+new\n";
        let s = diff_colorize(diff, ON);
        let ls = lines(&s);
        let lk = Look::new(ON);
        assert_eq!(ls[0], lk.secondary("diff --git a/x b/x"));
        assert_eq!(ls[2], lk.secondary("--- a/x"));
        assert_eq!(ls[3], lk.secondary("+++ b/x"));
        assert_eq!(ls[4], lk.faint("@@ -1,2 +1,2 @@"));
        assert_eq!(ls[5], " context");
        assert_eq!(ls[6], lk.del_line("-old"));
        assert_eq!(ls[7], lk.add_line("+new"));
        assert!(s.ends_with('\n'), "a trailing newline survives");
        assert_eq!(strip_ansi(&s), diff);
        assert_eq!(diff_colorize(diff, OFF), diff);
        assert_eq!(diff_colorize("", ON), "");
        assert_eq!(diff_colorize("+a\r\n", ON), format!("{}\n", Look::new(ON).add_line("+a\r")));
    }
}
