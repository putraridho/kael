use super::transfer::*;
use super::*;

#[test]
fn an_export_imports_into_another_project_and_resumes_there() {
    let (state, a, _) = library("export");
    let entry = scan_all(&DbSessions, &state).into_iter().find(|e| e.title() == "fix the lexer").unwrap();
    let file = state.join("out.json");
    export_to(&DbSessions, &SystemHost, &entry, &file).unwrap();
    assert!(export_to(&DbSessions, &SystemHost, &entry, &file).is_err(), "never overwrites");
    let other = state.join("proj-c");
    std::fs::create_dir_all(&other).unwrap();
    let moved = import_file(&DbSessions, &SystemHost, &state, &other, &file, NOW).unwrap();
    let listed = session_file::list_sessions(&state, &other, NOW, None);
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].path, moved);
    assert_eq!(listed[0].title, "fix the lexer");
    assert_eq!(session_file::list_sessions(&state, &a, NOW, None).len(), 2);
    assert!(matches!(import_file(&DbSessions, &SystemHost, &state, &other, &state.join("nope.json"), NOW), Err(ImportError::Unreadable(_))));
    std::fs::write(state.join("junk.json"), "{}").unwrap();
    assert!(matches!(import_file(&DbSessions, &SystemHost, &state, &other, &state.join("junk.json"), NOW), Err(ImportError::NotASession(_))));
}

#[test]
fn export_masks_secrets_without_changing_the_stored_session() {
    let state = temp("export-secrets");
    let project = state.join("project");
    std::fs::create_dir_all(&project).unwrap();
    let original_path = put(&state, &project, 1, vec![turn(
        ProviderId::Claude,
        concat!(r#"use {"pass"#, r#"word": "hunter2hunter2"}"#),
        concat!("SEC", "RET = replysecret"),
        &[
            concat!("Bash curl https://alice:", "toolpassword@example.com"),
            concat!("Read xai-", "abcdefghijklmnopqrstuvwx"),
        ],
    )]);
    let original = DbSessions.render_session(&session_file::load_path(&project, &original_path).unwrap());
    let entry = scan_all(&DbSessions, &state).into_iter().next().unwrap();
    let output = state.join("export.json");
    export_to(&DbSessions, &SystemHost, &entry, &output).unwrap();
    let exported = std::fs::read_to_string(&output).unwrap();
    for secret in ["hunter2", "replysecret", "toolpassword", "xai-abcdefghijklmnopqrstuvwx"] {
        assert!(!exported.contains(secret), "{exported}");
        assert!(original.contains(secret));
    }
    let saved = DbSessions.parse_session(&exported).unwrap();
    let turn = &saved.sessions.log()[0];
    assert!(turn.prompt.contains("[REDACTED]"));
    assert!(turn.reply.contains("[REDACTED]"));
    assert!(turn.tools.iter().all(|tool| tool.contains("[REDACTED]")));
    assert_eq!(DbSessions.render_session(&session_file::load_path(&project, &original_path).unwrap()), original);
    assert!(entry.saved.sessions.log()[0].prompt.contains("hunter2"));
}

#[test]
fn an_imported_chat_still_counts_as_uncensored_after_a_compaction() {
    let mut before = Sessions::new();
    before.record(turn(ProviderId::NanoGpt, "one", "r1", &[]));
    let mut sessions = before.compacted(None);
    sessions.record(turn(ProviderId::Claude, "two", "r2", &[]));
    let state = temp("uncensored");
    let saved = SavedSession { project: "/elsewhere".into(), saved_ms: 5, sessions, current: None, mode: None };
    let file = state.join("export.json");
    std::fs::write(&file, DbSessions.render_session(&saved)).unwrap();
    let key = import_file(&DbSessions, &SystemHost, &state, &state, &file, NOW).unwrap();
    assert!(session_file::load_moved(&key).unwrap().sessions.ran_uncensored());
}
