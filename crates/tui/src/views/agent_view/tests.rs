use super::*;
use crate::render::Style;

fn lk() -> Look {
    Look::new(Style::off())
}

fn worker(id: &str, running: bool, asks: bool, age_ms: u64) -> WorkerChip {
    WorkerChip { id: id.into(), provider: "codex".into(), model: "gpt".into(), running, asks: asks.then(|| crate::app::screen_state::Asked { tool: "Bash".into(), detail: "rm -rf target".into(), answers_in_ms: None }), age_ms, tools: 3, ..Default::default() }
}

fn rows() -> Vec<Row> {
    vec![
        Row::from_worker(&worker("w1-1", true, true, 5_000), false, false, "api"),
        Row::from_worker(&worker("w1-2", true, false, 60_000), false, false, "api"),
        Row::from_worker(&worker("w1-3", false, false, 120_000), true, false, "web"),
        Row::saved("/s/a.json", "fix flaky test", 3 * 60 * 60 * 1000, false, "api", 12),
        Row::saved("/s/b.json", "old idea", 5 * DAY_MS, false, "web", 4),
        Row::saved("/s/c.json", "release notes", 2 * DAY_MS, true, "api", 9),
    ]
}

#[test]
fn rows_land_in_their_groups_in_order() {
    let rows = rows();
    let state = State::default();
    let heads: Vec<(Group, usize)> = state.lines(&rows).iter().filter_map(|l| if let Line::Header { group, count, .. } = l { Some((*group, *count)) } else { None }).collect();
    assert_eq!(heads, vec![(Group::Pinned, 1), (Group::NeedsYou, 1), (Group::Working, 1), (Group::Unread, 1), (Group::Recent, 1), (Group::Older, 1)]);
}

#[test]
fn a_question_beats_running_and_pinned_beats_both() {
    let asking = Row::from_worker(&worker("w1-1", true, true, 0), false, false, "");
    assert_eq!(asking.group, Group::NeedsYou);
    assert_eq!(asking.approval.as_deref(), Some("Bash rm -rf target"), "the digest names the call it asks about, not its last step");
    assert_eq!(Row::from_worker(&worker("w1-1", true, true, 0), false, true, "").group, Group::Pinned);
    assert_eq!(Row::from_worker(&worker("w1-1", false, false, 0), false, false, "").group, Group::Recent);
}

#[test]
fn filters_narrow_by_state_workspace_and_words() {
    let rows = rows();
    let f = Filter::parse("s:needs");
    assert_eq!(rows.iter().filter(|r| f.keeps(r)).count(), 1);
    let f = Filter::parse("w:web");
    assert_eq!(rows.iter().filter(|r| f.keeps(r)).count(), 2);
    let f = Filter::parse("flaky");
    assert_eq!(rows.iter().filter(|r| f.keeps(r)).map(|r| r.key.as_str()).collect::<Vec<_>>(), vec!["/s/a.json"]);
    assert!(Filter::parse("").is_empty());
    assert_eq!(Filter::parse("s:bogus").words, vec!["s:bogus"]);
}

#[test]
fn stepping_walks_the_rows_and_skips_headers() {
    let rows = rows();
    let mut state = State::default();
    state.step(&rows, 1);
    assert_eq!(state.selected.as_deref(), Some("/s/c.json"), "the first row is the pinned one");
    state.step(&rows, 1);
    assert_eq!(state.selected.as_deref(), Some("w1-1"));
    state.step(&rows, 99);
    assert_eq!(state.selected.as_deref(), Some("/s/b.json"), "stops at the last row");
    state.step(&rows, -99);
    assert_eq!(state.selected.as_deref(), Some("/s/c.json"));
}

#[test]
fn a_collapsed_group_shows_its_header_alone() {
    let rows = rows();
    let mut state = State::default();
    state.step(&rows, 1);
    state.step(&rows, 1);
    state.toggle_selected_group(&rows);
    assert!(state.collapsed.contains(&Group::NeedsYou));
    let lines = state.lines(&rows);
    assert!(lines.contains(&Line::Header { group: Group::NeedsYou, count: 1, collapsed: true }));
    assert_eq!(lines.iter().filter(|l| matches!(l, Line::Item(_))).count(), 5);
}

#[test]
fn the_list_draws_glyphs_ages_and_counts() {
    let rows = rows();
    let mut state = State::default();
    state.step(&rows, 1);
    state.step(&rows, 1);
    let text = list_rows(&rows, &state, 40, 20, &lk()).join("\n");
    assert!(text.contains("▾ Needs you  1"), "{text}");
    assert!(text.contains("◆"), "{text}");
    assert!(text.contains("○"), "{text}");
    assert!(text.contains("●"), "{text}");
    assert!(text.contains("▸ ◆ w1"), "the selected row is marked: {text}");
    assert!(text.contains("3h"), "{text}");
    assert!(list_rows(&rows, &state, 40, 6, &lk()).len() <= 6);
}

#[test]
fn the_digest_names_the_approval_and_the_keys() {
    let rows = rows();
    let digest = digest_rows(&rows[0], 60, Some("ran cargo test"), &lk()).join("\n");
    assert!(digest.contains("Approval"), "{digest}");
    assert!(digest.contains("allow once"), "{digest}");
    assert!(digest.contains("Context"), "{digest}");
    assert!(digest.contains("ran cargo test"), "{digest}");
}

#[test]
fn ages_read_short() {
    assert_eq!(short_age(10_000), "now");
    assert_eq!(short_age(5 * 60_000), "5m");
    assert_eq!(short_age(3 * 3_600_000), "3h");
    assert_eq!(short_age(5 * DAY_MS), "5d");
}

#[test]
fn layouts_step_and_stop_at_the_ends() {
    assert_eq!(Layout::List.prev(), Layout::List);
    assert_eq!(Layout::List.next().next().next(), Layout::Chat);
    assert_eq!(Layout::Chat.next(), Layout::Chat);
    assert!(Layout::SplitList.shows_list() && Layout::SplitList.shows_chat());
    assert!(!Layout::Chat.shows_list() && !Layout::List.shows_chat());
}

#[test]
fn the_footer_counts_what_needs_you() {
    assert_eq!(needing(&rows()), 1);
    assert_eq!(need_note(&rows(), &lk()).as_deref(), Some("⚑ 1 need you"));
    assert!(need_note(&rows()[1..2], &lk()).is_none());
}

#[test]
fn the_preview_is_the_last_step_on_one_line() {
    use kael_orchestration::domain::worker_step::WorkerStep as S;
    assert_eq!(latest_step(&[]), None);
    assert_eq!(latest_step(&[S::Said("done".into()), S::Tool("Bash cargo test".into())]).as_deref(), Some("→ Bash cargo test"));
    assert_eq!(latest_step(&[S::Result { ok: false, text: "exit 101\nmore".into() }]).as_deref(), Some("✗ exit 101"));
}
