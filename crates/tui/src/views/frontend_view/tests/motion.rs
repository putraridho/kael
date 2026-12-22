//! How the screen moves a moment after a change, and that it lands exactly on the still screen.

use super::full::full_app;
use super::*;
use crate::render::look::Look;
use crate::render::motion::{self, Motion};
use std::time::Duration;

fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}

/// `a` drawn full screen at `t`, as plain text.
fn plain(a: &App, t: Instant) -> Vec<String> {
    render_full(a, 140, 30, t, ON).0.rows.iter().map(|r| strip_ansi(r)).collect()
}

/// The same app kept still: what every motion must land on.
fn still(a: &mut App, t: Instant) -> Vec<String> {
    a.motion = Motion::STILL;
    let rows = render_full(a, 140, 30, t, ON).0.rows;
    a.motion = Motion::MOVING;
    rows
}

#[test]
fn a_sheet_dims_the_screen_draws_its_rule_from_the_centre_then_lands_on_the_still_sheet() {
    let mut a = full_app();
    a.motion = Motion::MOVING;
    let t0 = Instant::now();
    a.observe(t0);
    a.on_front(FrontMsg::Sheet(format!("{}\nmodel   turns\nopus    3", crate::render::look::menu_top("cost", "1 turn", 60, &Look::new(ON)))));
    a.observe(t0);
    let rule_at = still(&mut a, t0).iter().position(|r| strip_ansi(r).contains("━━ COST")).expect("the sheet");
    let early = plain(&a, t0 + ms(20));
    assert!(!early.iter().any(|r| r.contains("COST") || r.contains("turns")), "the screen dims first: {early:#?}");
    let mid = plain(&a, t0 + motion::SCRIM_STEP * 2 + ms(60));
    let drawn = mid[rule_at].matches(['━', '─']).count();
    let whole = strip_ansi(&still(&mut a, t0)[rule_at]).matches(['━', '─']).count();
    assert!(drawn > 0 && drawn < whole, "the rule is part drawn: {:?}", mid[rule_at]);
    assert!(!mid[rule_at].trim_start().starts_with('━'), "from the centre, not the left: {:?}", mid[rule_at]);
    let done = render_full(&a, 140, 30, t0 + motion::OPEN_TIME, ON).0.rows;
    assert_eq!(done, still(&mut a, t0 + motion::OPEN_TIME), "it lands on the still sheet");
}

#[test]
fn a_new_chat_row_inks_in_through_the_steps_then_shows_as_painted() {
    let mut a = full_app();
    a.motion = Motion::MOVING;
    let t0 = Instant::now();
    let lk = Look::new(ON);
    a.show_at(&lk.ink("a new answer"), t0);
    let row = |t: Instant| render_full(&a, 140, 30, t, ON).0.rows.into_iter().find(|r| strip_ansi(r).contains("a new answer")).expect("the row");
    assert!(row(t0).contains(&lk.empty("a new answer")), "it lands empty: {:?}", row(t0));
    assert!(row(t0 + ms(50)).contains(&lk.faint("a new answer")));
    assert!(row(t0 + ms(90)).contains(&lk.secondary("a new answer")));
    assert!(row(t0 + motion::BLOCK_TIME).contains(&lk.ink("a new answer")));
    assert!(render_full(&a, 140, 30, t0, ON).0.rows.iter().any(|r| strip_ansi(r).starts_with("three ")));
}

#[test]
fn the_rows_of_a_block_ink_in_one_after_another() {
    let mut a = full_app();
    a.motion = Motion::MOVING;
    let t0 = Instant::now();
    let lk = Look::new(ON);
    a.show_at(&lk.ink("first\nsecond\nthird"), t0);
    let at = |t: Instant, text: &str| render_full(&a, 140, 30, t, ON).0.rows.into_iter().find(|r| strip_ansi(r).starts_with(text)).unwrap_or_default();
    let t = t0 + ms(45);
    assert!(at(t, "first").contains(&lk.faint("first")) && at(t, "third").contains(&lk.empty("third")), "the first leads");
}

#[test]
fn an_answer_already_shown_as_it_was_written_does_not_ink_in_again() {
    let mut a = full_app();
    a.motion = Motion::MOVING;
    a.on_front(FrontMsg::AnswerDelta("the answer".into()));
    a.on_front(FrontMsg::AnswerReset);
    let t0 = Instant::now();
    a.show_at("the answer", t0);
    assert_eq!(a.transcript.ages(30, t0).iter().flatten().count(), 0);
}

