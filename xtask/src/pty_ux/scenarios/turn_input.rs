//! Scenarios: typing during a turn, esc, bang and backslash input.

use super::prelude::*;

pub(super) const SCENARIOS: &[Scenario] = &[
    scenario!(typing_during_a_turn_queues_a_message_that_runs_after_it),
    scenario!(a_command_typed_during_a_turn_runs_at_once_and_only_messages_wait),
    scenario!(the_input_box_stays_under_the_working_row_for_the_whole_turn),
    scenario!(esc_stops_the_turn_and_sends_what_was_typed_right_after),
    scenario!(backslash_enter_adds_a_line_and_bang_runs_a_shell_command),
    scenario!(a_bang_command_stops_on_esc_or_ctrl_c_and_the_session_stays),
];

/// Wait for a new drawing of the working row's stop keycap (`[esc] stop`, or ` esc  stop` with colour on).
fn expect_stop_key(p: &mut Pty, timeout: f64, what: &str) -> R {
    let deadline = Instant::now() + Duration::from_secs_f64(timeout);
    let key = "<stop-key>";
    loop {
        let seen = STOP_KEY.find_iter(&p.printed()).count();
        if seen > p.counts.get(key).copied().unwrap_or(0) {
            p.counts.insert(key.to_string(), seen);
            return Ok(());
        }
        if Instant::now() >= deadline || (p.eof && p.poll().is_some()) {
            fail!("{what} ('[esc] stop') within {timeout}s, got:\n{}", p.screen_tail());
        }
        p.pump(0.1)?;
    }
}

fn typing_during_a_turn_queues_a_message_that_runs_after_it(w: &World) -> R {
    let mut p = Pty::new(w, &[&w.repo], "queue")?;
    prompt_ready(&mut p, 15)?;
    p.send("slow work please\r")?;
    expect_stop_key(&mut p, 15.0, "the working row of the slow turn")?;
    p.settle(0.3)?;
    p.send("and then hello")?;
    p.expect("› and then hello", 5, "the typed message in the box")?;
    p.send("\r")?;
    p.expect("#1 and then hello", 5, "the queued message above the box")?;
    p.expect("✓ claude", 20, "the end of the slow turn")?;
    p.expect("you    and then hello", 10, "the queued message run as the next one")?;
    p.expect(ANSWER, 20, "the answer to the queued message")?;
    wait_prompt(&mut p, 10, "the next prompt")?;
    quit_with_ctrl_d(&mut p)
}

fn a_command_typed_during_a_turn_runs_at_once_and_only_messages_wait(w: &World) -> R {
    let mut p = Pty::new(w, &[&w.repo], "commands-during")?;
    prompt_ready(&mut p, 15)?;
    p.send("lingering work please\r")?;
    expect_stop_key(&mut p, 15.0, "the working row of the long turn")?;
    p.settle(0.3)?;
    p.send("/cost\r")?;
    p.expect("COST THIS SESSION", 5, "/cost shown at once, while the turn works")?;
    p.send("/thinking on\r")?;
    p.expect("/thinking on · from the next turn", 5, "the setting confirmed at once")?;
    p.send("/clear\r")?;
    p.expect("/clear can't run while a turn works", 5, "why /clear waits for no turn")?;
    if !wait_until(&mut p, |p| p.vt.screen().iter().any(|r| r.starts_with("› /clear")), 5)? {
        fail!("/clear should be back in the box:\n{}", p.screen_tail());
    }
    p.send("\x15")?;
    p.send("and then hello\r")?;
    p.expect("#1 and then hello", 5, "the message waiting above the box")?;
    if p.printed().contains("#1 /") || p.printed().contains("#2 /") {
        fail!("no command should wait in the queue:\n{}", p.screen_tail());
    }
    p.expect("✓ claude", 20, "the end of the long turn")?;
    p.expect("thinking: on", 10, "the setting applied once the turn ended")?;
    p.expect("you    and then hello", 10, "the waiting message run next")?;
    wait_prompt(&mut p, 20, "the next prompt")?;
    quit_with_ctrl_d(&mut p)
}

fn says_queue(p: &Pty) -> bool {
    let f = footer(p);
    starts_with_mode_word(&f) && QUEUE_KEY.is_match(&f)
}

