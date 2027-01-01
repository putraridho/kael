use super::*;
use crate::app::screen_state::Asked;
use crate::render::strip_ansi;

fn lk() -> Look {
    Look::new(Style::off())
}

fn worker(id: &str, running: bool, asks: bool) -> WorkerChip {
    let mut w = WorkerChip { id: id.into(), provider: "codex".into(), model: "gpt".into(), running, age_ms: 62_000, activity: Some("Edit src/a.rs".into()), ..Default::default() };
    w.asks = asks.then(|| Asked { tool: "Bash".into(), detail: "rm -rf target".into(), answers_in_ms: None });
    w.state = if running { WorkerState::Running } else { WorkerState::Done };
    w.part.title = format!("part of {id}");
    w
}

fn past(id: &str, ok: bool) -> Earlier {
    Earlier { id: id.into(), provider: "claude".into(), model: "sonnet".into(), part: "docs".into(), ok, why: (!ok).then(|| "quota".into()), wall_ms: 72_000, files: 2, ago: "2h ago".into() }
}

fn team() -> Vec<WorkerChip> {
    vec![worker("w7-1", false, false), worker("w7-2", true, false), worker("w7-3", true, true)]
}

#[test]
fn what_needs_the_person_comes_first_then_working_finished_and_earlier() {
    let rows = rows(&team(), &[past("w7-0", false)]);
    let got: Vec<(&str, Group)> = rows.iter().map(|r| (r.name.as_str(), r.group)).collect();
    assert_eq!(got, [("w3", Group::NeedsYou), ("w2", Group::Working), ("w1", Group::Finished), ("w0", Group::Earlier)]);
    assert_eq!(rows[0].says, "asks · Bash rm -rf target");
    assert_eq!((rows[1].says.as_str(), rows[1].time.as_str()), ("Editing src/a.rs", "1:02"));
    assert_eq!(rows[3].says, "failed after 1m12s: quota");
    let mut left = worker("w7-4", true, true);
    left.asks.as_mut().unwrap().answers_in_ms = Some(24_000);
    assert_eq!(super::rows(&[left], &[])[0].time, "no in 0:24", "its rules answer soon");
    assert_eq!(summary(&rows), "1 working · 1 needs you");
}

#[test]
fn a_worker_on_screen_keeps_its_short_name_and_is_not_listed_twice() {
    let rows = rows(&team(), &[past("w7-2", true), past("w5-2", true), past("w5-9", true)]);
    let names: Vec<&str> = rows.iter().map(|r| r.name.as_str()).collect();
    assert_eq!(names, ["w3", "w2", "w1", "w5-2", "w9"], "an older w2 goes by its whole id");
    let same: Vec<String> = super::rows(&[worker("w7-1", true, false), worker("w8-1", true, false)], &[past("w6-1", true), past("w6-4", true), past("w5-4", true)]).into_iter().map(|r| r.name).collect();
    assert_eq!(same, ["w7-1", "w8-1", "w6-1", "w4", "w5-4"], "one name never means two workers");
}

#[test]
fn a_failed_worker_says_why_and_a_grilled_one_says_so() {
    let mut failed = worker("w1-1", false, false);
    failed.state = WorkerState::Failed;
    failed.failure = Some("hit its\nlimit".into());
    let mut grilled = worker("w1-2", true, false);
    grilled.grilling = true;
    let mut away = worker("w1-3", false, false);
    away.away = Some(Away::Finished);
    let mut landed = worker("w1-4", false, false);
    landed.collected = true;
    let says: Vec<String> = rows(&[failed, grilled, away, landed], &[]).into_iter().map(|r| r.says).collect();
    assert_eq!(says, ["its work is being grilled", "failed: hit its limit", "done, waiting for the planner · while you were away", "done"]);
}

#[test]
fn it_opens_on_what_needs_the_person_and_the_switch_is_one_step_above_the_list() {
    let team = team();
    let mut state = State::open(&team);
    let rows = state.listed(&team);
    assert_eq!(state.at, At::Worker("w7-3".into()));
    state.step(&rows, 1);
    assert_eq!(state.at, At::Worker("w7-2".into()));
    state.step(&rows, isize::MIN);
    assert_eq!(state.at, At::Switch);
    state.step(&rows, -1);
    assert_eq!(state.at, At::Switch, "it stays inside the list");
    state.step(&rows, isize::MAX);
    assert_eq!(state.at, At::Worker("w7-1".into()));
    assert_eq!(State::open(&[]).at, At::Switch);
}

#[test]
fn a_worker_that_left_the_list_leaves_nothing_selected_until_an_arrow() {
    let team = team();
    let mut state = State { at: At::Worker("gone".into()), ..State::default() };
    let rows = state.listed(&team);
    assert!(state.current(&rows).is_none());
    assert!(!keys_row(&state, &rows, true, None, 200, &lk()).contains("turn off"));
    state.settle(&rows);
    assert_eq!(state.at, At::Nothing, "never the worker that asks next");
    state.step(&rows, 1);
    assert_eq!(state.at, At::Worker("w7-3".into()));
    state.at = At::Nothing;
    state.step(&rows, -1);
    assert_eq!(state.at, At::Switch);
}

#[test]
fn finding_keeps_what_matches_in_any_column() {
    let team = team();
    let found = |find: &str| State { find: find.into(), ..State::default() }.listed(&team).into_iter().map(|r| r.name).collect::<Vec<_>>();
    assert_eq!(found("w7-2"), ["w2"], "its part");
    assert_eq!(found("codex rm"), ["w3"], "who it is and what it asks");
    assert_eq!(found("finished"), ["w1"], "its group");
    assert!(found("nope").is_empty());
}

