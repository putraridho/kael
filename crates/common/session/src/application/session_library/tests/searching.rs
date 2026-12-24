use super::marks::{mark, Mark};
use super::query::Query;
use super::search::search;
use super::*;

#[test]
fn search_finds_words_in_replies_across_projects_and_shows_the_line() {
    let (state, ..) = library("words");
    let hits = search(scan_all(&DbSessions, &state), &Query::parse("parser").unwrap(), NOW);
    assert_eq!(titles(&hits), ["parser bug", "write docs"]);
    assert!(hits[1].snippet.as_deref().unwrap().contains("Docs written about the parser"), "{:?}", hits[1].snippet);
    assert!(search(scan_all(&DbSessions, &state), &Query::parse("parser lexer").unwrap(), NOW).is_empty());
}

#[test]
fn a_line_whose_lowercase_is_longer_does_not_break_the_snippet() {
    let state = temp("fold");
    let proj = state.join("proj");
    std::fs::create_dir_all(&proj).unwrap();
    put(&state, &proj, 1, vec![turn(ProviderId::Claude, "ask", "\u{130}\u{130}\u{130} foo is here", &[])]);
    let hits = search(scan_all(&DbSessions, &state), &Query::parse("foo").unwrap(), NOW);
    assert_eq!(hits.len(), 1);
    assert!(hits[0].snippet.as_deref().unwrap().contains("foo"), "{:?}", hits[0].snippet);
    let long = format!("{} foo {}", "\u{130}".repeat(40), "z".repeat(200));
    put(&state, &proj, 2, vec![turn(ProviderId::Claude, "ask", &long, &[])]);
    let hits = search(scan_all(&DbSessions, &state), &Query::parse("foo").unwrap(), NOW);
    assert!(hits.iter().all(|h| h.snippet.as_deref().unwrap().contains("foo")), "{:?}", hits.iter().map(|h| &h.snippet).collect::<Vec<_>>());
}

#[test]
fn a_word_ending_in_capital_sigma_is_found_in_the_snippet() {
    let state = temp("sigma");
    let proj = state.join("proj");
    std::fs::create_dir_all(&proj).unwrap();
    let line = format!("{} ΟΔΟΣ {}", "a".repeat(60), "b".repeat(100));
    put(&state, &proj, 1, vec![turn(ProviderId::Claude, "ask", &line, &[])]);
    let hits = search(scan_all(&DbSessions, &state), &Query::parse("ΟΔΟΣ").unwrap(), NOW);
    assert_eq!(hits.len(), 1);
    assert!(hits[0].snippet.as_deref().unwrap().contains("ΟΔΟΣ"), "{:?}", hits[0].snippet);
    let line = format!("ΟΔΟΣ'Α {} ΟΔΟΣ end", "a".repeat(100));
    put(&state, &proj, 2, vec![turn(ProviderId::Claude, "ask", &line, &[])]);
    let hits = search(scan_all(&DbSessions, &state), &Query::parse("ΟΔΟΣ").unwrap(), NOW);
    let later: Vec<_> = hits.iter().filter_map(|h| h.snippet.as_deref()).filter(|s| s.contains("end")).collect();
    assert!(later.len() == 1 && later[0].starts_with("..."), "{later:?}");
}

#[test]
fn filters_narrow_by_provider_file_date_and_project() {
    let (state, ..) = library("filters");
    let run = |q: &str| titles(&search(scan_all(&DbSessions, &state), &Query::parse(q).unwrap(), NOW));
    assert_eq!(run("provider:codex"), ["parser bug", "write docs"]);
    assert_eq!(run("file:lexer.rs"), ["fix the lexer"]);
    assert_eq!(run("since:7d"), ["fix the lexer", "parser bug"]);
    assert_eq!(run("project:proj-b"), ["parser bug"]);
    assert_eq!(run("provider:codex since:1w parser"), ["parser bug"]);
    assert!(Query::parse("provider:nobody").is_err());
    assert!(Query::parse("since:soon").is_err());
    for odd in ["since:7日", "since:3д", "since:é", "since:"] {
        assert!(Query::parse(odd).is_err(), "{odd}");
    }
}

#[test]
fn enormous_since_filters_include_all_sessions() {
    let (state, ..) = library("huge-since");
    for filter in ["since:99999999999999d", "since:18446744073709551615d", "since:99999999999999w", "since:18446744073709551615w"] {
        let query = Query::parse(filter).unwrap();
        assert_eq!(query.since_ms, Some(u64::MAX));
        assert_eq!(search(scan_all(&DbSessions, &state), &query, NOW).len(), 3);
    }
}

#[test]
fn pinned_come_first_archived_hide_and_tags_filter() {
    let (state, ..) = library("marks");
    let all = scan_all(&DbSessions, &state);
    let docs = all.iter().find(|e| e.title() == "write docs").unwrap().path.clone();
    let lexer = all.iter().find(|e| e.title() == "fix the lexer").unwrap().path.clone();
    mark(&DbSessions, &state, &docs, &Mark::Pin(true)).unwrap();
    mark(&DbSessions, &state, &lexer, &Mark::Archive(true)).unwrap();
    mark(&DbSessions, &state, &docs, &Mark::Tag("docs".into())).unwrap();
    let run = |q: &str| titles(&search(scan_all(&DbSessions, &state), &Query::parse(q).unwrap(), NOW));
    assert_eq!(run(""), ["write docs", "parser bug"]);
    assert_eq!(run("archived"), ["fix the lexer"]);
    assert_eq!(run("all").len(), 3);
    assert_eq!(run("tag:docs"), ["write docs"]);
    assert_eq!(run("pinned"), ["write docs"]);
    mark(&DbSessions, &state, &docs, &Mark::Untag("docs".into())).unwrap();
    assert!(run("tag:docs").is_empty());
}

#[test]
fn a_search_reads_what_a_stopped_turn_wrote_and_not_the_note_for_the_models() {
    let state = temp("stopped");
    let proj = state.join("proj");
    std::fs::create_dir_all(&proj).unwrap();
    let reply = format!("Half (of) it\n{}", crate::domain::turn_record::INTERRUPTED_NOTE);
    let stopped = crate::domain::turn_record::TurnRecord { ok: false, ..turn(ProviderId::Claude, "go", &reply, &[]) };
    put(&state, &proj, 1, vec![stopped]);
    let find = |word: &str| search(scan_all(&DbSessions, &state), &Query::parse(word).unwrap(), NOW);
    assert!(find("half")[0].snippet.as_deref().unwrap().contains("Half (of) it"));
    assert!(find("interrupted").is_empty());
}