#[test]
fn a_card_draws_its_rule_from_the_left_and_inks_in() {
    let mut a = app();
    a.motion = Motion::MOVING;
    let t0 = Instant::now();
    a.observe(t0);
    a.on_front(FrontMsg::Confirm { question: "Undo the last turn?".into(), reply: std::sync::mpsc::channel().0 });
    a.observe(t0);
    let card = |t: Instant| render(&a, 80, t, ON).rows.iter().map(|r| strip_ansi(r)).collect::<Vec<_>>();
    let rule = card(t0 + ms(60)).into_iter().find(|r| r.starts_with("──")).expect("the rule starts at the left");
    assert!(rule.trim_end().chars().count() < 40, "a third drawn: {rule:?}");
    let done = render(&a, 80, t0 + motion::BLOCK_TIME, ON).rows;
    a.motion = Motion::STILL;
    assert_eq!(done, render(&a, 80, t0 + motion::BLOCK_TIME, ON).rows);
}

/// A team app whose `w0` just became ready to review and whose claude plan just hit its limit.
fn team_moving(t0: Instant) -> App {
    use crate::app::screen_state::{ProviderChip, WorkerChip};
    let mut a = full_app();
    a.motion = Motion::MOVING;
    let wk = |id: &str, running: bool| WorkerChip { id: id.into(), provider: "codex".into(), running, age_ms: 9_000, ..Default::default() };
    a.providers = vec![ProviderChip { shared: None, name: "claude".into(), used: Some(40), window: None, other: None, cooling: None, via: None, credit: None }];
    a.set_workers(vec![wk("w1", true), wk("w0", true)], t0 - Duration::from_secs(5));
    a.observe(t0 - Duration::from_secs(5));
    a.set_workers(vec![wk("w1", true), wk("w0", false)], t0);
    a.providers[0].cooling = Some("1h 12m".into());
    a.observe(t0);
    a
}

#[test]
fn a_worker_ready_to_review_blinks_twice_and_a_plan_at_its_limit_three_times() {
    let t0 = Instant::now();
    let a = team_moving(t0);
    let panel = |t: Instant| plain(&a, t).iter().filter_map(|r| r.split_once(" ┊ ").map(|(_, p)| p.to_string())).collect::<Vec<_>>();
    let mark = |t: Instant| panel(t).iter().any(|r| r.starts_with("◆ w0"));
    let limit = |t: Instant| panel(t).iter().any(|r| r.contains("cools in 1h 12m"));
    let half = motion::BLINK_HALF;
    let marks: Vec<bool> = (0..6).map(|h| mark(t0 + half * h + ms(5))).collect();
    assert_eq!(marks, [false, true, false, true, true, true], "off and on twice, then it stays");
    let limits: Vec<bool> = (0..8).map(|h| limit(t0 + half * h + ms(5))).collect();
    assert_eq!(limits, [false, true, false, true, false, true, true, true], "three times for a limit");
}

#[test]
fn a_new_worker_flashes_then_inks_in_on_the_strip_and_in_the_panel() {
    use crate::app::screen_state::WorkerChip;
    let mut a = full_app();
    a.motion = Motion::MOVING;
    let t0 = Instant::now();
    let wk = |id: &str| WorkerChip { id: id.into(), provider: "codex".into(), running: true, age_ms: 9_000, ..Default::default() };
    a.set_workers(vec![wk("w0")], t0 - Duration::from_secs(5));
    a.observe(t0 - Duration::from_secs(5));
    a.set_workers(vec![wk("w0"), wk("w1")], t0);
    a.observe(t0);
    let rows = render_full(&a, 140, 30, t0 + ms(10), ON).0.rows;
    assert!(rows.iter().any(|r| r.contains("\x1b[7m") && strip_ansi(r).contains("▶ w1")), "reverse video for a moment");
    let later = render_full(&a, 140, 30, t0 + motion::FLASH + ms(10), ON).0.rows;
    assert!(!later.iter().any(|r| r.contains("\x1b[7m▶")), "then it inks in");
    let narrow = render_full(&a, 100, 30, t0 + ms(10), ON).0.rows;
    assert!(narrow.iter().any(|r| r.contains("\x1b[7m") && strip_ansi(r).contains("▶ w1")), "the strip flashes too: {narrow:#?}");
}

