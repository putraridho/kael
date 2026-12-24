use super::*;

#[cfg(unix)]
#[test]
fn file_rules_use_the_absolute_path_spelling_and_the_right_field() {
    let rule = |tool: &str, input: Value, blocked: Option<&str>| allow_rule(tool, &tool_input_from_json(&input), blocked, &places());
    assert_eq!(rule("Write", json!({"file_path": "/work/app/src/a.rs"}), None).as_deref(), Some("Edit(//work/app/src/a.rs)"));
    assert_eq!(rule("Edit", json!({"file_path": "/work/app/a.rs"}), None).as_deref(), Some("Edit(//work/app/a.rs)"));
    assert_eq!(rule("MultiEdit", json!({"file_path": "/work/app/a.rs"}), None).as_deref(), Some("Edit(//work/app/a.rs)"));
    assert_eq!(rule("NotebookEdit", json!({"notebook_path": "/work/app/n.ipynb"}), None).as_deref(), Some("Edit(//work/app/n.ipynb)"));
    assert_eq!(rule("Write", json!({"file_path": "src/b.rs"}), None).as_deref(), Some("Edit(//work/app/src/b.rs)"));
    assert_eq!(rule("Edit", json!({"file_path": "./b.rs"}), None).as_deref(), Some("Edit(//work/app/b.rs)"));
    assert_eq!(rule("NotebookEdit", json!({"file_path": "/work/app/other"}), None), None, "a notebook is named by notebook_path");
    assert_eq!(rule("Read", json!({"file_path": "/home/u/notes/todo.md"}), None).as_deref(), Some("Read(//home/u/notes/**)"));
    assert_eq!(rule("Grep", json!({"pattern": "x", "path": "/tmp/build/logs"}), None).as_deref(), Some("Read(//tmp/build/logs/**)"));
    assert_eq!(rule("Read", json!({"file_path": "/work/app/a.rs"}), None).as_deref(), Some("Read(//work/app/a.rs)"));
    assert_eq!(rule("Read", json!({"file_path": "x"}), Some("/home/u/data/f.txt")).as_deref(), Some("Read(//home/u/data/**)"));
}

#[cfg(unix)]
#[test]
fn a_write_rule_is_only_for_a_plain_project_file_or_a_grantable_folder() {
    let rule = |tool: &str, path: &str| rule_for(tool, &tool_input_from_json(&json!({"file_path": path})), None, &places());
    for (path, want) in [
        ("/work/app/.claude/settings.local.json", Refusal::SensitiveFile),
        (".claude/settings.json", Refusal::SensitiveFile),
        ("/work/app/.git/hooks/pre-commit", Refusal::SensitiveFile),
        ("/work/app/.envrc", Refusal::SensitiveFile),
        ("/work/app/.env", Refusal::SensitiveFile),
        ("/work/app/config/secrets/key.pem", Refusal::SensitiveFile),
        ("/home/u/notes/.hidden", Refusal::SensitiveFile),
        ("/home/u/.bashrc", Refusal::SensitiveFile),
        ("/home/u/.ssh/authorized_keys", Refusal::FolderTooBroad),
        ("/home/u/notes.txt", Refusal::FolderTooBroad),
        ("/etc/hosts", Refusal::FolderTooBroad),
        ("/usr/local/bin/x", Refusal::FolderTooBroad),
        ("/tmp/x.txt", Refusal::FolderTooBroad),
        ("/work/other/a.rs", Refusal::FolderTooBroad),
        ("/work/app", Refusal::SensitiveFile),
    ] {
        for tool in ["Write", "Edit"] {
            assert_eq!(rule(tool, path), Err(want), "{tool} {path}");
        }
    }
    assert_eq!(rule("Write", "/home/u/notes/todo.md").as_deref(), Ok("Edit(//home/u/notes/todo.md)"));
    assert_eq!(rule("Write", "/tmp/build/out.txt").as_deref(), Ok("Edit(//tmp/build/out.txt)"));
}

