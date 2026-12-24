use super::*;
use crate::domain::turn_record::{TurnShown, CALL_BACK_MARK, INTERRUPTED_NOTE, MOVED_NOTE, UNDO_NOTE};
use kael_shared::ProviderId;

fn turn(prompt: &str, reply: &str, asked_ms: u64) -> TurnRecord {
    TurnRecord { prompt: prompt.into(), provider: ProviderId::Claude, model: "m".into(), reply: reply.into(), tools: vec![], ok: true, shown: TurnShown { asked_ms, ..TurnShown::default() } }
}

fn failed(prompt: &str, reply: &str, asked_ms: u64) -> TurnRecord {
    TurnRecord { ok: false, ..turn(prompt, reply, asked_ms) }
}

fn asked(log: Vec<TurnRecord>) -> Vec<(String, usize)> {
    let mut sessions = Sessions::new();
    sessions.log = log;
    sessions.asked_messages().into_iter().map(|m| (m.text, m.end)).collect()
}

#[test]
fn a_message_reaches_to_the_next_one_with_all_that_came_of_it() {
    let log = vec![
        turn("first", "a", 10),
        failed("first", UNDO_NOTE, 0),
        turn(&format!("{CALL_BACK_MARK} you handed out has ended."), "merged", 12),
        turn("second", "b", 20),
    ];
    assert_eq!(asked(log), [("first".to_string(), 3), ("second".to_string(), 4)]);
    assert!(asked(vec![]).is_empty());
}

#[test]
fn the_attempts_of_one_message_count_once() {
    let moved = format!("half\n{MOVED_NOTE}");
    let log = vec![
        failed("one", "(no answer: limit)", 10),
        turn("one", "a", 10),
        failed("two", &moved, 20),
        turn("two", "b", 20),
        failed("old", "(no answer: limit)", 0),
        turn("old", "c", 0),
        failed("stopped", &moved, 30),
        turn("another", "d", 40),
    ];
    let ends = [("one", 2), ("two", 4), ("old", 6), ("stopped", 7), ("another", 8)];
    assert_eq!(asked(log), ends.map(|(text, end)| (text.to_string(), end)));
}

#[test]
fn the_same_words_sent_twice_are_two_messages() {
    let log = vec![turn("go on", "a", 0), turn("go on", "b", 0), failed("go on", INTERRUPTED_NOTE, 30), turn("go on", "c", 40)];
    assert_eq!(asked(log).iter().map(|(_, end)| *end).collect::<Vec<_>>(), [1, 2, 3, 4]);
}

#[test]
fn notes_in_front_of_a_message_are_left_out_and_its_own_lines_stay() {
    assert_eq!(typed("I ran `ls` in the shell; it exited 0.\n\n---\n\nfix that"), "fix that");
    assert_eq!(typed("Title\n\n---\n\nbody"), "Title\n\n---\n\nbody");
    assert_eq!(typed(" plain "), "plain");
}

#[test]
fn a_copy_is_named_after_the_chat_and_counted() {
    let taken = |names: &[&str]| names.iter().map(|n| n.to_string()).collect::<Vec<_>>();
    assert_eq!(fork_name("Fix the parser", &[]), "Fix the parser (fork)");
    assert_eq!(fork_name("Fix the parser (fork)", &taken(&["Fix the parser", "Fix the parser (fork)"])), "Fix the parser (fork 2)");
    assert_eq!(fork_name("Fix the parser (fork 2)", &taken(&["Fix the parser (fork)", "Fix the parser (fork 2)"])), "Fix the parser (fork 3)");
    assert_eq!(fork_name("About (forks)", &[]), "About (forks) (fork)");
    assert_eq!(fork_name("(fork)", &[]), "(fork) (fork)");
    assert_eq!(fork_name("", &taken(&["fork 1"])), "fork 2");
    let long = fork_name(&"word ".repeat(40), &[]);
    assert!(long.ends_with("… (fork)") && long.chars().count() <= MAX_GENERATED_CHARS + 9, "{long}");
}