#[test]
fn the_mode_word_is_erased_and_typed_in_the_footer() {
    let mut a = app();
    a.motion = Motion::MOVING;
    let t0 = Instant::now();
    a.observe(t0);
    a.mode = kael_approval::domain::mode::Mode::Plan;
    a.observe(t0);
    let footer = |t: Instant| strip_ansi(render(&a, 80, t, ON).rows.last().unwrap());
    assert!(footer(t0 + ms(17)).starts_with("ED "), "{:?}", footer(t0 + ms(17)));
    assert!(footer(t0 + ms(52)).starts_with("PL "), "{:?}", footer(t0 + ms(52)));
    assert!(footer(t0 + motion::swap_time(4, 4)).starts_with("PLAN "));
}

#[test]
fn a_still_screen_shows_the_last_frame_at_once() {
    let t0 = Instant::now();
    let mut a = team_moving(t0);
    a.on_front(FrontMsg::Sheet("━━ COST ──\nmodel".into()));
    a.show_at("a new answer", t0);
    a.observe(t0);
    let settled = render_full(&a, 140, 30, t0 + Duration::from_secs(2), ON).0.rows;
    a.motion = Motion::STILL;
    assert_eq!(render_full(&a, 140, 30, t0, ON).0.rows, settled, "reduced motion: the final state, at once");
    assert_eq!(Motion::for_style(OFF), Motion::STILL);
    assert!(render_full(&a, 140, 30, t0, OFF).0.rows.iter().all(|r| !r.contains('\x1b')));
}

#[test]
fn the_header_rules_draw_in_from_the_left_on_the_first_frames() {
    let mut a = full_app();
    a.motion = Motion::MOVING;
    let t0 = Instant::now();
    a.observe(t0);
    let settled = still(&mut a, t0)[0].clone();
    let whole = strip_ansi(&settled);
    let header = |t: Instant| plain(&a, t)[0].clone();
    let rules = |t: Instant| header(t).matches('─').count();
    assert_eq!(rules(t0), 0, "no rule yet: {:?}", header(t0));
    assert!(header(t0).starts_with("KAEL ") && header(t0).contains("main ±3"), "the words show at once: {:?}", header(t0));
    let mid = header(t0 + motion::RULE_DRAW / 2);
    assert!(mid.starts_with("KAEL ── ") && rules(t0 + motion::RULE_DRAW / 2) < whole.matches('─').count(), "part drawn, from the left: {mid:?}");
    let drawn: Vec<usize> = (0..=180).step_by(15).map(|t| rules(t0 + ms(t))).collect();
    assert!(drawn.windows(2).all(|p| p[0] <= p[1]), "it only grows: {drawn:?}");
    assert_eq!(render_full(&a, 140, 30, t0 + motion::RULE_DRAW, ON).0.rows[0], settled, "it lands on the still header");
}

#[test]
fn the_panel_folds_in_four_steps_into_the_strips_and_unfolds_as_the_terminal_widens() {
    let mut a = full_app();
    a.motion = Motion::MOVING;
    let t0 = Instant::now() - Duration::from_secs(5);
    a.cols = 140;
    a.observe(t0);
    a.cols = 100;
    let t1 = t0 + Duration::from_secs(1);
    a.observe(t1);
    let at = |a: &App, t: Instant| render_full(a, 100, 30, t, ON).0.rows.iter().map(|r| strip_ansi(r)).collect::<Vec<_>>();
    let panel = |rows: &[String]| rows.iter().find_map(|r| r.find(" ┊ ").map(|i| 99 - r[..i].chars().count() - 3));
    let steps: Vec<Option<usize>> = (0..5).map(|s| panel(&at(&a, t1 + motion::FOLD_STEP * s + ms(5)))).collect();
    assert_eq!(steps, [Some(34), Some(26), Some(17), Some(9), None], "four steps to nothing");
    let plans = |rows: &[String]| rows.iter().any(|r| r == "codex 71%");
    let folding = at(&a, t1 + ms(5));
    assert!(!plans(&folding), "the strips wait for the fold: {folding:#?}");
    assert!(folding.iter().any(|r| r.contains(" ┊ PLANS ──")), "{folding:#?}");
    assert_eq!(at(&a, t1 + ms(5)).len(), 30);
    let lk = Look::new(ON);
    let strip = |t: Instant| render_full(&a, 100, 30, t, ON).0.rows.into_iter().find(|r| strip_ansi(r) == "codex 71%").expect("the plans strip");
    assert_eq!(strip(t1 + motion::FOLD_TIME), lk.empty("codex 71%"), "then the strip inks in");
    let done = render_full(&a, 100, 30, t1 + motion::FOLD_INTO_STRIP, ON).0.rows;
    a.motion = Motion::STILL;
    assert_eq!(done, render_full(&a, 100, 30, t1, ON).0.rows, "it lands on the still narrow screen");
    a.motion = Motion::MOVING;
    a.cols = 140;
    let t2 = t1 + Duration::from_secs(1);
    a.observe(t2);
    let wide = |t: Instant| render_full(&a, 140, 30, t, ON).0.rows.iter().map(|r| strip_ansi(r)).collect::<Vec<_>>();
    let shown = |rows: &[String]| rows.iter().find_map(|r| r.find(" ┊ ").map(|i| 139 - r[..i].chars().count() - 3));
    let grows: Vec<Option<usize>> = (0..5).map(|s| shown(&wide(t2 + motion::FOLD_STEP * s + ms(5)))).collect();
    assert_eq!(grows, [Some(0), Some(9), Some(17), Some(26), Some(34)]);
    assert_eq!(render_full(&a, 140, 30, t2 + motion::FOLD_TIME, ON).0.rows, still(&mut a, t2 + motion::FOLD_TIME));
}

