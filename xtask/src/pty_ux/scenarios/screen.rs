//! Scenarios: full screen, streaming, thinking, status line, resize, provider probes.

use super::prelude::*;
use crate::pty_ux::vt::{Vt, CONT};
use crate::pty_ux::Fail;
use std::collections::BTreeSet;

pub(super) const SCENARIOS: &[Scenario] = &[
    scenario!(the_terminal_is_restored_when_the_program_ends),
    scenario!(full_screen_draws_header_chat_and_box_and_leaves_the_terminal_clean),
    scenario!(a_streamed_answer_is_drawn_before_the_turn_ends),
    scenario!(thinking_shows_the_whole_reasoning_when_turned_on_and_the_choice_is_kept),
    scenario!(claude_and_codex_are_asked_for_their_reasoning_only_while_thinking_is_on),
    scenario!(the_status_line_is_one_row_on_a_narrow_terminal_whatever_columns_says),
    scenario!(the_status_line_follows_a_resize_in_the_middle_of_a_turn),
    scenario!(a_slow_provider_probe_is_retried_in_the_background_applied_after_the_turn_and_reported_then),
    scenario!(a_slow_provider_probe_that_finishes_at_the_prompt_is_reported_at_the_next_input),
    scenario!(mouse_wheel_scrolls_the_chat_and_an_arrow_still_recalls_history),
    scenario!(a_skipped_call_is_picked_from_the_list_and_queues_behind_a_turn),
    scenario!(a_long_skipped_call_is_shown_whole_during_a_turn_and_runs_after_it_without_a_card),
    scenario!(a_sheet_opens_over_the_full_screen_and_esc_or_q_closes_it),
    scenario!(a_sheet_opens_with_its_rule_drawn_a_few_cells_at_a_time),
    scenario!(the_header_draws_in_and_the_panel_folds_as_the_terminal_narrows),
    scenario!(a_picker_opens_over_the_full_screen_and_enter_applies_the_choice),
    scenario!(a_picker_opened_during_a_turn_sets_the_model_at_once_and_quit_stops_first),
    scenario!(diff_opens_a_full_screen_viewer_that_esc_closes),
    scenario!(enter_on_a_removed_command_says_so_instead_of_taking_the_menus_first_row),
    scenario!(the_side_panel_names_each_workers_part_and_the_worker_view_switches_with_arrows),
    scenario!(left_on_an_empty_box_reaches_the_workers_and_esc_comes_back_through_the_list),
    scenario!(a_running_workers_view_messages_answers_stops_and_restarts_it_through_its_pilot_files),
    scenario!(agents_lists_only_this_conversations_workers_marks_what_ran_while_away_and_enter_opens_one),
    scenario!(agents_answers_finds_stops_and_switches_without_leaving_the_list),
    scenario!(a_file_another_conversation_changed_during_the_turn_is_not_listed_shown_or_undone),
];

const FULL: &[(&str, Option<&str>)] = &[("JEV_INLINE", None)];

pub(super) fn full_screen(w: &World, name: &str, cols: u16, rows: u16) -> R<Pty> {
    Pty::start(w, &[&w.repo], name, Some(w.env(FULL)), cols, rows)
}

fn cursor_left_hidden(raw: &str) -> bool {
    rfind_i(raw, "\x1b[?25l") > rfind_i(raw, "\x1b[?25h")
}

fn the_terminal_is_restored_when_the_program_ends(w: &World) -> R {
    let mut p = Pty::new(w, &[&w.repo], "restore")?;
    prompt_ready(&mut p, 15)?;
    p.send("slow work please\r")?;
    wait_prompt(&mut p, 25, "the prompt after a slow turn")?;
    quit_with_ctrl_d(&mut p)?;
    if cursor_left_hidden(&text(&p.raw)) {
        fail!("the cursor was left hidden at exit");
    }
    Ok(())
}

fn full_screen_draws_header_chat_and_box_and_leaves_the_terminal_clean(w: &World) -> R {
    let mut p = full_screen(w, "fullscreen", 130, 34)?;
    p.expect("ask anything", 15, "the input")?;
    p.send("explain the code quick\r")?;
    p.expect(ANSWER, 20, "the answer in the chat pane")?;
    p.settle(0.5)?;
    let raw = text(&p.raw);
    for (needle, what) in [
        ("\x1b[?1049h", "the alternate screen"),
        ("\x1b[?1000h", "mouse reporting"),
        ("\x1b[?1002h", "mouse drags (selection)"),
        ("\x1b[?1006h", "SGR mouse encoding"),
        ("\x1b[1;1H", "rows drawn in place"),
        ("workers on", "the header row"),
    ] {
        if !raw.contains(needle) {
            fail!("full screen should use {what} ({needle:?}):\n{}", p.tail());
        }
    }
    p.send("\x1b[5~")?;
    p.settle(0.4)?;
    if after_last(&p.printed(), ANSWER).contains("[5~") {
        fail!("PageUp was typed into the box");
    }
    p.send("\x04")?;
    let code = p.wait_exit(10)?;
    if code != 0 {
        fail!("Ctrl-D should exit with 0, got {code}");
    }
    let raw = text(&p.raw);
    let undone = |on: &str, off: &str| rfind_i(&raw, off) < rfind_i(&raw, on);
    if undone("\x1b[?1000h", "\x1b[?1000l") || undone("\x1b[?1006h", "\x1b[?1006l") || undone("\x1b[?1002h", "\x1b[?1002l") {
        fail!("mouse reporting was not turned off at exit");
    }
    if undone("\x1b[?1049h", "\x1b[?1049l") {
        fail!("the alternate screen was not left at exit");
    }
    if cursor_left_hidden(&raw) {
        fail!("the cursor was left hidden at exit");
    }
    Ok(())
}

fn a_streamed_answer_is_drawn_before_the_turn_ends(w: &World) -> R {
    let mut p = full_screen(w, "stream", 130, 34)?;
    p.expect("ask anything", 15, "the input")?;
    p.send("streamtest please\r")?;
    p.expect("STREAMCHUNKONE", 10, "the first piece of the answer while it is written")?;
    if p.printed().contains("✓ claude") {
        fail!("the answer was committed before the turn ended:\n{}", p.tail());
    }
    p.expect("✓ claude", 20, "the end of the turn")?;
    p.expect("STREAMCHUNKONE STREAMCHUNKTWO", 10, "the finished answer in the chat")?;
    if !cli_args(w)?.iter().any(|a| a == "--include-partial-messages") {
        fail!("the streaming turn should ask for partial messages: {:?}", cli_args(w)?);
    }
    p.settle(0.3)?;
    p.send("\x04")?;
    if p.wait_exit(10)? != 0 {
        fail!("Ctrl-D should exit with 0");
    }
    Ok(())
}

fn thinking_pref(w: &World, value: &str) -> R {
    let got = read(&path_in(&w.jev_state(), "thinking"))?;
    if got.trim() != value {
        fail!("thinking should be kept as {value:?}, the file says {:?}", got.trim());
    }
    Ok(())
}

fn thinking_shows_the_whole_reasoning_when_turned_on_and_the_choice_is_kept(w: &World) -> R {
    let mut p = Pty::new(w, &[&w.repo], "thinking")?;
    prompt_ready(&mut p, 15)?;
    p.send("/thinking on\r")?;
    p.expect("thinking: on", 10, "the confirmation")?;
    p.send("realistic please\r")?;
    p.expect("The user reports empty input", 20, "the whole reasoning")?;
    p.expect("Check the callers too", 10, "every line of the reasoning, none counted away")?;
    p.expect("Fixed: an empty input", 20, "the answer")?;
    p.expect("✓ claude", 20, "the end of the turn")?;
    wait_prompt(&mut p, 10, "the next prompt")?;
    thinking_pref(w, "on")?;
    p.send("/thinking off\r")?;
    p.expect("thinking: off", 10, "the toggle off")?;
    thinking_pref(w, "off")?;
    quit_with_ctrl_d(&mut p)?;
    drop(p);
    let mut p = Pty::new(w, &[&w.repo], "thinking2")?;
    prompt_ready(&mut p, 15)?;
    p.send("/thinking\r")?;
    p.expect("▸ off", 10, "the saved choice marked in the thinking picker")?;
    quit_with_ctrl_d(&mut p)
}

