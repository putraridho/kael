use super::*;

const TWO: &str = "diff --git a/src/a.rs b/src/a.rs\n--- a/src/a.rs\n+++ b/src/a.rs\n@@ -1,2 +1,2 @@\n keep\n-old\n+new\ndiff --git a/docs/b.md b/docs/b.md\n--- a/docs/b.md\n+++ b/docs/b.md\n@@ -1 +1,2 @@\n top\n+more\n";

#[test]
fn the_changes_screen_has_a_header_a_file_list_turns_the_diff_and_keys() {
    let files = parse(TWO);
    let turns = [
        TurnRow { number: 2, files: "docs/b.md".into(), added: 1, removed: 0 },
        TurnRow { number: 1, files: "src/a.rs".into(), added: 1, removed: 1 },
    ];
    let view = ChangesView { scope: "this session", files: &files, turns: &turns };
    let out = render_changes(&view, &opts(60, Layout::Unified), OFF);
    no_esc(&out);
    let l = lines(&out);
    assert_eq!(l[0], format!("CHANGES ── this session · 2 files · +2 −1 {}", "─".repeat(18)));
    assert_eq!(l[2], "▸ src/a.rs   +1 −1");
    assert_eq!(l[3], "  docs/b.md  +1");
    assert!(l[5].starts_with("BY TURN ─"), "{out}");
    assert_eq!(l[6], "  2  docs/b.md  +1");
    assert_eq!(l[7], "  1  src/a.rs  +1 −1");
    assert!(l.iter().any(|r| r.starts_with("src/a.rs  +1 −1 ┄")), "{out}");
    assert!(l.contains(&"2 + new"), "{out}");
    assert_eq!(*l.last().unwrap(), "/diff --split side by side   /diff --review review it");
    assert!(l.iter().all(|r| display_width(r) <= 60), "{out}");
}

#[test]
fn the_changes_screen_without_turns_has_no_turn_section_and_fits_any_width() {
    let files = parse(TWO);
    let view = ChangesView { scope: "last turn", files: &files, turns: &[] };
    for w in [20, 40, 120] {
        for style in [ON, OFF] {
            let out = render_changes(&view, &opts(w, Layout::Auto), style);
            assert!(!strip_ansi(&out).contains("BY TURN"));
            assert!(out.lines().all(|r| display_width(r) <= w), "{w}: {out}");
        }
    }
    let wide = render_changes(&view, &opts(120, Layout::Auto), OFF);
    assert!(wide.ends_with("/diff --unified one column   /diff --review review it   /undo undo the last turn"), "{wide}");
}