#[test]
fn a_still_screen_neither_folds_nor_draws_its_header() {
    let mut a = full_app();
    let t0 = Instant::now();
    a.cols = 140;
    a.observe(t0);
    a.cols = 100;
    a.observe(t0);
    assert!(!a.needs_ticks(), "reduced motion or no colour: no frames");
    let rows = render_full(&a, 100, 30, t0, ON).0.rows;
    assert!(rows.iter().any(|r| strip_ansi(r) == "codex 71%") && strip_ansi(&rows[0]).contains("──"), "{rows:#?}");
}

#[test]
fn full_screen_welcome_staggers_ink_in_and_draws_try_rule_from_the_left() {
    let mut a = full_app();
    a.motion = Motion::MOVING;
    let t0 = Instant::now();
    a.observe(t0);
    let settled = still(&mut a, t0);
    let lk = Look::new(ON);

    // Locate the welcome title, TRY section rule, and last try item in the settled frame.
    let title_idx = settled.iter().position(|r| strip_ansi(r).contains("What are we working on?")).expect("welcome title");
    let try_idx = settled.iter().position(|r| strip_ansi(r).contains("TRY ─")).expect("TRY rule");
    let resume_idx = settled.iter().position(|r| strip_ansi(r).contains("/resume")).expect("resume row");

    // At t = 0: title begins in Role::Empty, later try items haven't arrived yet, and TRY rule has 0 drawn cells while keeping "TRY" intact.
    let f0 = render_full(&a, 140, 30, t0, ON).0.rows;
    assert!(f0[title_idx].contains(&lk.empty("       What are we working on?")), "title starts empty: {:?}", f0[title_idx]);
    assert!(!strip_ansi(&f0[resume_idx]).contains("/resume"), "later welcome rows stagger in: {:?}", f0[resume_idx]);
    let try_0 = strip_ansi(&f0[try_idx]);
    assert!(try_0.contains("TRY") && !try_0.contains('─'), "TRY label stays intact while rule starts undrawn: {try_0:?}");

    // Early frame (t0 + 15ms): "TRY" is NEVER sliced mid-word, while its `─` rule starts growing smoothly left-to-right.
    let try_early = strip_ansi(&render_full(&a, 140, 30, t0 + ms(15), ON).0.rows[try_idx]);
    let try_whole = strip_ansi(&settled[try_idx]);
    let drawn_early = try_early.matches('─').count();
    let drawn_whole = try_whole.matches('─').count();
    assert!(try_early.contains("TRY ─"), "TRY must never be sliced mid-word on early frames: {try_early:?}");
    assert!(drawn_early > 0 && drawn_early < drawn_whole / 2, "rule starts smoothly from the left: {drawn_early}/{drawn_whole}");

    // Mid-entrance (~90ms): TRY rule is about half drawn across its own width even on a 140-col screen.
    let f_mid = render_full(&a, 140, 30, t0 + motion::RULE_DRAW / 2, ON).0.rows;
    let try_mid = strip_ansi(&f_mid[try_idx]);
    let drawn_mid = try_mid.matches('─').count();
    assert!(drawn_mid > drawn_early && drawn_mid < drawn_whole, "TRY rule draws progressively: {drawn_mid}/{drawn_whole} ({try_mid:?})");
    assert!(try_mid.contains("TRY ─"), "draws from the left: {try_mid:?}");

    // At BLOCK_TIME: every welcome row in the chat pane lands identically on the still screen.
    let chat_col = |row: &str| row.split(" \x1b[38;2;52;51;47m┊\x1b[0m ").next().unwrap_or(row).to_string();
    let f_done = render_full(&a, 140, 30, t0 + motion::BLOCK_TIME, ON).0.rows;
    let done_chat: Vec<String> = f_done[title_idx..=resume_idx].iter().map(|r| chat_col(r)).collect();
    let still_chat: Vec<String> = settled[title_idx..=resume_idx].iter().map(|r| chat_col(r)).collect();
    assert_eq!(done_chat, still_chat);

    // Motion::STILL settles immediately at t0 (and Style::off() has zero escapes).
    a.motion = Motion::STILL;
    assert_eq!(render_full(&a, 140, 30, t0, ON).0.rows[title_idx..=resume_idx], settled[title_idx..=resume_idx]);
    let off = render_full(&a, 140, 30, t0, OFF).0.rows;
    assert!(off.iter().all(|r| !r.contains('\x1b')));
    assert!(off[try_idx].contains("TRY ─"));
}