#[test]
fn the_list_shows_the_switch_and_scrolls_to_the_selected_worker() {
    let team: Vec<WorkerChip> = (1..=30).map(|i| worker(&format!("w7-{i}"), true, false)).collect();
    let mut state = State::open(&team);
    let rows = state.listed(&team);
    state.step(&rows, isize::MAX);
    for height in [1, 2, 3, 8, 20, 60] {
        let drawn = list_rows(&rows, &state, true, 60, height, &lk());
        assert_eq!(drawn.len(), height);
        assert!(drawn[0].starts_with("  Split big tasks across workers") && drawn[0].ends_with(" on"), "{drawn:#?}");
        assert!(height < 2 || drawn.iter().any(|r| r.starts_with("▸ ▶ w30")), "{height}: {drawn:#?}");
        assert_eq!(drawn.iter().any(|r| r.starts_with("  ↑ ") && r.ends_with(" more")), height == 8 || height == 20, "{height}: {drawn:#?}");
    }
    for at in 0..=30 {
        state.step(&rows, isize::MIN);
        state.step(&rows, at);
        let drawn = list_rows(&rows, &state, true, 60, 12, &lk());
        assert!(drawn.iter().any(|r| r.starts_with('▸')), "{at}: {drawn:#?}");
        assert!(at > 5 || drawn[11].starts_with("  ↓ "), "{at}: {drawn:#?}");
    }
    state.step(&rows, isize::MIN);
    assert!(list_rows(&rows, &state, false, 60, 8, &lk())[0].starts_with("▸ Split"));
}

#[test]
fn rows_fit_every_width_with_and_without_colour() {
    let team = team();
    let state = State::open(&team);
    let rows = rows(&team, &[past("w7-0", false)]);
    let rule = TeamRule { cutoff: 0.6, top_only: true, planner: Some("opus".into()) };
    for width in [20, 24, 40, 60, 100, 200] {
        for style in [Style::off(), Style::on()] {
            let lk = Look::new(style);
            let mut drawn = list_rows(&rows, &state, true, width, 20, &lk);
            drawn.extend(switch_rows(true, Some(&rule), width, &lk));
            drawn.push(keys_row(&state, &rows, true, None, width, &lk));
            drawn.extend(agents_text(&team, &[past("w7-0", true)], false, width, style).lines().map(String::from));
            for row in drawn {
                assert!(display_width(&row) <= width, "{width}: {:?}", strip_ansi(&row));
            }
        }
    }
}

#[test]
fn an_empty_list_says_how_workers_come_or_that_they_are_off() {
    let state = State::default();
    let text = |on| list_rows(&[], &state, on, 60, 12, &lk()).join("\n");
    assert!(text(true).contains("Ask for something with several"), "{}", text(true));
    assert!(text(false).contains("  off") && text(false).contains("the switch is off"), "{}", text(false));
    let find = State { find: "x".into(), ..State::default() };
    assert!(list_rows(&[], &find, true, 60, 12, &lk()).join("\n").contains("No worker matches."));
}

#[test]
fn the_keys_are_the_ones_that_work_and_the_way_out_always_fits() {
    let team = team();
    let mut state = State::open(&team);
    let rows = state.listed(&team);
    assert_eq!(keys_row(&state, &rows, true, Some(true), 200, &lk()), "[y] allow   [n] refuse   [enter] open   [s] stop   [↑↓] move   [/] find   [esc] close");
    assert_eq!(keys_row(&state, &rows, true, Some(false), 60, &lk()), "[enter] read it all   [s] stop   [↑↓] move   [esc] close", "no answer before it was read");
    for (width, last) in [(65, "[s] stop   [esc] close"), (52, "[enter] open   [esc] close"), (12, "[esc] close")] {
        let narrow = keys_row(&state, &rows, true, Some(true), width, &lk());
        assert!(narrow.ends_with(last), "{width}: {narrow}");
    }
    state.step(&rows, isize::MAX);
    assert_eq!(keys_row(&state, &rows, true, None, 200, &lk()), "[enter] read   [↑↓] move   [/] find   [esc] close");
    state.at = At::Switch;
    assert!(keys_row(&state, &rows, true, None, 200, &lk()).starts_with("[enter] turn off"));
    assert!(keys_row(&state, &rows, false, None, 200, &lk()).starts_with("[enter] turn on"));
}

#[test]
fn printed_it_lists_the_workers_and_the_lines_to_type() {
    let text = agents_text(&team(), &[past("w7-0", true)], true, 80, Style::off());
    assert!(text.starts_with("━━ AGENTS ─") && text.lines().next().unwrap().ends_with("1 working · 1 needs you"), "{text}");
    for part in ["  Split big tasks across workers                                              on\n", "NEEDS YOU ─", "WORKING ─", "FINISHED ─", "EARLIER ─", "✓ w0", "done in 1m12s · 2 files", "/agents w3 shows what it did", "/agents off stops splitting tasks"] {
        assert!(text.contains(part), "{part}: {text}");
    }
    assert!(!text.contains('▸'), "nothing is selected on paper: {text}");
    let none = agents_text(&[], &[], false, 80, Style::off());
    assert!(none.contains("no workers running") && none.contains("/agents on splits big tasks again") && !none.contains("shows what"), "{none}");
    assert_eq!(strip_ansi(&agents_text(&team(), &[], true, 80, Style::on())), agents_text(&team(), &[], true, 80, Style::off()));
}

#[test]
fn printed_it_warns_of_two_finished_workers_on_one_file() {
    let both: Vec<WorkerChip> = ["w7-1", "w7-2"].iter().map(|id| WorkerChip { files: vec!["docs/a.md".into()], ..worker(id, false, false) }).collect();
    assert!(agents_text(&both, &[], true, 80, Style::off()).contains("w1 and w2 both changed docs/a.md"));
}