fn claude_and_codex_are_asked_for_their_reasoning_only_while_thinking_is_on(w: &World) -> R {
    w.add_codex()?;
    let claude_asked = || -> R<bool> { Ok(cli_args(w)?.iter().any(|a| a.contains("\"showThinkingSummaries\":true"))) };
    let codex_asked = |wanted: &str| -> R {
        let args = read(&path_in(&w.pids, "codex-args.txt"))?;
        if !args.lines().any(|l| l == format!("summary {wanted}")) {
            fail!("codex should be asked for the summary {wanted:?}:\n{args}");
        }
        Ok(())
    };
    let mut p = Pty::new(w, &[&w.repo], "thinking-asked")?;
    prompt_ready(&mut p, 15)?;
    p.send("/thinking off\r")?;
    p.expect("thinking: off", 10, "the setting off")?;
    ask_for(&mut p, "use claude, realistic please", "Fixed: an empty input", 20)?;
    p.expect("thought hidden by /thinking off", 10, "the closing row says why the thought is not there")?;
    if claude_asked()? {
        fail!("with /thinking off claude is not asked for its thinking: {:?}", cli_args(w)?);
    }
    ask_for(&mut p, "use codex to explain the parser", "FAKE CODEX ANSWER", 20)?;
    codex_asked("none")?;
    p.send("/thinking on\r")?;
    p.expect("thinking: on", 10, "the setting on")?;
    p.send("use codex to explain the lexer\r")?;
    p.expect("An empty input has no first token.", 20, "codex's reasoning")?;
    wait_prompt(&mut p, 20, "the next prompt")?;
    codex_asked("auto")?;
    ask_for(&mut p, "use claude to explain the printer", ANSWER, 20)?;
    if !claude_asked()? {
        fail!("with /thinking on claude is asked for its thinking: {:?}", cli_args(w)?);
    }
    quit_with_ctrl_d(&mut p)
}

/// Rows that carry the working row (its dot meter and clock, or its stop keycap) or what is left of one.
fn working_rows(vt: &Vt) -> Vec<String> {
    vt.screen().into_iter().filter(|r| WORKING_METER.is_match(r) || STOP_KEY.is_match(r) || r.contains(" · Bash")).collect()
}

fn one_working_row(vt: &Vt) -> R {
    let rows = working_rows(vt);
    if rows.len() > 1 {
        let shown: Vec<String> = rows.iter().take(6).map(|r| format!("      | {r}")).collect();
        fail!("the status line is on {} rows at {} columns (it must always be one):\n{}", rows.len(), vt.cols, shown.join("\n"));
    }
    Ok(())
}

/// From now on, fail the moment the emulated screen shows more than one working row: a frame
/// that wrapped, or leftovers a redraw did not erase.
fn watch_status_rows(p: &mut Pty) {
    p.on_chunk = Some(one_working_row);
}

fn bullet_rows(rows: &[String]) -> String {
    rows.iter().map(|r| format!("      | {r}")).collect::<Vec<_>>().join("\n")
}

/// The one working row: how wide it is drawn (up to its last printed character), and what
/// stands left of its stop key (the mark, what runs, the meter and the clock), trailing blanks
/// dropped, with the width of that left part.
fn status_row(vt: &Vt) -> R<(usize, String, usize)> {
    let rows: Vec<&Vec<char>> = vt.rows.iter().filter(|line| STOP_KEY.is_match(&line.iter().map(|&c| if c == CONT { ' ' } else { c }).collect::<String>())).collect();
    if rows.len() != 1 {
        fail!("expected exactly one status row, found {}: {:?}", rows.len(), working_rows(vt));
    }
    let cells: Vec<char> = rows[0].iter().copied().filter(|&c| c != CONT).collect();
    let row_text: String = cells.iter().collect();
    let Some(stop) = STOP_KEY.find(&row_text) else {
        fail!("the status row has no stop key: {row_text:?}");
    };
    let left = row_text[..stop.start()].trim_end().to_string();
    let used = left.chars().map(Vt::width_of).sum();
    Ok((cells.iter().map(|&c| Vt::width_of(c)).sum(), left, used))
}

/// What the stop key and the gap around it take on the right of the working row.
const STOP_ROOM: usize = "[esc] stop".len() + 12;

/// The working row fits in `cols - 1` columns and its left part keeps the meter and the clock;
/// from 41 columns it also says what runs and fills the room the stop key leaves.
fn expect_status_fills(vt: &Vt, cols: usize, label: &str) -> R {
    let (width, left, used) = status_row(vt)?;
    if width > cols - 1 {
        fail!("{label}: the status frame is {width} columns wide at {cols} columns (the last column must stay free)");
    }
    if !WORKING_METER.is_match(&left) {
        fail!("{label}: the meter and the clock should stay on the row: {left:?}");
    }
    if cols >= 41 {
        if !left.contains("running ls") {
            fail!("{label}: the row should still say what runs: {left:?}");
        }
        if used < cols - STOP_ROOM {
            fail!("{label}: the label is cut far short ({used} of {cols} columns): {left:?}");
        }
        if !left.contains('…') {
            fail!("{label}: a 200-character command cannot fit, so the label should end in …: {left:?}");
        }
    }
    Ok(())
}

/// [`expect_status_fills`] once the redraw after a resize has landed.
fn wait_status_fills(p: &mut Pty, cols: usize, label: &str) -> R {
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        match expect_status_fills(&p.vt, cols, label) {
            Err(e) if Instant::now() > deadline => return Err(e),
            Err(_) => p.pump(0.1)?,
            Ok(()) => return Ok(()),
        }
    }
}

fn expect_one_row_status_then_nothing_left(p: &Pty, label: &str) -> R {
    let left = working_rows(&p.vt);
    if !left.is_empty() {
        fail!("{label}: fragments of the status line are left on screen after the turn:\n{}", bullet_rows(&left));
    }
    let tool_rows: Vec<String> = p.vt.screen().into_iter().filter(|r| r.contains("→ list   1 folder")).collect();
    if tool_rows.len() != 1 {
        fail!("{label}: the run with the long tool call should print as ONE row, found {}: {tool_rows:?}", tool_rows.len());
    }
    if p.vt.screen().iter().any(|r| r.contains("[31m") || r.contains('\x07')) {
        fail!("{label}: the control characters of the tool command leaked to the screen");
    }
    Ok(())
}

fn the_status_line_is_one_row_on_a_narrow_terminal_whatever_columns_says(w: &World) -> R {
    let mut p = Pty::start(w, &[&w.repo], "narrow", Some(w.env(&[("COLUMNS", None)])), 60, 30)?;
    prompt_ready(&mut p, 15)?;
    watch_status_rows(&mut p);
    p.send("longcmd please\r")?;
    p.expect("running ls", 15, "the working row of the long command")?;
    p.settle(2.0)?;
    expect_status_fills(&p.vt, 60, "a 60-column window")?;
    p.expect("✓ claude", 20, "the end of the turn")?;
    wait_prompt(&mut p, 10, "the next prompt")?;
    expect_one_row_status_then_nothing_left(&p, "narrow")?;
    let plain = strip_known_escapes(&text(&p.raw));
    let from = plain.find("longcmd please").unwrap_or(0);
    let to = plain.find("✓ claude").unwrap_or(plain.len());
    let turn = if from <= to { &plain[from..to] } else { "" };
    let mut stray: BTreeSet<char> = turn.chars().filter(|&c| (c as u32) < 0x20 && c != '\r' && c != '\n').collect();
    if turn.contains('\x7f') {
        stray.insert('\x7f');
    }
    if !stray.is_empty() {
        let shown: Vec<String> = stray.iter().map(|c| format!("{:#x}", *c as u32)).collect();
        fail!("stray control bytes were written during the turn: {shown:?}");
    }
    quit_with_ctrl_d(&mut p)
}