#[test]
fn welcome_resume_row_with_rule_glyph_is_not_misclassified_as_a_section_rule() {
    let mut a = full_app();
    a.last_session = Some(("fix ─ rule".into(), "1h ago".into()));
    a.motion = Motion::MOVING;
    let t0 = Instant::now();
    a.observe(t0);
    let settled = still(&mut a, t0);
    let resume_idx = settled.iter().position(|r| strip_ansi(r).contains("fix ─ rule")).expect("resume row");

    // At t0 + 15ms the resume row has not staggered in yet (it must stagger as a normal row,
    // NOT appear immediately as a section rule drawing `─`).
    let early = strip_ansi(&render_full(&a, 140, 30, t0 + ms(15), ON).0.rows[resume_idx]);
    assert!(!early.contains("/resume") && !early.contains("fix"), "resume row must stagger normally: {early:?}");

    // Once staggered in (at BLOCK_TIME), the saved session title with `─` renders intact.
    let done = strip_ansi(&render_full(&a, 140, 30, t0 + motion::BLOCK_TIME, ON).0.rows[resume_idx]);
    assert!(done.contains("› /resume   fix ─ rule · 1h ago"), "{done:?}");
}

#[test]
fn full_screen_input_underline_draws_left_to_right_and_settles_at_rule_draw() {
    let mut a = full_app();
    a.motion = Motion::MOVING;
    let t0 = Instant::now();
    a.observe(t0);
    let settled = still(&mut a, t0);
    // Input underline is the row right above the footer (second-to-last row of the 30-row frame).
    let rule_idx = settled.len() - 2;
    let whole = strip_ansi(&settled[rule_idx]).matches('─').count();
    assert!(whole > 20, "settled input underline must span width: {:?}", settled[rule_idx]);

    // At t = 0: zero rule cells drawn.
    let f0 = render_full(&a, 140, 30, t0, ON).0.rows;
    assert_eq!(strip_ansi(&f0[rule_idx]).matches('─').count(), 0, "underline starts blank: {:?}", f0[rule_idx]);

    // Halfway through RULE_DRAW: starts at left edge and grows monotonically.
    let mid_plain = strip_ansi(&render_full(&a, 140, 30, t0 + motion::RULE_DRAW / 2, ON).0.rows[rule_idx]);
    assert!(mid_plain.starts_with('─'), "draws from the left edge: {mid_plain:?}");
    let mid_count = mid_plain.matches('─').count();
    assert!(mid_count > 0 && mid_count < whole, "part drawn: {mid_count}/{whole}");

    let counts: Vec<usize> = (0..=180)
        .step_by(20)
        .map(|t| strip_ansi(&render_full(&a, 140, 30, t0 + ms(t), ON).0.rows[rule_idx]).matches('─').count())
        .collect();
    assert!(counts.windows(2).all(|w| w[0] <= w[1]), "monotonic growth: {counts:?}");

    // At RULE_DRAW: lands identically on the still underline.
    let done = render_full(&a, 140, 30, t0 + motion::RULE_DRAW, ON).0.rows;
    assert_eq!(done[rule_idx], settled[rule_idx]);

    // Under Motion::STILL: settled immediately at t0.
    a.motion = Motion::STILL;
    assert_eq!(render_full(&a, 140, 30, t0, ON).0.rows[rule_idx], settled[rule_idx]);
}