#[cfg(windows)]
#[test]
fn on_windows_a_rule_spells_the_path_as_claude_code_compares_it() {
    let places = Places { project: PathBuf::from(r"C:\work\app"), home: Some(PathBuf::from(r"C:\Users\u")), temp: PathBuf::from(r"C:\Temp"), disk: crate::domain::grantable::Disk(std::sync::Arc::new(crate::infrastructure::path_facts::SystemPathFacts)) };
    let rule = |tool: &str, path: &str| rule_for(tool, &tool_input_from_json(&json!({"file_path": path})), None, &places);
    assert_eq!(rule("Write", r"C:\work\app\src\a.rs").as_deref(), Ok("Edit(//c/work/app/src/a.rs)"));
    assert_eq!(rule("Write", r"src\b.rs").as_deref(), Ok("Edit(//c/work/app/src/b.rs)"));
    assert_eq!(rule("Read", r"C:\Users\u\notes\todo.md").as_deref(), Ok("Read(//c/Users/u/notes/**)"));
    assert_eq!(rule("Write", r"C:\Temp\build\out.txt").as_deref(), Ok("Edit(//c/Temp/build/out.txt)"));
    for (path, want) in [
        (r"C:\work\app\.claude\settings.local.json", Refusal::SensitiveFile),
        (r"C:\Users\u\.ssh\config", Refusal::FolderTooBroad),
        (r"C:\Users\u\notes.txt", Refusal::FolderTooBroad),
        (r"C:\Windows\System32\x.dll", Refusal::FolderTooBroad),
        (r"D:\other\a.rs", Refusal::FolderTooBroad),
        ("/tmp/x.txt", Refusal::FolderTooBroad),
    ] {
        assert_eq!(rule("Write", path), Err(want), "{path}");
    }
}