fn the_status_line_follows_a_resize_in_the_middle_of_a_turn(w: &World) -> R {
    let mut p = Pty::start(w, &[&w.repo], "resize", Some(w.env(&[("COLUMNS", Some("200"))])), 100, 30)?;
    prompt_ready(&mut p, 15)?;
    watch_status_rows(&mut p);
    p.send("longcmd please\r")?;
    p.expect("running ls", 15, "the working row of the long command")?;
    p.settle(0.5)?;
    expect_status_fills(&p.vt, 100, "at 100 columns")?;
    for cols in [50u16, 30, 120, 41] {
        p.resize(cols);
        wait_status_fills(&mut p, cols as usize, &format!("after resizing to {cols} columns"))?;
    }
    p.expect("✓ claude", 20, "the end of the turn")?;
    wait_prompt(&mut p, 10, "the next prompt")?;
    let left = working_rows(&p.vt);
    if !left.is_empty() {
        fail!("fragments of the status line are left after the resized turn:\n{}", bullet_rows(&left));
    }
    quit_with_ctrl_d(&mut p)
}

/// The row `/providers` prints for one provider (`● codex  codex  yes  plus  ready`).
fn providers_line(p: &mut Pty, name: &str) -> R<String> {
    p.send("/providers\r")?;
    let rx = re(&format!(r"(?m)^\s*[●◌○■?×]\s+{name}\b.*$"));
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let text = p.visible();
        let shown = match text.rfind("you    /providers") {
            Some(i) => &text[i..],
            None => "",
        };
        if let Some(m) = rx.find_iter(shown).last() {
            return Ok(m.as_str().to_string());
        }
        if Instant::now() > deadline {
            return Ok(String::new());
        }
        p.pump(0.1)?;
    }
}

fn a_slow_provider_probe_is_retried_in_the_background_applied_after_the_turn_and_reported_then(w: &World) -> R {
    w.add_slow_codex()?;
    let started = Instant::now();
    let mut p = Pty::new(w, &[&w.repo], "slow-probe-turn")?;
    wait_prompt(&mut p, 20, "the prompt")?;
    if since(started) > 9.0 {
        fail!("the banner waited for the slow probe: startup must only wait for the 5 s cap");
    }
    if banner_line(&p).contains("codex") {
        fail!("a probe that timed out is not named ready in the banner:\n{}", banner_line(&p));
    }
    watch_status_rows(&mut p);
    p.send("please stall forever\r")?;
    p.expect("running sleep 300", 15, "the working row of the stalled turn")?;
    p.settle(10.0)?;
    if p.visible().contains("ready now") {
        fail!("the notice was printed before the answer was applied (mid-turn):\n{}", p.tail());
    }
    if working_rows(&p.vt).len() != 1 {
        fail!("the live status line must stay a single row");
    }
    p.send("\x03")?;
    p.expect("Stopped after", 10, "the `stopped` summary")?;
    p.expect("codex is ready now", 10, "the notice right after the turn ends")?;
    wait_prompt(&mut p, 10, "the prompt")?;
    if p.visible().matches("codex is ready now").count() != 1 {
        fail!("the notice should be printed once:\n{}", p.tail());
    }
    let line = providers_line(&mut p, "codex")?;
    if !line.contains("● codex") {
        fail!("/providers should show codex ready (●) after the retry, got {line:?}:\n{}", p.tail());
    }
    quit_with_ctrl_d(&mut p)
}

fn a_slow_provider_probe_that_finishes_at_the_prompt_is_reported_at_the_next_input(w: &World) -> R {
    w.add_slow_codex()?;
    let mut p = Pty::new(w, &[&w.repo], "slow-probe-idle")?;
    prompt_ready(&mut p, 20)?;
    if banner_line(&p).contains("codex") {
        fail!("the banner should not name codex ready yet:\n{}", banner_line(&p));
    }
    p.send("typed ")?;
    p.settle(9.0)?;
    p.send("x")?;
    p.expect("codex is ready now", 10, "the notice at the next key")?;
    p.settle(0.3)?;
    if !re(r"(?m)^› typed x\s*$").is_match(&screen_text(&p.vt)) {
        fail!("the notice must not disturb what is being typed:\n{}", screen_text(&p.vt));
    }
    p.send("\x15")?;
    let line = providers_line(&mut p, "codex")?;
    if !line.contains("● codex") {
        fail!("/providers should show codex ready (●), got {line:?}:\n{}", p.tail());
    }
    if p.visible().matches("codex is ready now").count() != 1 {
        fail!("the notice should be printed once");
    }
    quit_with_ctrl_d(&mut p)
}

/// Wait until a second goes by without the working row, which moves all the time during a turn:
/// keys sent before that are the turn's.
pub(super) fn turn_over(p: &mut Pty) -> R<()> {
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let mark = p.raw.len();
        p.settle(1.0)?;
        if !STOP_KEY.is_match(&p.printed_since(mark)) {
            return Ok(());
        }
        if Instant::now() > deadline {
            fail!("the turn should end:\n{}", p.tail());
        }
    }
}

fn mouse_wheel_scrolls_the_chat_and_an_arrow_still_recalls_history(w: &World) -> R {
    let mut p = full_screen(w, "wheel", 130, 34)?;
    p.expect("ask anything", 15, "the input")?;
    p.send("explain the code quick\r")?;
    p.expect(ANSWER, 20, "the answer in the chat pane")?;
    turn_over(&mut p)?;
    let working = "reading a.txt";
    let turns = p.printed().matches(working).count();
    p.send("\x1b[<64;10;10M")?;
    p.settle(0.5)?;
    p.send("\r")?;
    p.settle(1.0)?;
    if p.printed().matches(working).count() != turns {
        fail!("mouse wheel must not recall history; the message was sent again:\n{}", p.tail());
    }
    p.send("\x1b[A")?;
    p.settle(0.5)?;
    p.send("\r")?;
    p.expect(working, 20, "the working row of the recalled message")?;
    p.expect(ANSWER, 20, "the answer to the recalled message")?;
    turn_over(&mut p)?;
    p.send("\x04")?;
    let code = p.wait_exit(10)?;
    if code != 0 {
        fail!("Ctrl-D should exit with 0, got {code}");
    }
    Ok(())
}

fn esc_close() -> Regex {
    re(r"esc\]? +close")
}

fn a_skipped_call_is_picked_from_the_list_and_queues_behind_a_turn(w: &World) -> R {
    std::fs::create_dir_all(path_in(&w.home, ".local/state/kael"))?;
    std::fs::write(path_in(&w.home, ".local/state/kael/auto-guard"), "on")?;
    let mut p = full_screen(w, "skipped-picker", 120, 34)?;
    p.expect("ask anything", 15, "the input")?;
    p.send("/mode auto\r")?;
    p.expect("mode: auto", 10, "the mode")?;
    p.send("push --force it quick\r")?;
    p.expect("FAKE LEFT IT OUT", 15, "the answer")?;
    p.expect("skipped in auto", 10, "the line at the end of the turn")?;
    p.send("lingering please\r")?;
    p.expect("a.txt", 15, "the next turn at work")?;
    let mark = p.raw.len();
    p.send("/skipped\r")?;
    p.expect("run it once", 10, "the list, open to choose from while the turn works")?;
    let shows = |p: &Pty| ["git push --force", "overwrites"].iter().all(|part| p.printed_since(mark).contains(part));
    if !wait_until(&mut p, shows, 5)? {
        fail!("the list shows the call and why:\n{}", p.printed_since(mark));
    }
    p.settle(CARD_GRACE)?;
    p.send("\r")?;
    p.settle(0.5)?;
    if exists(&path_in(&w.pids, "pushed.txt")) {
        fail!("it waits for the turn");
    }
    p.expect("FAKE PUSHED", 20, "the call once the turn is over")?;
    p.settle(0.5)?;
    p.send("\x04")?;
    let code = p.wait_exit(10)?;
    if code != 0 {
        fail!("Ctrl-D should exit with 0, got {code}");
    }
    Ok(())
}

