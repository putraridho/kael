use super::*;
use kael_changes::domain::diff_parse::LineKind;

#[test]
fn unified_has_line_numbers_markers_and_text_without_colour() {
    let out = render_diff(&parse(DIFF), &opts(80, Layout::Unified), OFF);
    no_esc(&out);
    let l = lines(&out);
    assert_eq!(l[0], format!("src/a.rs  +2 −1 {}", "┄".repeat(64)));
    assert_eq!(l[1], "@@ -9,4 +9,5 @@ fn main");
    assert_eq!(l[2], " 9   let a = 1;");
    assert_eq!(l[3], "10 - let total = price * 3;");
    assert_eq!(l[4], "10 + let total = price * quantity;");
    assert_eq!(l[5], "11 + let extra = 0;");
    assert_eq!(l[6], "12   done();");
}

#[test]
fn colour_adds_escapes_but_never_changes_the_text() {
    let plain = render_diff(&parse(DIFF), &opts(80, Layout::Unified), OFF);
    let coloured = render_diff(&parse(DIFF), &opts(80, Layout::Unified), ON);
    assert!(coloured.contains('\x1b'));
    let trimmed: Vec<String> = strip_ansi(&coloured).lines().map(|l| l.trim_end().to_string()).collect();
    assert_eq!(trimmed.join("\n"), plain);
}

#[test]
fn changed_words_are_bold_on_the_tint_and_context_is_syntax_coloured() {
    let out = render_diff(&parse(DIFF), &opts(80, Layout::Unified), ON);
    let removed = out.lines().find(|l| strip_ansi(l).contains("price * 3")).unwrap();
    assert!(removed.contains("\x1b[1m3"), "bold marks the word that changed: {removed:?}");
    assert!(!out.contains("\x1b[7m"), "nothing is filled: {out:?}");
    let lk = crate::render::look::Look::new(ON);
    assert!(removed.contains(&lk.alert("x")[..lk.alert("x").find('x').unwrap()]), "removed lines in alert: {removed:?}");
    let ctx = out
        .lines()
        .find(|l| strip_ansi(l).contains("let a = 1;"))
        .unwrap();
    assert!(
        ctx.contains("\x1b[") && ctx.matches('\x1b').count() > 4,
        "keywords and numbers coloured in {ctx:?}"
    );
}

#[test]
fn changed_lines_sit_on_the_look_tints_to_a_common_edge() {
    use super::paint::tinted;
    use crate::render::look::Look;
    use crate::render::ColorDepth;
    let lk = Look::with(ON, ColorDepth::TrueColor, crate::render::look::DARK);
    let del = tinted("old", LineKind::Removed, 20, &lk);
    let add = tinted("new", LineKind::Added, 20, &lk);
    assert!(del.contains("48;2;51;32;27") && del.contains("38;2;239;125;97"), "{del:?}");
    assert!(add.contains("48;2;31;42;28") && add.contains("38;2;156;203;138"), "{add:?}");
    assert_eq!(display_width(&del), 20, "the band runs to the edge");
    assert_eq!(tinted("same", LineKind::Context, 20, &lk), "same", "unchanged lines are not tinted");
    let off = Look::with(OFF, ColorDepth::TrueColor, crate::render::look::DARK);
    assert_eq!(tinted("old", LineKind::Removed, 20, &off), "old", "no tint and no padding without colour");
}
