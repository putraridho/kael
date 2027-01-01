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

/// A chat of an app's that ran `command` and read `secrets/a.yml`, and a session of it.
fn session_of_a_chat(state: &std::path::Path, project: &std::path::Path, command: &str) -> PathBuf {
    use crate::infrastructure::session_import::{load, Source};
    let chat = state.join("chat.jsonl");
    let asks = serde_json::json!({ "type": "user", "message": { "role": "user", "content": "go" } });
    let runs = serde_json::json!({ "type": "assistant", "message": { "content": [{ "type": "tool_use", "id": "1", "name": "Bash", "input": { "command": command } }, { "type": "tool_use", "id": "2", "name": "Read", "input": { "file_path": "secrets/a.yml" } }, { "type": "text", "text": "done" }] } });
    std::fs::write(&chat, format!("{asks}\n{runs}\n")).unwrap();
    put(state, project, 1, load(Source::ClaudeCode, &chat, project).unwrap())
}

#[test]
fn an_export_of_another_apps_chat_shows_no_secret_of_its_commands() {
    let (bearer, password) = (concat!("made", "UpTokenValue12345"), concat!("hunter2", "hunter2"));
    for (n, command) in [
        format!("curl -H \"Authorization: Bearer {bearer}\" https://example.com; cat secrets/a.yml"),
        format!("ls\ncurl -H \"Authorization: Bearer {bearer}\" https://example.com\nDB_PASSWORD={password} x\nmysql --password {password}; cat secrets/a.yml"),
    ].into_iter().enumerate() {
        let state = temp(&format!("export-app-{n}"));
        let project = state.join("project");
        std::fs::create_dir_all(&project).unwrap();
        session_of_a_chat(&state, &project, &command);
        let entry = scan_all(&DbSessions, &state).into_iter().next().unwrap();
        assert!(!DbSessions.render_session(&entry.saved).contains(password), "it isn't saved either");
        let file = state.join("out.json");
        export_to(&DbSessions, &SystemHost, &entry, &file).unwrap();
        let exported = std::fs::read_to_string(&file).unwrap();
        assert!(!exported.contains(bearer) && !exported.contains(password), "{exported}");
        let files = DbSessions.parse_session(&exported).unwrap().sessions.files();
        assert!(files.values().any(|files| files.named().any(|path| path == "secrets/a.yml")), "{files:?}");
        let old = exported.replace("\"blanked\":true,", "").replace("\"named\":[", &format!("\"named\":[\"{bearer}\","));
        let saved = DbSessions.parse_session(&old).unwrap();
        assert!(DbSessions.render_session(&saved).contains(bearer), "Kael 1.72.0 saved it");
        let (file, entry) = (state.join("old.json"), LibraryEntry { saved, ..entry });
        export_to(&DbSessions, &SystemHost, &entry, &file).unwrap();
        assert!(!std::fs::read_to_string(&file).unwrap().contains(bearer));
    }
}

#[test]
fn a_chat_that_goes_to_another_project_still_names_its_files_in_full() {
    let state = temp("import-whole");
    let (project, other) = (state.join("project"), state.join("other"));
    [&project, &other].iter().for_each(|dir| std::fs::create_dir_all(dir).unwrap());
    session_of_a_chat(&state, &project, "ls");
    let entry = scan_all(&DbSessions, &state).into_iter().next().unwrap();
    let file = state.join("out.json");
    export_to(&DbSessions, &SystemHost, &entry, &file).unwrap();
    import_file(&DbSessions, &SystemHost, &state, &other, &file, NOW).unwrap();
    let whole = project.join("secrets/a.yml").to_string_lossy().into_owned();
    let all = scan_all(&DbSessions, &state);
    let has_it = all.iter().filter(|entry| entry.saved.sessions.files().values().any(|files| files.named().any(|path| path == whole) && files.unseen_by().is_some()));
    assert_eq!(has_it.count(), 1, "{whole}");
}

#[test]
fn a_summary_of_an_old_chat_is_exported_without_its_secrets_too() {
    let state = temp("export-summed-up");
    let secret = concat!("made", "UpTokenValue12345");
    session_of_a_chat(&state, &state, "cat secrets/a.yml");
    let mut entry = scan_all(&DbSessions, &state).into_iter().next().unwrap();
    entry.saved.sessions = entry.saved.sessions.compacted(None);
    let old = DbSessions.render_session(&entry.saved).replace("\"blanked\":true,", "").replace("\"named\":[", &format!("\"named\":[\"{secret}\","));
    entry.saved = DbSessions.parse_session(&old).unwrap();
    entry.saved.sessions = entry.saved.sessions.compacted(None);
    assert!(DbSessions.render_session(&entry.saved).contains(secret));
    let file = state.join("out.json");
    export_to(&DbSessions, &SystemHost, &entry, &file).unwrap();
    assert!(!std::fs::read_to_string(&file).unwrap().contains(secret));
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

#[test]
fn what_one_person_allowed_is_not_allowed_by_who_gets_the_export() {
    let state = temp("export-allowed");
    session_of_a_chat(&state, &state, "ls");
    let mut entry = scan_all(&DbSessions, &state).into_iter().next().unwrap();
    entry.saved.sessions.allow_unseen(true);
    let kept = DbSessions.render_session(&entry.saved);
    let is_allowed = |text: &str| DbSessions.parse_session(text).unwrap().sessions.unseen_allowed();
    assert!(is_allowed(&kept) && DbSessions.parse_session(&kept).unwrap().sessions.compacted(None).unseen_allowed());
    let file = state.join("out.json");
    export_to(&DbSessions, &SystemHost, &entry, &file).unwrap();
    assert!(!is_allowed(&std::fs::read_to_string(&file).unwrap()));
    std::fs::write(&file, &kept).unwrap();
    let moved = import_file(&DbSessions, &SystemHost, &state, &state.join("other"), &file, NOW).unwrap();
    assert!(!session_file::load_path(&state.join("other"), &moved).unwrap().sessions.unseen_allowed());
}