fn a_long_skipped_call_is_shown_whole_during_a_turn_and_runs_after_it_without_a_card(w: &World) -> R {
    std::fs::create_dir_all(path_in(&w.home, ".local/state/kael"))?;
    std::fs::write(path_in(&w.home, ".local/state/kael/auto-guard"), "on")?;
    let mut p = full_screen(w, "skipped-long", 120, 40)?;
    p.expect("ask anything", 15, "the input")?;
    p.send("/mode auto\r")?;
    p.expect("mode: auto", 10, "the mode")?;
    p.send("longskip quick\r")?;
    p.expect("skipped in auto", 15, "the line at the end of the turn")?;
    p.settle(0.5)?;
    p.send("lingering please\r")?;
    p.expect("a.txt", 15, "the next turn at work")?;
    let mark = p.raw.len();
    p.send("/skipped 1\r")?;
    p.expect("That is all of it", 10, "the whole call at once, beside the turn")?;
    p.send("/skipped 1\r")?;
    p.expect("FAKE PUSHED", 30, "the call once the turn is over")?;
    if p.printed_since(mark).contains("Run this once?") {
        fail!("a yes given during the turn is not asked for again:\n{}", p.tail());
    }
    p.settle(0.5)?;
    p.send("\x04")?;
    let code = p.wait_exit(10)?;
    if code != 0 {
        fail!("Ctrl-D should exit with 0, got {code}");
    }
    Ok(())
}

fn a_sheet_opens_over_the_full_screen_and_esc_or_q_closes_it(w: &World) -> R {
    let mut p = full_screen(w, "sheet-overlay", 120, 30)?;
    p.expect("ask anything", 15, "the input")?;
    for (command, title, close) in [("/cost", "COST THIS SESSION", "\x1b"), ("/why", "WHY", "q")] {
        p.send(&format!("{command}\r"))?;
        p.expect(title, 10, &format!("the {command} sheet over the screen"))?;
        if !wait_until(&mut p, |p| esc_close().is_match(after_last(&p.printed(), title)), 5)? {
            fail!("the {command} sheet over the screen should offer [esc] close:\n{}", p.tail());
        }
        p.settle(CARD_GRACE)?;
        let mark = p.raw.len();
        p.send(close)?;
        wait_until(&mut p, |p| p.printed_since(mark).contains("ask anything"), 5)?;
        p.settle(0.3)?;
        let after = p.printed_since(mark);
        if !after.contains("ask anything") {
            fail!("{close:?} should close the {command} sheet and draw the box again:\n{}", tail_chars(&after, 1500));
        }
        if after.contains(title) || esc_close().is_match(&after) {
            fail!("the {command} sheet is still drawn after {close:?}:\n{}", tail_chars(&after, 1500));
        }
    }
    p.send("\x04")?;
    let code = p.wait_exit(10)?;
    if code != 0 {
        fail!("Ctrl-D should exit with 0, got {code}");
    }
    drop(p);
    let mut inline = Pty::new(w, &[&w.repo], "sheet-inline")?;
    prompt_ready(&mut inline, 15)?;
    inline.send("/cost\r")?;
    inline.expect("COST THIS SESSION", 10, "the /cost sheet printed inline")?;
    inline.settle(0.5)?;
    if esc_close().is_match(&inline.visible()) {
        fail!("a sheet printed inline offers no [esc] close:\n{}", inline.tail());
    }
    quit_with_ctrl_d(&mut inline)?;
    drop(inline);
    let r = run_cli_with(w, &[&w.repo], Some(w.env(&[("NO_COLOR", Some("1"))])), Some("/cost\n/status\n/quit\n"), 30)?;
    expect_no_escapes("piped sheets", &r.stdout)?;
    if !r.stdout.contains("COST THIS SESSION") || !r.stdout.contains("STATUS") || esc_close().is_match(&r.stdout) {
        fail!("piped sheets are printed whole, with no key hint:\n{}", r.stdout);
    }
    Ok(())
}

/// The last `n` characters of `text` (Python's `text[-n:]`).
fn tail_chars(text: &str, n: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    chars[chars.len().saturating_sub(n)..].iter().collect()
}

fn rule_glyphs(text: &str) -> usize {
    text.chars().filter(|c| matches!(c, '─' | '━')).count()
}

/// Each full-screen row write in `raw` bytes, in order: (row, its text without escapes).
fn row_writes(raw: &[u8]) -> Vec<(i64, String)> {
    let text = text(raw);
    let rx = re(r"\x1b\[(\d+);1H\x1b\[2K");
    let starts: Vec<regex::Captures> = rx.captures_iter(&text).collect();
    let mut out = Vec::new();
    for (i, m) in starts.iter().enumerate() {
        let whole = m.get(0).expect("whole match");
        let end = starts.get(i + 1).map(|n| n.get(0).expect("whole match").start()).unwrap_or(text.len());
        out.push((m[1].parse().unwrap_or(0), strip_known_escapes(&text[whole.end()..end])));
    }
    out
}

fn a_sheet_opens_with_its_rule_drawn_a_few_cells_at_a_time(w: &World) -> R {
    let mut p = full_screen(w, "sheet-motion", 120, 30)?;
    p.expect("ask anything", 15, "the input")?;
    p.settle(0.5)?;
    let mark = p.raw.len();
    p.send("/cost\r")?;
    p.expect("COST THIS SESSION", 10, "the /cost sheet")?;
    p.settle(0.6)?;
    let writes = row_writes(&p.raw[mark..]);
    let Some(rule_row) = writes.iter().rfind(|(_, t)| t.contains("COST THIS SESSION")).map(|(r, _)| *r) else {
        fail!("the sheet's rule row was never written:\n{}", p.tail());
    };
    let frames: Vec<&String> = writes.iter().filter(|(r, _)| *r == rule_row).map(|(_, t)| t).collect();
    let last = rule_glyphs(frames[frames.len() - 1]);
    let partial: Vec<&&String> = frames[..frames.len() - 1].iter().filter(|t| rule_glyphs(t) > 0 && rule_glyphs(t) < last).collect();
    if partial.is_empty() {
        let shown: Vec<String> = frames.iter().map(|f| format!("{f:?}")).collect();
        fail!("the rule should be drawn over several frames, got {} writes of its row:\n{}", frames.len(), shown.join("\n"));
    }
    if partial[0].contains("COST THIS SESSION") && partial.len() == 1 {
        fail!("the rule's first frames should show only part of it: {partial:?}");
    }
    p.settle(CARD_GRACE)?;
    let mark = p.raw.len();
    p.send("\x1b")?;
    wait_until(&mut p, |p| p.printed_since(mark).contains("ask anything"), 5)?;
    p.settle(0.4)?;
    let after = row_writes(&p.raw[mark..]);
    if after.iter().any(|(_, t)| t.contains("COST THIS SESSION")) {
        fail!("closing is instant, with no frames of the sheet:\n{after:?}");
    }
    p.send("\x04")?;
    p.wait_exit(10)?;
    Ok(())
}

fn the_header_draws_in_and_the_panel_folds_as_the_terminal_narrows(w: &World) -> R {
    let mut p = full_screen(w, "fold-motion", 130, 30)?;
    p.expect("ask anything", 15, "the input")?;
    p.settle(0.6)?;
    let header: Vec<String> = row_writes(&p.raw).into_iter().filter(|(r, t)| *r == 1 && t.contains("KAEL")).map(|(_, t)| t).collect();
    if header.is_empty() {
        fail!("the header row was never written:\n{}", p.tail());
    }
    let last = rule_glyphs(&header[header.len() - 1]);
    if !header[..header.len() - 1].iter().any(|t| rule_glyphs(t) < last) {
        let shown: Vec<String> = header.iter().map(|t| format!("{t:?}")).collect();
        fail!("the header's rules should draw in over several frames, got:\n{}", shown.join("\n"));
    }
    if header.iter().any(|t| !t.starts_with("KAEL")) {
        fail!("the header's words show at once: {header:?}");
    }
    let mark = p.raw.len();
    p.resize(100);
    p.settle(0.8)?;
    let writes = row_writes(&p.raw[mark..]);
    let bars: BTreeSet<usize> = writes.iter().filter_map(|(_, t)| t.find('┊').map(|b| t[..b].chars().count())).collect();
    if bars.len() < 2 {
        fail!("the panel should fold over several frames, its rule seen at columns {bars:?}:\n{}", p.screen_tail());
    }
    let settled: std::collections::BTreeMap<i64, &String> = writes.iter().map(|(r, t)| (*r, t)).collect();
    if settled.values().any(|t| t.contains('┊')) {
        let shown: Vec<String> = settled.values().map(|t| format!("      | {t}")).collect();
        fail!("once folded, the panel is gone:\n{}", shown.join("\n"));
    }
    p.send("\x04")?;
    p.wait_exit(10)?;
    Ok(())
}

