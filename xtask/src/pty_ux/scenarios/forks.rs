//! Scenarios: `/fork`, by its number, from the picker, and while a turn runs.

use super::prelude::*;
use super::screen::{full_screen, on_screen, turn_over};

pub(super) const SCENARIOS: &[Scenario] = &[
    scenario!(fork_goes_on_in_a_copy_and_resume_brings_the_first_chat_back),
    scenario!(a_message_picked_in_the_fork_list_opens_the_copy_up_to_it),
    scenario!(a_fork_during_a_turn_stops_it_and_leaves_it_in_the_first_chat),
];

fn fork_goes_on_in_a_copy_and_resume_brings_the_first_chat_back(w: &World) -> R {
    let mut p = Pty::new(w, &[&w.repo], "fork")?;
    prompt_ready(&mut p, 15)?;
    p.send("/fork\r")?;
    p.expect("Nothing to fork yet", 10, "/fork in a new chat")?;
    wait_prompt(&mut p, 5, "the prompt")?;
    ask(&mut p, "edit a file quick")?;
    ask(&mut p, "explain the second thing quick")?;
    p.send("/rename parser fix\r")?;
    p.expect("this session is now called", 10, "the name")?;
    p.send("/fork\r")?;
    p.expect("explain the second thing quick  (whole chat)", 10, "the messages, by number")?;
    p.expect("/fork <number>", 5, "how to take one")?;
    let mark = p.raw.len();
    p.send("/fork 1\r")?;
    p.expect("You are now in \u{201c}parser fix (fork)\u{201d}, a copy up to message 1 of 2.", 10, "which chat this is now")?;
    p.expect("/resume goes back to it", 5, "where the first chat is")?;
    wait_prompt(&mut p, 5, "the prompt")?;
    if p.printed_since(mark).contains("explain the second thing") {
        fail!("the copy should not show what it left out:\n{}", p.tail());
    }
    if !exists(&path_in(&w.repo, "new.txt")) {
        fail!("a fork leaves the files as they are");
    }
    ask(&mut p, "go another way quick")?;
    p.send("/resume 1\r")?;
    p.expect("resumed 2 turns", 10, "the first chat, with both its messages")?;
    quit_with_ctrl_d(&mut p)
}

fn a_message_picked_in_the_fork_list_opens_the_copy_up_to_it(w: &World) -> R {
    let mut p = full_screen(w, "fork-picker", 140, 40)?;
    p.expect("ask anything", 15, "the input")?;
    for message in ["explain quick\r", "explain the second thing quick\r"] {
        p.send(message)?;
        turn_over(&mut p)?;
    }
    p.send("/fork\r")?;
    on_screen(&mut p, "Copies the whole chat.", 10, "the picker, on the newest message")?;
    p.send("\x1b[B")?;
    on_screen(&mut p, "Leaves out the message after it.", 5, "what the copy up to the first one leaves out")?;
    p.send("\r")?;
    on_screen(&mut p, "a copy up to message 1 of 2.", 10, "the copy, open")?;
    p.send("\x15\x04")?;
    match p.wait_exit(10)? {
        0 => Ok(()),
        code => fail!("Ctrl-D should exit with 0, got {code}"),
    }
}

fn a_fork_during_a_turn_stops_it_and_leaves_it_in_the_first_chat(w: &World) -> R {
    let mut p = Pty::new(w, &["--model", "claude", &w.repo], "fork-during")?;
    prompt_ready(&mut p, 15)?;
    ask(&mut p, "explain quick")?;
    p.send("lingering work please\r")?;
    p.expect("a.txt", 15, "the turn at work")?;
    p.settle(0.5)?;
    p.send("/fork 5\r")?;
    p.expect("There is no message 5", 5, "a message there isn't")?;
    if p.printed().contains("Stopped after") {
        fail!("nothing to fork, so the turn goes on:\n{}", p.screen_tail());
    }
    p.send("/fork 1\r")?;
    p.expect("Stopped after", 10, "the stopped turn")?;
    p.expect("a copy up to message 1 of 2.", 10, "the copy, without the message that ran")?;
    wait_prompt(&mut p, 5, "the prompt")?;
    p.send("/resume 1\r")?;
    p.expect("resumed 2 turns", 10, "the first chat, with the stopped message")?;
    quit_with_ctrl_d(&mut p)
}
