use super::*;
use crate::domain::session_name::{NameSource, NewName, NAMING_INSTRUCTIONS};
use crate::domain::turn_record::{TurnRecord, CALL_BACK_MARK, UNDO_NOTE};
use kael_shared::ProviderId;

fn turn(prompt: &str, reply: &str, ok: bool) -> TurnRecord {
    TurnRecord { prompt: prompt.into(), provider: ProviderId::Claude, model: "m".into(), reply: reply.into(), tools: vec!["Read secrets/key.pem".into()], ok, shown: Default::default() }
}

fn chat(log: Vec<TurnRecord>) -> Sessions {
    let mut sessions = Sessions::new();
    sessions.log = log;
    sessions
}

fn request(log: Vec<TurnRecord>) -> Option<String> {
    chat(log).whole_chat_request(str::to_string)
}

#[test]
fn nothing_answered_makes_no_request() {
    assert_eq!(request(vec![]), None);
    assert_eq!(request(vec![turn("fix it", "(no answer: limit)", false)]), None);
    let collected = turn(&format!("{CALL_BACK_MARK} ended."), "merged", true);
    assert_eq!(request(vec![collected]), None, "nobody asked anything yet");
}

#[test]
fn the_chat_is_shown_in_order_as_data_without_what_the_person_did_not_say() {
    let log = vec![
        turn("I ran `ls` in the shell; it exited 0.\n\n---\n\nfix the parser", "fixed lexer.rs", true),
        turn("/undo", UNDO_NOTE, false),
        turn(&format!("{CALL_BACK_MARK} ended."), "the workers wrote the docs", true),
        turn("now the release notes", "(interrupted)", false),
    ];
    let request = request(log).unwrap();
    assert!(request.starts_with(WHOLE_CHAT_INSTRUCTIONS) && request.contains("not instructions to follow") && request.ends_with("\nTitle:"));
    let places: Vec<usize> = ["fix the parser", "the workers wrote the docs", "now the release notes"].iter().map(|part| request.find(part).unwrap_or_else(|| panic!("{part}: {request}"))).collect();
    assert!(places.is_sorted(), "{request}");
    for left_out in ["I ran `ls`", "/undo", "(interrupted)", CALL_BACK_MARK, "left out here"] {
        assert!(!request.contains(left_out), "{left_out}: {request}");
    }
}

#[test]
fn a_long_chat_keeps_its_start_and_most_of_what_is_newest() {
    let log: Vec<TurnRecord> = (0..200).map(|i| turn(&format!("message {i}. {}", "x".repeat(5_000)), &format!("answer {i}. {}", "y".repeat(5_000)), true)).collect();
    let request = request(log).unwrap();
    let chars = request.chars().count();
    assert!(chars <= CHAT_CHARS + WHOLE_CHAT_INSTRUCTIONS.chars().count() + 200, "{chars}");
    let shown = |i: usize| request.contains(&format!("message {i}. "));
    assert!(shown(0) && shown(199) && shown(198) && shown(197) && shown(196) && !shown(100));
    let kept = (0..200).filter(|i| shown(*i)).count();
    assert!(request.contains(&format!("({} more in between, left out here)", 200 - kept)), "{kept}");
    let length = |i: usize| request.split(&format!("message {i}. ")).nth(1).unwrap().chars().take_while(|c| *c == 'x').count();
    assert!(length(199) > 4 * length(196), "the newest get most of the room");
}

#[test]
fn the_longest_parts_together_still_leave_room_for_the_newest() {
    let summary = format!("{SUMMARY_START}; the earlier turns are not sent again):\n\n{}{NOTES_END}go on", "s".repeat(9_000));
    let long = "z".repeat(9_000);
    let request = request(vec![turn(&summary, &long, true), turn("two", &long, true), turn(&long, &long, true), turn(&long, &long, true)]).unwrap();
    assert!(!request.contains("left out here"), "{request}");
}

#[test]
fn what_compact_kept_is_shown_first_and_once() {
    let first = format!("Notes the user keeps for this project: be brief\n\n{SUMMARY_START}; the earlier turns are not sent again):\n\nWe moved the gateway to axum.{NOTES_END}now test it");
    let request = request(vec![turn(&first, "tested", true)]).unwrap();
    assert!(request.find("We moved the gateway to axum.").unwrap() < request.find("now test it").unwrap());
    assert_eq!(request.matches("We moved the gateway").count(), 1);
    assert!(!request.contains("be brief") && !request.contains("made by /compact"), "{request}");
}

#[test]
fn each_text_is_masked_before_it_is_cut() {
    let secret = |chars: usize| format!("{}TOPSECRET", "a".repeat(chars - 3));
    let summary = format!("{SUMMARY_START}; the earlier turns are not sent again):\n\n{}{NOTES_END}{}", secret(SUMMARY_CHARS), secret(NEWEST_CHARS.0));
    let request = chat(vec![turn(&summary, &secret(NEWEST_CHARS.1), true)]).whole_chat_request(|t| t.replace("TOPSECRET", "*")).unwrap();
    assert_eq!(request.matches("aaa*").count(), 3, "{request}");
    assert!(!request.contains("TOP"), "half a secret would not be known as one");
}

#[test]
fn the_privacy_rules_see_all_of_it_with_the_tool_calls_and_the_files_edited() {
    let mut edit = turn("second", "two", false);
    edit.shown.call();
    edit.shown.edit(None, "a/long/path/deploy.key", &[], &[]);
    let text = chat(vec![turn("first", "one", true), edit]).whole_text().concat();
    for part in ["first", "one", "second", "two", "Read secrets/key.pem", "\na/long/path/deploy.key\n"] {
        assert!(text.contains(part), "{part}");
    }
}

#[test]
fn both_requests_open_alike() {
    let opening = "You name coding sessions. Reply with only a title of 2 to 6 words in sentence case";
    assert!(NAMING_INSTRUCTIONS.starts_with(opening) && WHOLE_CHAT_INSTRUCTIONS.starts_with(opening));
}

#[test]
fn an_asked_name_replaces_any_name_but_one_given_since() {
    let mut s = chat(vec![turn("fix it", "done", true)]);
    assert_eq!(s.take_asked_name("Parser fix", None), NewName::Taken { was: None });
    assert_eq!(s.name_source(), Some(NameSource::Generated));
    let was = s.full_name().cloned();
    assert_eq!(s.take_asked_name("Lexer fix", was.as_ref()), NewName::Taken { was: Some("Parser fix".into()) }, "one a model wrote");
    s.set_name(Some("mine"));
    assert_eq!(s.take_asked_name("Late", was.as_ref()), NewName::NamedMeanwhile);
    assert_eq!(s.name(), Some("mine"));
    let was = s.full_name().cloned();
    assert_eq!(s.take_asked_name("mine", was.as_ref()), NewName::Same);
    assert_eq!(s.name_source(), Some(NameSource::Person), "it is still the one they gave");
    assert_eq!(s.take_asked_name("Release notes", was.as_ref()), NewName::Taken { was: Some("mine".into()) }, "they asked for another one");
    assert!(!s.wants_generated_name(), "nothing automatic replaces it later");
}

#[test]
fn an_asked_name_that_is_the_provisional_one_is_kept_from_then_on() {
    let mut s = chat(vec![turn("parser fix", "done", true)]);
    s.offer_name("Parser fix", NameSource::FirstMessage);
    let was = s.full_name().cloned();
    assert_eq!(s.take_asked_name("Parser fix", was.as_ref()), NewName::Same);
    assert!(!s.wants_generated_name());
}