/// The inline half of the picker scenarios: `/mode` prints its sheet and a typed argument still sets it.
fn inline_mode_sheet(w: &World) -> R {
    let mut inline = Pty::new(w, &[&w.repo], "picker-inline")?;
    prompt_ready(&mut inline, 15)?;
    inline.send("/mode\r")?;
    inline.expect("/mode <name> switch", 10, "the /mode sheet printed inline with its commands")?;
    wait_prompt(&mut inline, 5, "the prompt")?;
    inline.send("/mode plan\r")?;
    inline.expect("mode: plan", 10, "the typed argument still sets it")?;
    quit_with_ctrl_d(&mut inline)
}

fn a_picker_opened_during_a_turn_sets_the_model_at_once_and_quit_stops_first(w: &World) -> R {
    let mut p = full_screen(w, "picker-during", 120, 40)?;
    p.expect("ask anything", 15, "the input")?;
    p.send("lingering work please\r")?;
    p.expect("reading a.txt", 15, "the long turn at work")?;
    p.send("/model\r")?;
    p.expect("type to filter", 5, "the model picker, at once while the turn works")?;
    p.settle(CARD_GRACE)?;
    p.send("\x1b[B")?;
    p.settle(0.4)?;
    p.send("\r")?;
    p.expect("model: claude:", 5, "the chosen model pinned at once")?;
    p.settle(1.0)?;
    p.send("/quit\r")?;
    let code = p.wait_exit(15)?;
    if code != 0 {
        fail!("/quit during a turn should stop it and exit with 0, got {code}:\n{}", p.tail());
    }
    Ok(())
}

fn a_picker_opens_over_the_full_screen_and_enter_applies_the_choice(w: &World) -> R {
    let mut p = full_screen(w, "picker", 120, 40)?;
    p.expect("ask anything", 15, "the input")?;
    p.send("/model\r")?;
    p.expect("type to filter", 10, "the model picker's filter line")?;
    if !wait_until(&mut p, |p| after_last(&p.printed(), "type to filter").contains("▸ auto"), 5)? {
        fail!("the picker should open on the current choice (auto):\n{}", p.tail());
    }
    p.settle(CARD_GRACE)?;
    p.send("\x1b[B")?;
    p.settle(0.4)?;
    p.send("\r")?;
    p.expect("model: claude:", 10, "the chosen model pinned, as /model claude:<model> says")?;
    p.settle(0.4)?;
    let mark = p.raw.len();
    p.send("/mode\r")?;
    p.expect("shift-tab: ask", 10, "the mode picker")?;
    if !wait_until(&mut p, |p| re(r"esc\]? +keep").is_match(&p.printed_since(mark)), 5)? {
        fail!("the mode picker should offer esc keep:\n{}", p.tail());
    }
    p.settle(CARD_GRACE)?;
    let mark = p.raw.len();
    p.send("\x1b")?;
    wait_until(&mut p, |p| p.printed_since(mark).contains("ask anything"), 5)?;
    p.settle(0.3)?;
    let after = p.printed_since(mark);
    if !after.contains("ask anything") || after.contains("shift-tab cycles") {
        fail!("Esc should close the picker and draw the box again:\n{}", tail_chars(&after, 1500));
    }
    if after.contains("mode: ") {
        fail!("Esc should change nothing:\n{}", tail_chars(&after, 1500));
    }
    p.send("\x10")?;
    p.expect("COMMANDS", 10, "Ctrl-P opens the command menu")?;
    p.send("\x1b")?;
    p.settle(0.3)?;
    p.send("\x15\x04")?;
    let code = p.wait_exit(10)?;
    if code != 0 {
        fail!("Ctrl-D should exit with 0, got {code}");
    }
    drop(p);
    inline_mode_sheet(w)
}

fn diff_opens_a_full_screen_viewer_that_esc_closes(w: &World) -> R {
    let mut p = full_screen(w, "diff-viewer", 120, 30)?;
    p.expect("ask anything", 15, "the input")?;
    p.send("edit a file quick\r")?;
    p.expect("/diff to review", 20, "the review hint")?;
    p.settle(0.5)?;
    let opened = p.raw.len();
    p.send("/diff\r")?;
    p.expect("CHANGES", 10, "the viewer's header")?;
    let viewer_drawn = |p: &Pty| {
        let shown = p.printed_since(opened);
        shown.contains("CHANGES") && shown.contains("new.txt") && esc_close().is_match(&shown)
    };
    if !wait_until(&mut p, viewer_drawn, 5)? {
        fail!("the viewer should list new.txt and offer [esc] close:\n{}", p.tail());
    }
    p.settle(CARD_GRACE)?;
    let mark = p.raw.len();
    p.send("j")?;
    p.settle(0.4)?;
    p.send("\x1b")?;
    wait_until(&mut p, |p| p.printed_since(mark).contains("ask anything"), 5)?;
    p.settle(0.3)?;
    let after = p.printed_since(mark);
    if !after.contains("ask anything") {
        fail!("Esc should close the viewer and draw the box again:\n{}", tail_chars(&after, 1500));
    }
    if after_last(&after, "ask anything").contains("[j") {
        fail!("a key for the viewer was typed into the box");
    }
    p.send("\x04")?;
    let code = p.wait_exit(10)?;
    if code != 0 {
        fail!("Ctrl-D should exit with 0, got {code}");
    }
    Ok(())
}

fn enter_on_a_removed_command_says_so_instead_of_taking_the_menus_first_row(w: &World) -> R {
    let mut p = full_screen(w, "removed-command", 120, 34)?;
    p.expect("ask anything", 15, "the input")?;
    p.send("/pr")?;
    p.expect("COMMANDS", 5, "the menu: /privacy, /profile, /project and /provider start with /pr")?;
    p.send("\r")?;
    p.expect("/pr was removed", 5, "the line saying what does its job now")?;
    p.expect("open a pull request", 5, "how to ask for it")?;
    p.send("\x04")?;
    let code = p.wait_exit(10)?;
    if code != 0 {
        fail!("Ctrl-D should exit with 0, got {code}");
    }
    Ok(())
}

fn the_side_panel_names_each_workers_part_and_the_worker_view_switches_with_arrows(w: &World) -> R {
    let workers = path_in(&w.jev_state(), "workers");
    std::fs::create_dir_all(&workers)?;
    let owner = serde_json::json!({"pid": std::process::id(), "start": null});
    let conversation = w.seed_conversation()?;
    let now_ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_err(|e| Fail(e.to_string()))?.as_millis() as u64;
    for (wid, part, running, age) in [("w9-1", "tests", true, 30_000u64), ("w9-2", "docs", false, 20_000)] {
        let record = serde_json::json!({
            "worker_id": wid, "path": w.repo, "repo": w.repo, "provider": "codex", "model": "gpt-x", "created_ms": now_ms - age,
            "running": running, "owner": owner, "conversation": conversation, "part": {"title": part, "attempt": 1, "took_over": null}
        });
        std::fs::write(path_in(&workers, &format!("{wid}.json")), record.to_string())?;
    }
    std::fs::write(path_in(&workers, "w9-1.activity"), "2\nBash cargo test importer")?;
    let mut p = Pty::start(w, &["-c", &w.repo], "team-parts", Some(w.env(FULL)), 140, 34)?;
    p.expect("ask anything", 15, "the input")?;
    p.expect("tests", 10, "the running worker's part in the panel")?;
    p.expect("done", 10, "the finished worker's state in the panel")?;
    if !wait_until(&mut p, |p| p.printed().contains("w1 codex") && p.printed().contains("w2 codex"), 5)? {
        fail!("the panel should name the workers by their short ids:\n{}", p.screen_tail());
    }
    p.send("/agents w1\r")?;
    p.expect("running 0:", 10, "the worker view's status")?;
    p.expect("other worker", 10, "the ←→ key, since there is another worker")?;
    p.send("\x1b[C")?;
    p.expect("done, waiting for the planner", 10, "→ goes to w2")?;
    p.send("\x1b[D")?;
    p.expect("tests · ", 10, "← goes back to w1, its part in the status")?;
    p.send("\x1b")?;
    p.settle(0.4)?;
    p.send("\x04")?;
    let code = p.wait_exit(10)?;
    if code != 0 {
        fail!("Ctrl-D should exit with 0, got {code}");
    }
    Ok(())
}

