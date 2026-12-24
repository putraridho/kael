use super::*;
use crate::render::{display_width, strip_ansi};
use crate::views::agent_orch::review::*;

fn round() -> ReviewRound {
    ReviewRound {
        round: 2,
        of: 3,
        checks: vec![Check { name: "cargo test".into(), passed: true }, Check { name: "cargo clippy".into(), passed: false }],
        followups: vec!["fix the lint in lexer.rs".into()],
    }
}

#[test]
fn review_view_shows_title_rule_verdict_checks_and_keys() {
    let v = review_view(&round(), 60, OFF);
    let rows: Vec<&str> = v.lines().collect();
    assert_eq!(rows[0], format!("       REVIEW {} round 2 of 3", "─".repeat(53 - 20)));
    assert_eq!(rows[1], "");
    assert!(rows[2].starts_with("       PLANNER SAYS ─"), "{v}");
    assert_eq!(&rows[3..5], ["       ✗ 1 failed", "       ↳ fix the lint in lexer.rs"]);
    assert!(rows[6].starts_with("       CHECKS ─"), "{v}");
    assert_eq!(&rows[7..9], ["       ✓ cargo test", "       ✗ cargo clippy"]);
    assert_eq!(rows[10], "       [a] accept   [c] ask for changes   [v] open diff");
    let ok = ReviewRound { checks: vec![], followups: vec![], ..round() };
    assert!(review_view(&ok, 80, OFF).contains("looks right · all checks pass"));
    let on = strip_ansi(&review_view(&round(), 60, ON));
    assert_eq!(on.lines().take(10).collect::<Vec<_>>(), &rows[..10], "colour changes only the keycaps");
    for l in review_view(&round(), 24, ON).lines() {
        assert!(display_width(l) <= 24, "{l:?}");
    }
}

#[test]
fn savings_meter_matches_the_spec_example_and_admits_losses() {
    let s = Spend { planner_usd: 0.50, workers_usd: 0.30, solo_usd: 1.40 };
    assert_eq!(s.saved_pct(), Some(43));
    assert_eq!(savings_meter(&s, OFF), "       $0.80 planner $0.50 · workers $0.30 · saved 43% against $1.40 on opus alone");
    let worse = Spend { planner_usd: 1.0, workers_usd: 0.5, solo_usd: 1.0 };
    assert!(savings_meter(&worse, OFF).contains("cost 50% more than $1.00 on opus alone"));
    assert_eq!(Spend { solo_usd: 0.0, ..s }.saved_pct(), None);
    assert_eq!(strip_ansi(&savings_meter(&s, ON)), savings_meter(&s, OFF));
}
