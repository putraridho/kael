use super::*;
use crate::views::agent_workers::conflicts::*;

#[test]
fn conflicts_name_files_two_workers_touch_and_ignore_cancelled_ones() {
    let mut a = w("w1", WorkerState::Done);
    a.files = vec!["src/a.rs".into(), "src/b.rs".into()];
    let mut b = w("w2", WorkerState::Running);
    b.files = vec!["src/b.rs".into()];
    let mut c = w("w3", WorkerState::Cancelled);
    c.files = vec!["src/a.rs".into()];
    let cs = file_conflicts(&[a.clone(), b, c]);
    assert_eq!(cs, vec![Conflict { path: "src/b.rs".into(), workers: vec!["w1".into(), "w2".into()] }]);
    let warn = conflict_warning(&cs, OFF).unwrap_or_default();
    assert!(warn.starts_with("  ── SAME FILE, TWO WORKERS ── src/b.rs"), "{warn}");
    assert!(warn.contains("w1, w2 changed it") && warn.contains("will conflict"));
    assert_eq!(conflict_warning(&file_conflicts(&[a]), OFF), None);
}

fn card(selected: usize) -> ConflictCard {
    let side = |id: &str, who: &str, what: &str, hunk: &[&str]| ConflictSide { worker: id.into(), who: who.into(), what: what.into(), hunk: hunk.iter().map(|s| s.to_string()).collect() };
    ConflictCard {
        path: "docs/importer.md".into(),
        sides: vec![side("w1", "codex", "added an example", &["+ ```rust", "+     .retries(3);"]), side("w2", "agy", "rewrote the section", &["- Retries are not supported.", "+ ## Retries"])],
        planner: "opus".into(),
        suggestion: Some("keep both: w2's section, w1's example".into()),
        selected,
    }
}

#[test]
fn the_conflict_card_shows_both_hunks_side_by_side_and_the_choices() {
    let c = conflict_card(&card(0), 90, OFF);
    let rows: Vec<&str> = c.lines().collect();
    assert!(rows[0].starts_with("── SAME FILE, TWO WORKERS ──") && rows[0].ends_with("─ docs/importer.md"), "{c}");
    assert_eq!(crate::render::display_width(rows[0]), 90);
    assert!(rows[1].contains("w1 codex · added an example") && rows[1].contains("┆ w2 agy · rewrote the section"), "{c}");
    assert!(rows[3].contains("+     .retries(3);") && rows[3].contains("┆ + ## Retries"), "{c}");
    assert!(c.contains("  opus   keep both: w2's section, w1's example"), "{c}");
    assert!(rows.last().unwrap().starts_with("  ▸ [m] let opus merge   [1] keep w1   [2] keep w2   [o] open both"), "{c}");
    for l in conflict_card(&card(2), 50, OFF).lines() {
        assert!(crate::render::display_width(l) <= 50, "{l:?}");
    }
    assert!(conflict_card(&card(2), 50, OFF).contains("  [1] keep w1 ▸ [2] keep w2"));
}

#[test]
fn the_conflict_card_paints_the_rule_amber_and_hunks_on_tints() {
    let on = conflict_card(&card(0), 90, ON);
    let plain = crate::render::strip_ansi(&on);
    assert!(plain.starts_with("── SAME FILE, TWO WORKERS ──") && plain.contains("+     .retries(3);"), "{plain}");
    use crate::render::look_tests::sgr::*;
    let rows: Vec<&str> = on.lines().collect();
    assert!(rows[0].starts_with(DECIDE), "the rule is amber: {:?}", rows[0]);
    assert!(on.contains(&format!("{ON_ADD}{ADDED}+")), "an added line is green on the added tint: {on:?}");
    assert!(on.contains(&format!("{ON_DEL}{ALERT}-")), "a removed line is rust on the removed tint: {on:?}");
}