/// Reaching a worker as in Claude Code: the status line says `← workers`, ← on an empty box
/// selects one in the panel (the newest running one), ↓ moves, Enter opens it, and Esc
/// comes back to the list and then to the box.
fn left_on_an_empty_box_reaches_the_workers_and_esc_comes_back_through_the_list(w: &World) -> R {
    let workers = path_in(&w.jev_state(), "workers");
    std::fs::create_dir_all(&workers)?;
    let owner = serde_json::json!({"pid": std::process::id(), "start": null});
    let conversation = w.seed_conversation()?;
    let now_ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_err(|e| Fail(e.to_string()))?.as_millis() as u64;
    for (wid, part, running, age) in [("w7-1", "importer", true, 30_000u64), ("w7-2", "readme", false, 20_000)] {
        let record = serde_json::json!({
            "worker_id": wid, "path": w.repo, "repo": w.repo, "provider": "codex", "model": "gpt-x", "created_ms": now_ms - age,
            "running": running, "owner": owner, "conversation": conversation, "part": {"title": part, "attempt": 1, "took_over": null}
        });
        std::fs::write(path_in(&workers, &format!("{wid}.json")), record.to_string())?;
    }
    let mut p = Pty::start(w, &["-c", &w.repo], "team-left", Some(w.env(FULL)), 140, 34)?;
    p.expect("ask anything", 15, "the input")?;
    p.expect("readme", 10, "the workers in the panel")?;
    if !wait_until(&mut p, |p| p.printed().contains("← workers") || p.printed().contains("←  workers"), 10)? {
        fail!("the status line should say how to reach the workers:\n{}", p.tail());
    }
    let mark = p.raw.len();
    p.send("\x1b[D")?;
    if !wait_until(&mut p, |p| p.printed_since(mark).contains("› w1") && p.printed_since(mark).contains("move"), 10)? {
        fail!("← should select the running worker and show the list's keys:\n{:?}", p.printed_since(mark));
    }
    let mark = p.raw.len();
    p.send("\x1b[B")?;
    if !wait_until(&mut p, |p| p.printed_since(mark).contains("›"), 10)? {
        fail!("↓ should move the selection to w2:\n{:?}", p.printed_since(mark));
    }
    p.send("\r")?;
    p.expect("done, waiting for the planner", 10, "Enter opens w2")?;
    let mark = p.raw.len();
    p.send("\x1b")?;
    if !wait_until(&mut p, |p| p.printed_since(mark).contains("› w2") && p.printed_since(mark).contains("move"), 10)? {
        fail!("Esc in the worker should come back to the list on w2:\n{:?}", p.printed_since(mark));
    }
    let mark = p.raw.len();
    p.send("\x1b")?;
    if !wait_until(&mut p, |p| p.printed_since(mark).contains("workers"), 10)? {
        fail!("a second Esc should go back to the box:\n{:?}", p.printed_since(mark));
    }
    p.send("hi")?;
    p.settle(0.4)?;
    p.send("\x15")?;
    p.settle(0.2)?;
    p.send("\x04")?;
    let code = p.wait_exit(10)?;
    if code != 0 {
        fail!("Ctrl-D should exit with 0, got {code}");
    }
    Ok(())
}

