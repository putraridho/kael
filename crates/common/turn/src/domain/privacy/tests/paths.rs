use super::*;

#[test]
fn punctuation_does_not_hide_paths() {
    let p = policy("block .env from all\nblock *.pem from all\nblock data? from all");
    for prompt in ["what's in .env?", ".env!", ".env,", ".env;", ".env:", "(.env)", "\".env\"", "'.env'", "`.env`", ".env.", "a.pem:", "@(.env)", ".env:42?"] {
        let verdict = check(&p, prompt);
        assert!(kael_shared::ALL_PROVIDERS.iter().all(|provider| !verdict.permits(*provider)), "{prompt}");
    }
    assert!(!check(&p, "data?").permits(ProviderId::Claude));
    let raw = policy("block data! from all");
    assert!(!check(&raw, "data!").permits(ProviderId::Claude));
    assert!(check(&p, "environment").permits(ProviderId::Claude));
}

#[test]
fn location_suffixes_do_not_hide_paths() {
    let p = policy("block .env from all\nblock *.pem from all\nblock src/*.rs from all");
    for (prompt, path) in [
        (".env:3:1", ".env"),
        ("server.pem:12:5", "server.pem"),
        ("src/a.rs:10-20", "src/a.rs"),
        ("config/.env#L4", "config/.env"),
        ("x.pem#L1-L9", "x.pem"),
        ("@\"config/.env:4:2\",", "config/.env"),
        ("x.pem:1:2:3", "x.pem"),
        ("`config/.env`:12", "config/.env"),
        ("\".env\":3", ".env"),
        ("(`server.pem`:1:2).", "server.pem"),
    ] {
        assert!(mentioned_paths(Path::new(ROOT), prompt, None).contains(&path.to_string()), "{prompt}");
        let verdict = check(&p, prompt);
        assert!(kael_shared::ALL_PROVIDERS.iter().all(|provider| !verdict.permits(*provider)), "{prompt}");
    }
}

#[test]
fn a_rule_on_a_folder_above_the_project_covers_what_is_in_it() {
    let home = Some("/home/u");
    let root = Path::new("/home/u/work/app");
    for rules in ["block ~/work/** from codex", "block /home/u/work/** from codex", "block ~/work from codex", "block ../** from codex"] {
        let p = policy(rules);
        let verdict = p.check(root, "go on", &[], home);
        assert!(!verdict.permits(ProviderId::Codex) && verdict.permits(ProviderId::Claude), "{rules}");
        assert!(verdict.denial(ProviderId::Codex).unwrap().contains("this project is covered by"), "{rules}");
    }
    for (rules, path, is_covered) in [
        ("block ~/work/*/secrets/** from codex", "secrets/a", true),
        ("block ~/work/*/secrets/** from codex", "src/a", false),
        ("block ~/.ssh from codex", "~/.ssh/id_rsa", true),
        ("block ../shared/** from codex", "/home/u/work/shared/a", true),
        ("block /home/u/work/shared/** from codex", "../shared/a", true),
        ("block ~/other/** from codex", "src/a", false),
        ("block live/** from codex", "app/live/a", true),
        ("block secrets/** from codex", ".claude/worktrees/w1/secrets/a", true),
        ("block secrets/** from codex", "docs/secrets/a", false),
    ] {
        let mut files = kael_session::domain::files_seen::FilesSeen::default();
        files.name(path);
        let p = policy(rules);
        assert_eq!(p.check_files(root, [(None, &files)], home).permits(ProviderId::Codex), !is_covered, "{rules} {path}");
        assert_eq!(p.check(root, path, &[], home).permits(ProviderId::Codex), !is_covered, "{rules} {path}");
    }
}

#[test]
fn what_nobody_can_tell_is_said_in_plain_words() {
    let p = policy("block secrets/** from codex");
    for (by, words) in [("cat $F", "read (`cat $F`), and"), ("(an older Kael saved it)", "read (an older Kael saved it), and")] {
        let mut files = kael_session::domain::files_seen::FilesSeen::default();
        files.cannot_tell("**", by);
        let verdict = p.check_files(Path::new(ROOT), [(None, &files)], None);
        assert!(verdict.denial(ProviderId::Codex).unwrap().contains(words), "{by}");
    }
}

#[test]
fn globs_ignore_ascii_case_for_prompts_and_attachments() {
    let p = policy("block secrets/** from all\nblock *.pem from all");
    assert!(!check(&p, "Secrets/db.yml").permits(ProviderId::Claude));
    assert!(!check(&p, "/WORK/APP/Secrets/db.yml").permits(ProviderId::Claude));
    assert!(!check(&p, "deploy/KEY.PEM").permits(ProviderId::Claude));
    assert!(!p.check(Path::new(ROOT), "inspect", &[PathBuf::from("Secrets/db.yml")], None).permits(ProviderId::Claude));
    assert!(glob_matches("SECRETS/**", "secrets/db.yml"));
    assert!(!glob_matches("secrets/**", "secrets-old/db.yml"));
}