#[cfg(unix)]
#[test]
fn a_symbolic_link_cannot_lead_a_write_rule_out_of_the_project() {
    let dir = tmp("write-link");
    let project = dir.join("app");
    std::fs::create_dir_all(project.join("src")).unwrap();
    std::os::unix::fs::symlink("/etc", project.join("etc")).unwrap();
    std::os::unix::fs::symlink("/etc/hosts", project.join("hosts")).unwrap();
    let places = Places { project: project.clone(), home: Some(PathBuf::from("/home/u")), temp: PathBuf::from("/nonexistent-temp"), disk: crate::domain::grantable::Disk(std::sync::Arc::new(crate::infrastructure::path_facts::SystemPathFacts)) };
    let rule = |path: &Path| rule_for("Write", &tool_input_from_json(&json!({"file_path": path.to_str().unwrap()})), None, &places);
    assert_eq!(rule(&project.join("etc/hosts")), Err(Refusal::FolderTooBroad), "a folder link out");
    assert_eq!(rule(&project.join("hosts")), Err(Refusal::UnsafePath), "a file link");
    assert!(rule(&project.join("src/a.rs")).is_ok());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_path_that_could_match_more_than_it_names_gets_no_rule() {
    let rule = |tool: &str, path: &str| allow_rule(tool, &tool_input_from_json(&json!({"file_path": path})), None, &places());
    for path in ["/work/app/*", "/work/app/**/x", "/work/app/a?.rs", "/work/app/[ab].rs", "/work/../etc/passwd", "/w/a)b", "/w/(a", "/w/{a,b}", "/w/a\nb", ""] {
        for tool in ["Write", "Edit", "Read"] {
            assert_eq!(rule(tool, path), None, "{tool} {path:?}");
        }
    }
}

#[test]
fn web_and_mcp_rules() {
    let web = |u: &str| allow_rule("WebFetch", &tool_input_from_json(&json!({"url": u})), None, &places());
    assert_eq!(web("https://docs.rs/serde/latest?x=1").as_deref(), Some("WebFetch(domain:docs.rs)"));
    assert_eq!(web("http://user@localhost:8080/a").as_deref(), Some("WebFetch(domain:localhost)"));
    assert_eq!(web("https:///").as_deref(), None);
    for odd in ["https://*.evil.com/x", "https://[::1]/x", "https://a b.com", "https://.x.com/", "https://x.com)/"] {
        assert_eq!(web(odd), None, "{odd}");
    }
    assert_eq!(allow_rule("mcp__kael__delegate", &tool_input_from_json(&json!({})), None, &places()).as_deref(), Some("mcp__kael__delegate"));
    assert_eq!(allow_rule("mcp__a(b)", &tool_input_from_json(&json!({})), None, &places()), None);
    assert_eq!(allow_rule("WebSearch", &tool_input_from_json(&json!({"query": "x"})), None, &places()).as_deref(), Some("WebSearch"));
}

#[test]
fn git_failures_do_not_trust_the_local_settings() {
    use LocalSettingsOrigin::*;
    let trusted = |code, stderr: &str, written| local_settings_trusted(local_settings_origin(code, false, stderr), || written);
    assert_eq!((local_settings_origin(Some(0), true, ""), local_settings_origin(Some(0), false, "")), (Tracked, Untracked));
    assert_eq!(local_settings_origin(Some(128), false, "fatal: not a git repository (or any of the parent directories): .git"), NoRepository);
    for suspicious in ["fatal: detected dubious ownership in repository at '/x'", "fatal: index file corrupt", "fatal: unsafe repository ('/x' is owned by someone else)", ""] {
        assert!(!trusted(Some(128), suspicious, true), "{suspicious}");
    }
    assert_eq!(local_settings_origin(Some(128), false, "fatal: detected dubious ownership in repository at '/x'"), Tracked, "also once the person tells git that the folder is safe");
    assert_eq!(local_settings_origin(Some(128), false, "fatal: cannot use bare repository '/x/index.lock' (safe.bareRepository is 'explicit')"), Unsure, "a folder's name in the message says nothing");
    assert!(!trusted(None, "", true), "git killed by a signal says nothing: not the person's own");
    assert!(trusted(Some(128), "fatal: Unable to create '/x/.git/index.lock': File exists.", false));
    assert!(trusted(Some(128), "fatal: cannot change to '/gone': No such file or directory", false));
    assert!(trusted(Some(0), "", false));
    assert!(!local_settings_trusted(local_settings_origin(Some(0), true, ""), || true), "committed: never, even with the same bytes");
}

#[test]
fn outside_a_repository_only_a_file_jev_wrote_is_trusted() {
    let not_git = "fatal: not a git repository (or any of the parent directories): .git";
    assert!(!local_settings_trusted(local_settings_origin(Some(128), false, not_git), || false), "a shipped file in a zip or tarball");
    assert!(local_settings_trusted(local_settings_origin(Some(128), false, not_git), || true));
    assert!(!local_settings_trusted(LocalSettingsOrigin::Tracked, || panic!("not asked for a committed file")));
}

#[cfg(unix)]
#[test]
fn a_rule_from_the_form_is_composed_and_checked() {
    let cmd = |c: &str, any: bool| compose_rule(&RuleRequest::Command { command: c.into(), any_args: any });
    assert_eq!(cmd("  npm   test ", true).as_deref(), Ok("Bash(npm test:*)"));
    assert_eq!(cmd("git log --oneline -5", false).as_deref(), Ok("Bash(git log --oneline -5)"));
    assert!(cmd("", true).is_err());
    assert!(cmd("echo (x)", true).is_err());
    assert_eq!(compose_rule(&RuleRequest::EditsIn("/home/a/src/".into())).as_deref(), Ok("Edit(//home/a/src/**)"));
    assert_eq!(compose_rule(&RuleRequest::ReadsIn("/home/a/notes".into())).as_deref(), Ok("Read(//home/a/notes/**)"));
    assert!(compose_rule(&RuleRequest::EditsIn("src".into())).unwrap_err().contains("absolute"));
    assert!(compose_rule(&RuleRequest::ReadsIn("/a/../b".into())).is_err());
    assert!(compose_rule(&RuleRequest::ReadsIn("/a/*".into())).is_err());
    assert_eq!(compose_rule(&RuleRequest::Typed("WebFetch(domain:docs.rs)".into())).as_deref(), Ok("WebFetch(domain:docs.rs)"));
    assert!(compose_rule(&RuleRequest::Typed("everything".into())).is_err());
}
