//! Highlighter tests: colouring of each kind of token.

use super::*;

#[test]
fn rust_colours_keywords_and_strings() {
    let out = hl(Lang::Rust, "fn main() { let s = \"hi\"; }", ON);
    assert!(out.contains(&kw("fn")), "{out:?}");
    assert!(out.contains(&kw("let")), "{out:?}");
    assert!(out.contains(&st("\"hi\"")), "{out:?}");
    assert!(!out.contains(&kw("main")), "identifiers are not keywords");
}

#[test]
fn numbers_and_comments_are_coloured() {
    let out = hl(Lang::Rust, "let x = 42; // answer", ON);
    assert!(out.contains(" 42;"), "numbers stay plain: {out:?}");
    assert!(out.contains(&cm("// answer")), "{out:?}");
    assert!(!hl(Lang::Rust, "x1", ON).contains('\x1b'));
}

#[test]
fn a_comment_marker_inside_a_string_is_text() {
    let out = hl(Lang::Rust, "let u = \"http://x\";", ON);
    assert!(out.contains(&st("\"http://x\"")), "{out:?}");
    assert!(!out.contains(&faint_sgr()));
}

#[test]
fn escaped_quotes_stay_inside_the_string() {
    let out = hl(Lang::Python, r#"x = "a\"b" + 1"#, ON);
    assert!(out.contains(&st(r#""a\"b""#)), "{out:?}");
}

#[test]
fn hash_comments_need_a_word_start() {
    assert!(hl(Lang::Shell, "ls # list", ON).contains(&cm("# list")));
    assert!(!hl(Lang::Shell, "echo $#", ON).contains(&faint_sgr()));
    assert!(hl(Lang::Python, "# top", ON).contains(&cm("# top")));
}

#[test]
fn block_comments_carry_across_lines() {
    let mut state = LineState::Normal;
    let first = highlight_line(Lang::C, "int a; /* start", &mut state, &lk(ON));
    assert_eq!(state, LineState::InBlockComment);
    assert!(first.contains(&cm("/* start")), "{first:?}");
    let mid = highlight_line(Lang::C, "still comment", &mut state, &lk(ON));
    assert_eq!(mid, cm("still comment"));
    let last = highlight_line(Lang::C, "end */ return 1;", &mut state, &lk(ON));
    assert_eq!(state, LineState::Normal);
    assert!(last.starts_with(&cm("end */")), "{last:?}");
    assert!(last.contains(&kw("return")), "{last:?}");
}

#[test]
fn sql_keywords_ignore_case_and_use_dash_comments() {
    let out = hl(Lang::Sql, "Select name FROM t -- all", ON);
    assert!(out.contains(&kw("Select")), "{out:?}");
    assert!(out.contains(&kw("FROM")), "{out:?}");
    assert!(out.contains(&cm("-- all")), "{out:?}");
}

#[test]
fn json_colours_strings_numbers_and_literals() {
    let out = hl(Lang::Json, "{\"a\": [1, null]}", ON);
    assert!(out.contains(&st("\"a\"")), "{out:?}");
    assert!(out.contains("[1, "), "numbers stay plain: {out:?}");
    assert!(out.contains(&kw("null")), "{out:?}");
}

#[test]
fn diff_colours_added_removed_and_hunk_lines() {
    assert_eq!(hl(Lang::Diff, "+added", ON), lk(ON).added("+added"));
    assert_eq!(hl(Lang::Diff, "-removed", ON), lk(ON).alert("-removed"));
    assert_eq!(hl(Lang::Diff, "@@ -1,2 +1,2 @@", ON), lk(ON).secondary("@@ -1,2 +1,2 @@"));
    assert_eq!(hl(Lang::Diff, " context", ON), lk(ON).faint(" context"));
}

#[test]
fn syntax_colours_come_from_the_palette_in_light_and_dark() {
    for p in [look::DARK, look::LIGHT] {
        let lk = Look::with(ON, ColorDepth::TrueColor, p);
        let out = highlight_line(Lang::Rust, "let s = \"hi\"; // c", &mut LineState::Normal, &lk);
        assert!(out.contains(&p.ink.sgr(ColorDepth::TrueColor)), "{out:?}");
        assert!(out.contains(&p.secondary.sgr(ColorDepth::TrueColor)), "{out:?}");
        assert!(out.contains(&p.faint.sgr(ColorDepth::TrueColor)), "{out:?}");
        for hue in ["\x1b[32m", "\x1b[33m", "\x1b[35m", "\x1b[36m"] {
            assert!(!out.contains(hue), "no stock ANSI hue: {out:?}");
        }
    }
}
