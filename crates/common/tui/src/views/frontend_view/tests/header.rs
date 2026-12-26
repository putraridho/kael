use super::*;

#[test]
fn the_header_shows_each_subscription_and_what_it_has_left() {
    use crate::app::screen_state::ProviderChip;
    let mut a = app();
    a.providers = vec![
        ProviderChip { shared: None, name: "claude".into(), used: Some(32), window: None, other: None, cooling: None, via: None, credit: None },
        ProviderChip { shared: None, name: "codex".into(), used: Some(85), window: None, other: None, cooling: None, via: None, credit: None },
        ProviderChip { shared: None, name: "gemini".into(), used: None, window: None, other: None, cooling: Some("1h20m".into()), via: Some("agy".into()), credit: None },
        ProviderChip { shared: None, name: "deepseek".into(), used: None, window: None, other: None, cooling: None, via: Some("deepseek".into()), credit: Some("$4.20 left".into()) },
    ];
    a.orchestrate = true;
    let header = render(&a, 160, Instant::now(), OFF).rows[0].clone();
    assert!(header.starts_with("KAEL ── /nonexistent ─"), "{header}");
    assert!(header.ends_with("─ auto · claude 32% · codex 85% · gemini (agy) cooling 1h20m · deepseek $4.20 left · workers on"), "the CLI is named only when it differs: {header}");
    assert_eq!(display_width(&header), 159, "the rule fills the row");
    let on = render(&a, 160, Instant::now(), ON).rows[0].clone();
    assert!(on.contains(&format!("{}85%{}", crate::render::look_tests::sgr::DECIDE, crate::render::look_tests::sgr::RESET)), "a plan window at 80% or more is amber: {on:?}");
    let narrow = render(&a, 90, Instant::now(), OFF).rows[0].clone();
    assert!(narrow.ends_with("─ auto · claude 32% · codex 85% · gemini (agy) cooling 1h20m"), "{narrow}");
    let narrower = render(&a, 70, Instant::now(), OFF).rows[0].clone();
    assert!(narrower.ends_with("─ auto · claude 32% · codex 85%"), "{narrower}");
    assert!(narrow.starts_with("KAEL ── /nonexistent ─"), "{narrow}");
}

#[test]
fn the_header_names_the_branch_the_folder_and_the_context_window() {
    let mut a = app();
    a.git = Some("main ±3".into());
    a.session_name = Some("parser".into());
    a.context = Some(30);
    let header = render(&a, 140, Instant::now(), OFF).rows[0].clone();
    assert!(header.starts_with("KAEL ── /nonexistent ── main ±3 ── \u{201c}parser\u{201d} ─"), "{header}");
    assert!(header.ends_with("─ auto · no provider ready · /doctor · context 30%"), "{header}");
    a.reading = Some("Codex");
    let reading = render(&a, 140, Instant::now(), OFF).rows[0].clone();
    assert!(reading.starts_with("KAEL ── /nonexistent ── main ±3 ── reading · Codex ── \u{201c}parser\u{201d} ─"), "{reading}");
    a.reading = None;
    a.context = Some(85);
    assert!(render(&a, 140, Instant::now(), OFF).rows[0].ends_with("context 85% · compacts at 90%"), "on by default, it compacts itself");
    let on = render(&a, 140, Instant::now(), ON).rows[0].clone();
    assert!(!on.contains(&format!("{}context", crate::render::look_tests::sgr::DECIDE)), "nothing for the person to decide, so not amber: {on:?}");
    a.compacts_next = true;
    assert!(render(&a, 140, Instant::now(), OFF).rows[0].ends_with("context 85% · compacts before next message"));
    a.compacts_next = false;
    a.compact_at = None;
    assert!(render(&a, 140, Instant::now(), OFF).rows[0].ends_with("context 85% · /compact"), "with it off, /compact is the person's");
    let on = render(&a, 140, Instant::now(), ON).rows[0].clone();
    assert!(on.contains(&format!("{}context 85% · /compact{}", crate::render::look_tests::sgr::DECIDE, crate::render::look_tests::sgr::RESET)), "{on:?}");
    let cut = render(&a, 103, Instant::now(), OFF).rows[0].clone();
    assert!(cut.starts_with("KAEL ── …") && cut.contains("main ±3") && cut.ends_with("auto · no provider ready · /doctor · context 85% · /compact"), "{cut}");
    let narrow = render(&a, 80, Instant::now(), OFF).rows[0].clone();
    assert!(narrow.starts_with("KAEL ── main ±3 ─") && !narrow.contains("parser") && narrow.ends_with("auto · no provider ready · /doctor · context 85% · /compact"), "{narrow}");
    a.place = "/private/var/folders/n0/j5fhc3d939n_f150v/T/jevux-rename/repo".into();
    a.context = None;
    let long = render(&a, 100, Instant::now(), OFF).rows[0].clone();
    assert!(long.contains("── …/") && long.contains("/jevux-rename/repo ── main ±3 ── \u{201c}parser\u{201d} ─") && long.ends_with("─ auto · no provider ready · /doctor"), "{long}");
    assert!(!long.contains('\x1b'));
}

#[test]
fn the_header_never_outgrows_the_row() {
    let mut a = app();
    a.git = Some("feature/very-long-branch-name ±12".into());
    a.session_name = Some("a long session name".into());
    a.context = Some(91);
    a.place = "/home/someone/Projects/deeply/nested/folder/for/the/project".into();
    for w in 20..=200 {
        let row = render(&a, w, Instant::now(), OFF).rows[0].clone();
        assert!(display_width(&row) <= w.saturating_sub(1).max(20), "{w}: {row}");
        assert!(row.starts_with("KAEL"), "{w}: {row}");
    }
}

#[test]
fn with_the_panel_up_the_header_leaves_plans_and_context_to_it() {
    use crate::app::screen_state::ProviderChip;
    let mut a = app();
    a.providers = vec![ProviderChip { shared: None, name: "claude".into(), used: Some(32), window: None, other: None, cooling: None, via: None, credit: None }];
    a.context = Some(30);
    let th = super::super::theme::Theme::new(OFF);
    let with_panel = crate::views::frontend_view::header::header_row(&a, 140, &th, true);
    assert!(with_panel.ends_with("─ auto") && !with_panel.contains("claude") && !with_panel.contains("context"), "said once, in the panel: {with_panel}");
    let without = crate::views::frontend_view::header::header_row(&a, 100, &th, false);
    assert!(without.ends_with("─ auto · claude 32% · context 30%"), "narrow, the header is the only place: {without}");
}