fn the_input_box_stays_under_the_working_row_for_the_whole_turn(w: &World) -> R {
    let mut p = Pty::new(w, &[&w.repo], "field")?;
    prompt_ready(&mut p, 15)?;
    p.send("slow work please\r")?;
    p.expect("type to queue a message for after this turn", 15, "the input with its turn hint")?;
    p.settle(0.2)?;
    let rows: Vec<String> = p.vt.screen().into_iter().filter(|r| !r.trim().is_empty()).collect();
    let work: Vec<usize> = rows.iter().enumerate().filter(|(_, r)| STOP_KEY.is_match(r)).map(|(i, _)| i).collect();
    let boxes: Vec<usize> = rows.iter().enumerate().filter(|(_, r)| r.starts_with("› ")).map(|(i, _)| i).collect();
    let right_under = match work.last() {
        Some(&last) => boxes.iter().find(|&&b| b > last) == Some(&(last + 1)),
        None => false,
    };
    if work.is_empty() || boxes.is_empty() || !right_under {
        fail!("the input should sit right under the working row:\n{}", p.screen_tail());
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    while !says_queue(&p) && Instant::now() < deadline {
        p.pump(0.1)?;
    }
    if !says_queue(&p) || footer(&p).to_lowercase().contains("esc") {
        fail!("the status line should say what Enter does now, and leave esc to the working row:\n{}", p.screen_tail());
    }
    p.send("and then hello")?;
    p.expect("› and then hello", 5, "what is typed in the box")?;
    p.send("\r")?;
    p.expect("#1 and then hello", 5, "the waiting message above the box")?;
    p.expect("✓ claude", 20, "the end of the turn")?;
    p.expect(ANSWER, 20, "the answer to the queued message")?;
    wait_prompt(&mut p, 10, "the next prompt")?;
    if STOP_KEY.is_match(&screen_text(&p.vt)) {
        fail!("the working row must be gone once the turn is over:\n{}", p.screen_tail());
    }
    quit_with_ctrl_d(&mut p)
}

fn esc_stops_the_turn_and_sends_what_was_typed_right_after(w: &World) -> R {
    let mut p = Pty::new(w, &[&w.repo], "esc")?;
    prompt_ready(&mut p, 15)?;
    p.send("slow work please\r")?;
    expect_stop_key(&mut p, 15.0, "the working row of the slow turn")?;
    p.settle(0.3)?;
    p.send("do this now")?;
    p.expect("› do this now", 5, "the typed message in the box")?;
    p.send("\x1b")?;
    p.expect("Stopped after", 10, "the stopped turn")?;
    p.expect("you    do this now", 10, "the message run at once")?;
    p.expect(ANSWER, 20, "its answer")?;
    quit_with_ctrl_d(&mut p)
}

fn backslash_enter_adds_a_line_and_bang_runs_a_shell_command(w: &World) -> R {
    let mut p = Pty::new(w, &[&w.repo], "backslash")?;
    prompt_ready(&mut p, 15)?;
    let start = p.raw.len();
    p.send("first line\\\r")?;
    let added = |p: &Pty| {
        let rows = p.vt.screen();
        match rows.iter().rposition(|r| r.starts_with("› first line")) {
            Some(i) => i + 1 < rows.len() && rows[i + 1].trim().is_empty(),
            None => false,
        }
    };
    let added = wait_until(&mut p, added, 3)?;
    p.settle(0.3)?;
    if text(&p.raw[start..]).contains("✓ claude") || !added {
        fail!("backslash then Enter must add a line, not send the message:\n{}", p.screen_tail());
    }
    ask(&mut p, "second line")?;
    p.send("!echo shell-says-hi\r")?;
    p.expect("✓ exit 0", 10, "the shell block's head with its exit status")?;
    if !screen_text(&p.vt).contains("$ echo shell-says-hi ┄") {
        fail!("the head should carry the command:\n{}", p.screen_tail());
    }
    if screen_text(&p.vt).contains("you    !echo") {
        fail!("no `you` row repeats the command:\n{}", p.screen_tail());
    }
    wait_prompt(&mut p, 10, "the next prompt")?;
    if !p.vt.screen().iter().any(|r| r.trim() == "shell-says-hi") {
        fail!("the shell output should show as its own line:\n{}", p.screen_tail());
    }
    quit_with_ctrl_d(&mut p)
}

fn a_bang_command_stops_on_esc_or_ctrl_c_and_the_session_stays(w: &World) -> R {
    let mut p = Pty::new(w, &[&w.repo], "bang-stop")?;
    prompt_ready(&mut p, 15)?;
    for (key, name) in [("\x1b", "Esc"), ("\x03", "Ctrl-C")] {
        p.send("!sleep 30\r")?;
        let running = |p: &Pty| {
            let screen = screen_text(&p.vt);
            screen.contains("running sleep 30") && STOP_KEY.is_match(&screen)
        };
        if !wait_until(&mut p, running, 10)? {
            fail!("the working row should name the command ({name}):\n{}", p.screen_tail());
        }
        let started = Instant::now();
        p.send(key)?;
        p.expect("■ stopped", 5, &format!("the command stopped by {name}"))?;
        if !screen_text(&p.vt).contains("$ sleep 30 ─") {
            fail!("the block's head should say it was stopped:\n{}", p.screen_tail());
        }
        if since(started) > 4.0 {
            fail!("{name} took {:.1}s to stop the command", since(started));
        }
        wait_prompt(&mut p, 10, &format!("the prompt after {name}"))?;
        if p.poll().is_some() {
            fail!("{name} must stop the command, not end the session");
        }
    }
    if STOP_KEY.is_match(&screen_text(&p.vt)) {
        fail!("the working row must be gone once the command stopped:\n{}", p.screen_tail());
    }
    ask(&mut p, "explain quick")?;
    quit_with_ctrl_d(&mut p)
}
