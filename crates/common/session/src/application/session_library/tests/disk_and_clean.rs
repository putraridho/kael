use super::upkeep::*;
use super::marks::{mark, Mark};
use super::*;

#[test]
fn disk_use_counts_by_project_and_clean_spares_pinned() {
    let (state, ..) = library("clean");
    let usage = disk_use(&scan_all(&DbSessions, &state));
    assert_eq!((usage.sessions, usage.by_project.len()), (3, 2));
    let old = scan_all(&DbSessions, &state).into_iter().find(|e| e.title() == "write docs").unwrap().path;
    mark(&DbSessions, &state, &old, &Mark::Pin(true)).unwrap();
    let empty = SavedSession { project: "/p".into(), saved_ms: NOW, sessions: Sessions::new(), current: None, mode: None };
    let key = session_file::new_session_file(&state, Path::new("/p"), NOW);
    session_file::save(&state, &key, &empty, None).unwrap();
    let (n, _) = clean(&DbSessions, &state, 10, NOW);
    assert_eq!(n, 1);
    assert_eq!(scan_all(&DbSessions, &state).len(), 3);
    mark(&DbSessions, &state, &old, &Mark::Pin(false)).unwrap();
    assert_eq!(clean(&DbSessions, &state, 10, NOW).0, 1);
    assert_eq!(scan_all(&DbSessions, &state).len(), 2);
}

#[test]
fn clean_with_enormous_age_keeps_readable_nonempty_sessions() {
    let (state, ..) = library("huge-clean");
    for days in [999_999_999_999, u64::MAX] {
        assert_eq!(clean(&DbSessions, &state, days, NOW), (0, 0));
        assert_eq!(scan_all(&DbSessions, &state).len(), 3);
        assert_eq!(clean(&DbSessions, &state, days, u64::MAX), (0, 0));
        assert_eq!(scan_all(&DbSessions, &state).len(), 3);
    }
}

#[test]
fn legacy_single_files_are_taken_in_by_the_database() {
    let state = temp("legacy");
    let project = state.join("proj");
    std::fs::create_dir_all(&project).unwrap();
    let mut sessions = Sessions::new();
    sessions.record(turn(ProviderId::Claude, "old work", "ok", &[]));
    let saved = SavedSession { project: session_file::project_key(&project), saved_ms: NOW - DAY_MS, sessions, current: None, mode: None };
    let legacy = session_file::legacy_session_file(&state, &project);
    std::fs::create_dir_all(legacy.parent().unwrap()).unwrap();
    write_atomic(&legacy, &DbSessions.render_session(&saved)).unwrap();
    std::fs::write(state.join("sessions").join("zzz.json"), "not a session").unwrap();
    assert_eq!(migrate_legacy(&DbSessions, &SystemHost, &state), 0);
    assert!(legacy.exists(), "left as a backup");
    let listed = session_file::list_sessions(&state, &project, NOW, None);
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].title, "old work");
}