/// The person's side of piloting a worker, against the files a worker reads (`workers/pilot/`):
/// the view marks the worker watched, what is typed goes into its inbox, a question it asks
/// shows as a card that y or n answers once, and a finished worker is sent nothing.
fn a_running_workers_view_messages_answers_stops_and_restarts_it_through_its_pilot_files(w: &World) -> R {
    let workers = path_in(&w.jev_state(), "workers");
    let pilot = path_in(&workers, "pilot");
    std::fs::create_dir_all(&workers)?;
    let owner = serde_json::json!({"pid": std::process::id(), "start": null});
    let conversation = w.seed_conversation()?;
    let now_ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_err(|e| Fail(e.to_string()))?.as_millis() as u64;
    for (wid, running, age) in [("w8-1", true, 30_000u64), ("w8-2", false, 20_000)] {
        let record = serde_json::json!({
            "worker_id": wid, "path": w.repo, "repo": w.repo, "provider": "claude", "model": "sonnet-x", "created_ms": now_ms - age,
            "running": running, "owner": owner, "conversation": conversation
        });
        std::fs::write(path_in(&workers, &format!("{wid}.json")), record.to_string())?;
    }
    std::fs::write(path_in(&workers, "w8-1.activity"), "2\nBash cargo test")?;
    // The running worker's run has begun: it takes messages.
    std::fs::create_dir_all(&pilot)?;
    std::fs::write(path_in(&pilot, "w8-1.open"), "")?;
    let inbox = |id: &str| std::fs::read_to_string(path_in(&pilot, &format!("{id}.in"))).unwrap_or_default();
    let told = path_in(&w.tmp, "needs-you.json");
    let config = path_in(&w.home, ".config/kael");
    std::fs::create_dir_all(&config)?;
    std::fs::write(path_in(&config, "hooks.json"), serde_json::json!({"hooks":[{"event":"needs_you","run":format!("cat > '{told}'")}]}).to_string())?;
    let mut p = Pty::start(w, &["-c", &w.repo], "pilot", Some(w.env(FULL)), 140, 34)?;
    p.expect("ask anything", 15, "the input")?;
    p.send("/agents w1\r")?;
    p.expect("running 0:", 10, "the worker view's status")?;
    p.expect("message it", 10, "the key that says typing reaches the worker")?;
    let watch = path_in(&pilot, "w8-1.watch");
    if !wait_until(&mut p, |_| std::fs::metadata(&watch).is_ok(), 4)? {
        let listing: Vec<String> = walk(&w.jev_state());
        fail!("an open view should mark the worker watched ({watch}); state holds {listing:?}");
    }
    let first = std::fs::metadata(&watch)?.modified()?;
    p.settle(1.5)?;
    if std::fs::metadata(&watch)?.modified()? <= first {
        fail!("the view should keep marking the worker watched while it is open");
    }

    p.send("also run clippy\r")?;
    p.expect("sent to w1", 5, "the notice that the message went")?;
    if !wait_until(&mut p, |_| inbox("w8-1").contains(r#""say":"also run clippy""#), 3)? {
        fail!("the message should be in the worker's inbox, got {:?}", inbox("w8-1"));
    }

    std::fs::write(path_in(&pilot, "w8-1.ask"), r#"{"n":1,"tool":"Bash","detail":"rm -rf target"}"#)?;
    p.expect("asks to run", 4, "the question card")?;
    p.expect("rm -rf target", 2, "what it asks to run")?;
    p.settle(0.4)?;
    p.send("y")?;
    if !wait_until(&mut p, |_| inbox("w8-1").contains(r#""answer":1"#), 3)? {
        fail!("y should answer question 1, got {:?}", inbox("w8-1"));
    }
    if !inbox("w8-1").contains(r#""allow":true"#) {
        fail!("y should allow the call, got {:?}", inbox("w8-1"));
    }
    // The worker has not taken the question away yet: the card must not come back for it.
    p.settle(0.3)?;
    let mark = p.raw.len();
    p.settle(2.5)?;
    if p.printed_since(mark).contains("asks to run") {
        fail!("an answered question should stay answered while the worker catches up:\n{}", p.printed_since(mark));
    }
    p.send("y")?;
    p.settle(0.5)?;
    if inbox("w8-1").matches(r#""answer""#).count() != 1 {
        fail!("a second y with no question should send nothing, got {:?}", inbox("w8-1"));
    }
    std::fs::write(path_in(&pilot, "w8-1.ask"), r#"{"n":2,"tool":"Write","detail":"/etc/hosts"}"#)?;
    p.expect("/etc/hosts", 4, "the next question")?;
    p.expect("empty the box to answer", 4, "the stray y is in the box, so y and n type there")?;
    p.send("\x7f")?;
    p.expect("refuse", 4, "the answers, once the box is empty")?;
    p.settle(0.4)?;
    p.send("n")?;
    if !wait_until(&mut p, |_| inbox("w8-1").contains(r#""answer":2"#), 3)? {
        fail!("n should answer question 2, got {:?}", inbox("w8-1"));
    }
    if !inbox("w8-1").contains(r#""allow":false"#) {
        fail!("n should refuse the call, got {:?}", inbox("w8-1"));
    }
    std::fs::remove_file(path_in(&pilot, "w8-1.ask"))?;

    // Careless capitals still restart and stop it.
    p.send("/Restart\r")?;
    p.expect("restarting w1", 5, "the restart notice")?;
    p.send("/STOP\r")?;
    p.expect("send /stop again", 5, "a first /stop only asks, since the work is thrown away")?;
    p.settle(0.3)?;
    if inbox("w8-1").contains(r#""stop":true"#) {
        fail!("one /stop should not stop the worker yet, got {:?}", inbox("w8-1"));
    }
    p.send("/stop\r")?;
    p.expect("stopping w1: its work", 5, "the stop notice")?;
    if !wait_until(&mut p, |_| inbox("w8-1").contains(r#""restart":true"#) && inbox("w8-1").contains(r#""stop":true"#), 3)? {
        fail!("/restart and /stop should reach the inbox, got {:?}", inbox("w8-1"));
    }
    let lines: Vec<String> = inbox("w8-1").lines().map(String::from).collect();
    if lines.len() != 5 || lines.iter().any(|l| serde_json::from_str::<serde_json::Value>(l).is_err()) {
        fail!("the inbox should be five whole JSON lines, got {lines:?}");
    }

    // A typo reaches nobody and says how to get out.
    p.send("/stpo\r")?;
    p.expect("unknown command /stpo", 5, "the typo's notice")?;
    p.send(&"\x7f".repeat("/stpo".len()))?;

    // Its run ends before the panel notices: the message is refused, not lost quietly.
    std::fs::remove_file(path_in(&pilot, "w8-1.open"))?;
    p.send("one more thing\r")?;
    p.expect("not taking messages now", 5, "the notice that it did not reach the worker")?;
    p.settle(0.3)?;
    if inbox("w8-1").contains("one more thing") {
        fail!("a worker whose run is over should be sent nothing, got {:?}", inbox("w8-1"));
    }
    std::fs::write(path_in(&pilot, "w8-1.open"), "")?;

    p.send("\x1b[C")?;
    p.expect("done, waiting for the planner", 10, "→ goes to the finished worker")?;
    p.send("are you there\r")?;
    p.expect("w2 is not running", 5, "a finished worker is sent nothing")?;
    p.settle(0.5)?;
    if std::fs::metadata(path_in(&pilot, "w8-2.in")).is_ok() {
        fail!("nothing should be written for a finished worker");
    }
    if std::fs::metadata(path_in(&pilot, "w8-2.watch")).is_ok() {
        fail!("a finished worker should not be marked watched");
    }
    if !p.printed().contains("are you there") {
        fail!("the text should stay in the box to send elsewhere:\n{}", p.screen_tail());
    }
    p.send(&"\x7f".repeat("are you there".len()))?;
    p.send("\x1b")?;
    p.settle(0.4)?;

    // Back in the chat, a question from w1 shows in the panel, and ctrl t opens it.
    let _ = std::fs::remove_file(&told);
    let mark = p.raw.len();
    std::fs::write(path_in(&pilot, "w8-1.ask"), r#"{"n":3,"tool":"Bash","detail":"git push"}"#)?;
    on_screen(&mut p, "? w1 asks · Bash", 5, "the panel's NEEDS YOU card for a waiting question")?;
    on_screen(&mut p, "no in 0:", 2, "how long until its rules answer no")?;
    on_screen(&mut p, "  git push", 2, "what the question would run")?;
    on_screen(&mut p, "ctrl t, then y or n", 2, "the card says how to answer")?;
    if !String::from_utf8_lossy(&p.raw[mark..]).contains("\x1b]0;? ") {
        fail!("the window title should say something waits on you");
    }
    let mut hook = String::new();
    for _ in 0..40 {
        hook = std::fs::read_to_string(&told).unwrap_or_default();
        if hook.contains("w1: Bash git push") {
            break;
        }
        p.settle(0.1)?;
    }
    if !hook.contains(r#""event":"needs_you""#) || !hook.contains("w1: Bash git push") {
        fail!("the needs_you hook should run once the question waits, got {hook:?}");
    }
    p.send("\x14")?;
    p.expect("asks to run", 5, "ctrl t opens the worker that asks, with its card")?;
    std::fs::remove_file(path_in(&pilot, "w8-1.ask"))?;
    p.send("\x1b")?;
    p.settle(0.4)?;
    p.send("\x04")?;
    let code = p.wait_exit(10)?;
    if code != 0 {
        fail!("Ctrl-D should exit with 0, got {code}");
    }
    Ok(())
}

/// The `/agents` screen does what the old commands did without leaving it: `y` answers the worker
/// that asks (against the files it reads), `s` twice stops one, `/` finds, and Enter on the switch
/// turns workers off for this session and the next.
fn agents_answers_finds_stops_and_switches_without_leaving_the_list(w: &World) -> R {
    let workers = path_in(&w.jev_state(), "workers");
    let pilot = path_in(&workers, "pilot");
    std::fs::create_dir_all(&pilot)?;
    let owner = serde_json::json!({"pid": std::process::id(), "start": null});
    let conversation = w.seed_conversation()?;
    let now_ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_err(|e| Fail(e.to_string()))?.as_millis() as u64;
    for (wid, part) in [("w8-1", "importer"), ("w8-2", "parser")] {
        let record = serde_json::json!({
            "worker_id": wid, "path": w.repo, "repo": w.repo, "provider": "claude", "model": "sonnet-x", "created_ms": now_ms - 30_000,
            "running": true, "owner": owner, "conversation": conversation, "part": {"title": part, "attempt": 1, "took_over": null}
        });
        std::fs::write(path_in(&workers, &format!("{wid}.json")), record.to_string())?;
        std::fs::write(path_in(&workers, &format!("{wid}.activity")), "2\nBash cargo test")?;
        std::fs::write(path_in(&pilot, &format!("{wid}.open")), "")?;
    }
    std::fs::write(path_in(&pilot, "w8-2.ask"), r#"{"n":7,"tool":"Bash","detail":"rm -rf target"}"#)?;
    let inbox = |id: &str| std::fs::read_to_string(path_in(&pilot, &format!("{id}.in"))).unwrap_or_default();
    let mut p = Pty::start(w, &["-c", &w.repo], "agents-list", Some(w.env(FULL)), 140, 34)?;
    p.expect("ask anything", 15, "the input")?;
    p.send("/agents\r")?;
    p.expect("w2 asks to run", 10, "the list opens on the worker that asks, its question beside it")?;
    let watch = path_in(&pilot, "w8-2.watch");
    if !wait_until(&mut p, |_| std::fs::metadata(&watch).is_ok(), 4)? {
        fail!("the question should keep waiting while the list is open");
    }
    p.settle(0.4)?;
    p.send("y")?;
    if !wait_until(&mut p, |_| inbox("w8-2").contains(r#""answer":7"#) && inbox("w8-2").contains(r#""allow":true"#), 3)? {
        fail!("y should answer question 7, got {:?}", inbox("w8-2"));
    }
    std::fs::remove_file(path_in(&pilot, "w8-2.ask"))?;

    p.send("/")?;
    p.expect("find a worker", 5, "the line to find with")?;
    p.send("importer\r")?;
    on_screen(&mut p, "show all", 5, "Esc shows all again")?;
    p.send("ss")?;
    on_screen(&mut p, "press s again", 5, "stopping asks once more, also when the key is held down")?;
    p.settle(0.8)?;
    p.send("s")?;
    if !wait_until(&mut p, |_| inbox("w8-1").contains(r#""stop":true"#), 3)? {
        fail!("s twice should stop the worker that was found, got {:?}", inbox("w8-1"));
    }
    if inbox("w8-2").contains("stop") {
        fail!("and no other worker: {:?}", inbox("w8-2"));
    }

    p.send("\x1b[H")?;
    on_screen(&mut p, "Workers are on", 5, "Home goes to the switch")?;
    p.send("\r")?;
    on_screen(&mut p, "Workers are off", 5, "Enter turns it off")?;
    let kept = path_in(&w.jev_state(), "orchestrate");
    if !wait_until(&mut p, |_| std::fs::read_to_string(&kept).is_ok_and(|t| t.trim() == "off"), 5)? {
        fail!("the choice should be kept for the next session");
    }
    p.send("\x1b")?;
    on_screen(&mut p, "parser", 5, "the first Esc shows every worker again")?;
    p.send("\x1b")?;
    on_screen(&mut p, "ask anything", 5, "then the chat is back")?;
    p.send("\x04")?;
    let code = p.wait_exit(10)?;
    if code != 0 {
        fail!("Ctrl-D should exit with 0, got {code}");
    }
    Ok(())
}

/// `/agents` in a resumed conversation: only its own workers are listed, ones that went on
/// while it was closed are marked until opened, Enter opens one live, and another
/// conversation's worker can be neither seen nor opened.
fn agents_lists_only_this_conversations_workers_marks_what_ran_while_away_and_enter_opens_one(w: &World) -> R {
    let workers = path_in(&w.jev_state(), "workers");
    std::fs::create_dir_all(path_in(&workers, "logs"))?;
    let owner = serde_json::json!({"pid": std::process::id(), "start": null});
    let conversation = w.seed_conversation()?;
    let now_ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_err(|e| Fail(e.to_string()))?.as_millis() as u64;
    let others = "1700000000001-9";
    for (wid, part, running, of) in [("w7-1", "parser", true, conversation.as_str()), ("w7-2", "docs", false, conversation.as_str()), ("w5-3", "elsewhere", true, others)] {
        let record = serde_json::json!({
            "worker_id": wid, "path": w.repo, "repo": w.repo, "provider": "codex", "model": "gpt-x", "created_ms": now_ms - 30_000,
            "running": running, "owner": owner, "conversation": of, "part": {"title": part, "attempt": 1, "took_over": null}
        });
        std::fs::write(path_in(&workers, &format!("{wid}.json")), record.to_string())?;
    }
    std::fs::write(path_in(&workers, "w7-1.activity"), "2\nBash cargo test parser")?;
    std::fs::write(path_in(&workers, "w5-3.activity"), "2\nBash cargo test elsewhere")?;
    std::fs::write(path_in(&path_in(&workers, "logs"), "w7-2.jsonl"), "")?;
    let mut p = Pty::start(w, &["-c", &w.repo], "agents", Some(w.env(FULL)), 140, 34)?;
    p.expect("ask anything", 15, "the input")?;
    on_screen(&mut p, "◆ w1 codex ran on while away", 10, "the NEEDS YOU line of the worker that kept running")?;
    on_screen(&mut p, "◆ w2 codex finished while away", 10, "the NEEDS YOU line of the worker that finished")?;

    p.send("/agents\r")?;
    p.expect("Split big tasks across workers", 10, "the list")?;
    p.expect("1 working", 5, "its count leaves the other conversation's worker out")?;
    p.expect("done, waiting for", 5, "the finished worker's row")?;
    p.settle(0.3)?;
    if p.printed().contains("elsewhere") {
        fail!("another conversation's worker should not show anywhere:\n{}", p.screen_tail());
    }
    p.send("\r")?;
    p.expect("running 0:", 10, "Enter opens the running worker live")?;
    p.expect("message it", 5, "the view takes messages")?;
    p.send("\x1b")?;
    on_screen(&mut p, "find", 5, "Esc comes back to the list")?;
    p.send("\x1b")?;
    let fresh = redrawn(&mut p)?;
    if fresh.contains("while away") || fresh.contains("NEEDS YOU") {
        fail!("the list said what happened while away, so nothing waits any more:\n{fresh}");
    }

    for id in ["w5-3", "w3"] {
        p.send(&format!("/agents {id}\r"))?;
        p.expect(&format!("no worker {id} in this conversation"), 5, "another conversation's worker is refused")?;
    }
    p.send("/agents w2\r")?;
    p.expect("done, waiting for the planner", 10, "a finished worker of this conversation opens")?;
    p.send("\x1b")?;
    let fresh = redrawn(&mut p)?;
    if fresh.contains("while away") || fresh.contains("NEEDS YOU") || !fresh.contains("w2 codex") {
        fail!("the marks stay gone and the worker stays listed:\n{fresh}");
    }
    if p.printed().contains("elsewhere") {
        fail!("another conversation's worker should not show anywhere:\n{}", p.screen_tail());
    }
    p.send("\x04")?;
    let code = p.wait_exit(10)?;
    if code != 0 {
        fail!("Ctrl-D should exit with 0, got {code}");
    }
    Ok(())
}

/// Two conversations in one folder: what the other one changed while this turn ran (and
/// wrote down as its own) is named as changed outside the turn, left out of `/diff`, and
/// left alone by `/undo`.
fn a_file_another_conversation_changed_during_the_turn_is_not_listed_shown_or_undone(w: &World) -> R {
    let mut p = full_screen(w, "alongside", 120, 30)?;
    p.expect("ask anything", 15, "the input")?;
    p.send("run the generator alongside\r")?;
    p.expect("Generated mine.txt", 20, "the answer")?;
    p.expect("changed outside this turn (another conversation in this folder)", 10, "the note on the other conversation's file")?;
    p.settle(0.5)?;
    let opened = p.raw.len();
    p.send("/diff\r")?;
    p.expect("CHANGES", 10, "the viewer's header")?;
    p.settle(1.0)?;
    let shown = p.printed_since(opened);
    if !shown.contains("mine.txt") || shown.contains("theirs.txt") {
        fail!("/diff should show mine.txt and not theirs.txt:\n{}", tail_chars(&shown, 1500));
    }
    p.send("\x1b")?;
    p.settle(0.5)?;
    p.send("/undo\r")?;
    p.expect("Revert 1 file?", 10, "the confirmation card, for this turn's one file")?;
    p.settle(0.3)?;
    p.send("y")?;
    p.expect("reverted", 10, "the confirmation of the undo")?;
    p.settle(0.5)?;
    if std::path::Path::new(&w.repo).join("mine.txt").exists() {
        fail!("/undo should remove this turn's file");
    }
    if std::fs::read_to_string(std::path::Path::new(&w.repo).join("theirs.txt")).unwrap_or_default() != "theirs\n" {
        fail!("/undo should leave the other conversation's file alone");
    }
    p.send("\x04")?;
    let code = p.wait_exit(10)?;
    if code != 0 {
        fail!("Ctrl-D should exit with 0, got {code}");
    }
    Ok(())
}

/// What a whole redraw of the screen prints, forced by a resize there and back once the
/// last key has been taken in.
/// Wait up to `secs` for `needle` in a frame drawn whole (see [`redrawn`]): a row drawn over
/// an older one in place arrives in pieces, so the bytes printed may never hold it in one go.
pub(super) fn on_screen(p: &mut Pty, needle: &str, secs: u64, what: &str) -> R {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(secs);
    loop {
        let fresh = redrawn(p)?;
        if fresh.contains(needle) {
            return Ok(());
        }
        if std::time::Instant::now() >= deadline {
            fail!("{what}: {needle:?} in a whole frame within {secs}s, got:\n{fresh}");
        }
    }
}

fn redrawn(p: &mut Pty) -> R<String> {
    p.settle(0.6)?;
    let mark = p.raw.len();
    p.resize(141);
    p.settle(0.6)?;
    p.resize(140);
    p.settle(0.6)?;
    Ok(p.printed_since(mark))
}

/// Every file under `dir`, for a failure message.
fn walk(dir: &str) -> Vec<String> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = e.path();
        if p.is_dir() {
            out.extend(walk(&p.to_string_lossy()));
        } else {
            out.push(p.to_string_lossy().into_owned());
        }
    }
    out
}
