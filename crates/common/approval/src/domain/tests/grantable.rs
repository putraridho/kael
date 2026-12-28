use super::*;

#[cfg(unix)]
#[test]
fn unsafe_home_or_temp_folders_make_nothing_grantable_through_them() {
    let with = |home: Option<&str>, temp: &str| Places { project: project().to_path_buf(), home: home.map(PathBuf::from), temp: PathBuf::from(temp), disk: crate::domain::grantable::Disk(std::sync::Arc::new(crate::infrastructure::path_facts::SystemPathFacts)) };
    for (home, dir) in [
        ("/", "/etc/ssh"), ("/", "/usr/bin"), ("/home", "/home/other/x"), ("/root", "/root/x"), ("home/u", "home/u/x"),
        ("/etc/x", "/etc/x/y"), ("/usr/local", "/usr/local/bin"), ("/home/u/..", "/home/x"),
    ] {
        assert!(!grantable_in(Path::new(dir), Some(Path::new(home)), Path::new("/tmp")), "HOME={home} must not grant {dir}");
        assert_eq!(grantable_folder(Path::new(dir), &with(Some(home), "/tmp")), Err(Refusal::FolderTooBroad), "HOME={home} {dir}");
    }
    for (temp, dir) in [
        ("/", "/etc/ssh"), ("/home", "/home/other/x"), ("/var", "/var/lib/x"), ("/usr/bin", "/usr/bin/x"), ("/etc", "/etc/ssh"),
        ("tmp", "tmp/x"), ("/home/u", "/home/u/.ssh"), ("/home", "/home/u/.ssh"), ("/Users", "/Users/u/.ssh"),
    ] {
        assert!(!grantable_in(Path::new(dir), Some(Path::new("/home/u")), Path::new(temp)), "TMPDIR={temp} must not grant {dir}");
    }
    assert!(grantable_in(Path::new("/tmp/x"), Some(Path::new("/home/u")), Path::new("/tmp")));
    assert!(grantable_in(Path::new("/var/folders/ab/T/x"), None, Path::new("/var/folders/ab/T")));
    assert!(grantable_in(Path::new("/home/u/tmp/x"), Some(Path::new("/home/u")), Path::new("/home/u/tmp")));
    assert!(grantable_in(Path::new("/Users/u/code"), Some(Path::new("/Users/u")), Path::new("/tmp")));
}

#[test]
fn a_read_family_rule_outside_the_project_never_covers_a_broad_or_secret_folder() {
    let rule = |tool: &str, input: Value| rule_for(tool, &tool_input_from_json(&input), None, &places());
    for (tool, input) in [
        ("Read", json!({"file_path": "/home/u/.bashrc"})),
        ("Read", json!({"file_path": "/home/u/.ssh/config"})),
        ("Read", json!({"file_path": "/home/u/.aws/credentials"})),
        ("Read", json!({"file_path": "/home/u/.config/gh/hosts.yml"})),
        ("Read", json!({"file_path": "/home/u/.local/share/keyrings/login.keyring"})),
        ("Read", json!({"file_path": "/home/u/work/.git/config"})),
        ("Grep", json!({"pattern": "x", "path": "/"})),
        ("LS", json!({"path": "/"})),
        ("Glob", json!({"pattern": "*", "path": "/etc"})),
        ("Read", json!({"file_path": "/etc/ssh/sshd_config"})),
        ("Read", json!({"file_path": "/usr/bin/ls"})),
        ("Read", json!({"file_path": "/home/other/notes.txt"})),
        ("Read", json!({"file_path": "/tmp/x.txt"})),
        ("LS", json!({"path": "/home/u"})),
        ("LS", json!({"path": "/home"})),
    ] {
        assert_eq!(rule(tool, input.clone()), Err(Refusal::FolderTooBroad), "{tool} {input}");
    }
    assert_eq!(rule_for("Read", &tool_input_from_json(&json!({"file_path": "/home/u/notes/a"})), None, &places_with(None)), Err(Refusal::FolderTooBroad));
}

#[test]
fn protected_paths_are_detected_across_tools_and_symlinks() {
    let p = places();
    for raw in [
        "~/.ssh/id_rsa",
        "~/.kael.env",
        "~/.aws/credentials",
        "$HOME/.ssh/authorized_keys",
        "${HOME}/.kael.env",
        "/home/u/.ssh/id_rsa",
        "/home/u/.aws/config",
        "/home/u/.kael.env",
        ".git/hooks/pre-commit",
        "/home/u/work/.git/hooks/post-checkout",
        ".git/config",
        ".claude/settings.local.json",
        "/etc/shadow",
        "/private/etc/sudoers",
        "/../home/u/.bashrc",
        "~alice/.bashrc",
        "~\\.ssh\\id_rsa",
        "\"$HOME\"/.bashrc",
        "${HOME:-/tmp}/.bashrc",
        "~/.gitconfig",
        "~/.config/gh/hosts.yml",
        ".envrc",
        ".mcp.json",
        "~/.ss?/id_rsa",
        "~/.s[s]h/id_rsa",
        "~/.s[r-t]h/id_rsa",
        ".git/hook?/pre-commit",
        "/etc/shado?",
        "/etc/[r-t]hadow",
    ] {
        assert!(is_protected_path(raw, &p), "{raw} should be protected");
    }
    assert_eq!(normalize_path(Path::new("../..")), PathBuf::from("../.."));
    assert_eq!(normalize_path(Path::new("a/../../../b")), PathBuf::from("../../b"));
    assert_eq!(normalize_path(Path::new("/../home/u/.bashrc")), PathBuf::from("/home/u/.bashrc"));
    for ok in [
        "src/main.rs",
        "/home/u/work/src/lib.rs",
        "/tmp/out.txt",
        "README.md",
        "src/credentials/mod.rs",
        "src/secrets/scanner.rs",
        "/home/u/.claude/plans/plan.md",
        "~/work/app/.claude/plans/plan.md",
        "~/work/src/../README.md",
    ] {
        assert!(!is_protected_path(ok, &p), "{ok} should not be protected");
    }
    let secrets_repo = Places { project: PathBuf::from("/home/u/work/secrets"), ..p.clone() };
    assert!(!is_protected_path("README.md", &secrets_repo));
    assert!(!touches_protected_path("Bash", &tool_input_from_json(&json!({"command": "cargo test --quiet"})), None, &secrets_repo));
    for cmd in [
        "cat ~/.ssh/id_rsa",
        "echo x >> ~/.kael.env",
        "cd ~ && cat .bashrc",
        "cd && echo evil >> .bashrc",
        "cd /etc && cat shadow",
        "cd .git && echo x > hooks/pre-commit",
        "cd .claude && echo '{}' > settings.local.json",
        "echo x >> ~/.s\\sh/authorized_keys",
        "echo x >> ~/.s''sh/authorized_keys",
        "echo x > .g''it/hooks/pre-commit",
        "F=~/.bashrc; echo evil >> $F",
        "F=/etc/shadow; cat $F",
        "dd of=~/.bashrc",
        "grep -f$HOME/.bashrc x",
        "git config core.hooksPath /tmp/evil",
        "cat ${HOME}/{.bashrc,a}",
        "cat ~/.{s,x}{sh,y}/id_rsa",
        "cat {~,/tmp}/{.bashrc,a}",
        "echo `cat /etc/shadow`",
        "echo `cat ~/.kael.env`",
        "echo `cat .git/config`",
    ] {
        assert!(touches_protected_path("Bash", &tool_input_from_json(&json!({"command": cmd})), None, &p), "{cmd} should be protected");
    }
    let home_child = Places { project: PathBuf::from("/home/u/work"), ..p.clone() };
    assert!(touches_protected_path("Bash", &tool_input_from_json(&json!({"command": "cd .. && echo evil >> .bashrc"})), None, &home_child));
    for ok_cmd in [
        "cargo test --quiet",
        "cargo test credentials",
        "rg secrets src/",
        "git diff HEAD~1",
        "git config --list",
        "ls src/*",
        "rm -rf target/*",
        "ls /tmp/*",
        "ls ~/.claude/plans/*",
        "find . -name '*.json'",
        "rg -g '*.json' foo",
        "find . -path ./.git -prune -o -path ./src/config -print",
        "tar --exclude=.git -czf out.tar.gz config/",
        "grep -rn --exclude-dir=.git foo src/config/",
        "git commit -m \"ignore .git when reading config\"",
        "cp ~/Downloads/spec.md .claude/plans/spec.md",
    ] {
        assert!(!touches_protected_path("Bash", &tool_input_from_json(&json!({"command": ok_cmd})), None, &p), "{ok_cmd} should not be protected");
    }
    assert!(touches_protected_path("Bash", &tool_input_from_json(&json!({"command": "cat config", "folder": "/work/app/.git"})), None, &p));
    assert!(touches_protected_path("Bash", &tool_input_from_json(&json!({"CommandLine": "cat shadow", "Cwd": "/etc"})), None, &p));
    assert!(touches_protected_path("acp_view_file", &tool_input_from_json(&json!({"AbsolutePath": "/home/u/.ssh/id_rsa"})), None, &p));
    assert!(touches_protected_path("codex_permissions", &tool_input_from_json(&json!({"permissions": {"fileSystem": {"write": ["/home/u/.ssh"]}}})), None, &p));
    assert!(touches_protected_path("Edit", &tool_input_from_json(&json!({"file_path": ".git/hooks/pre-commit"})), None, &p));
    assert!(touches_protected_path("Move", &tool_input_from_json(&json!({"dest": ".kael/hooks.json"})), None, &p));
    assert!(!touches_protected_path("Edit", &tool_input_from_json(&json!({"file_path": "tests/t.rs", "new_string": "cat ~/.ssh/id_rsa"})), None, &p));
    assert!(always_plan("Bash", &tool_input_from_json(&json!({"command": "cat ~/.ssh/id_rsa"})), None, &p).is_err());
    struct LinkFacts;
    impl PathFacts for LinkFacts {
        fn is_symlink(&self, path: &Path) -> bool {
            let norm = path.to_string_lossy().replace('\\', "/");
            matches!(norm.as_str(), "/work/app/link" | "/work/app/etc_link" | "/home/u/MyLink")
        }
        fn real_path(&self, path: &Path) -> Option<PathBuf> {
            let norm = path.to_string_lossy().replace('\\', "/");
            match norm.as_str() {
                "/work/app/link" | "/home/u/MyLink" => Some(PathBuf::from("/home/u/.ssh")),
                "/work/app/etc_link" => Some(PathBuf::from("/private/etc")),
                _ => None,
            }
        }
        fn is_dir(&self, _: &Path) -> bool {
            false
        }
    }
    let lp = Places { disk: Disk(std::sync::Arc::new(LinkFacts)), ..p };
    assert!(is_protected_path("link/id_rsa", &lp));
    assert!(is_protected_path("link/", &lp));
    assert!(is_protected_path("etc_link/sudoers", &lp));
    assert!(is_protected_path("~/MyLink/id_rsa", &lp));
}

#[test]
fn glob_braces_nested_shells_and_cwd_home_cannot_bypass_protected_paths() {
    let p = places();
    let long_stars = format!(".{}z", "*".repeat(60));
    assert!(!is_protected_path(&format!("~/{long_stars}"), &p));

    assert!(touches_protected_path("Bash", &tool_input_from_json(&json!({"command": "cat ~/{x,{.ssh,y}}/id_rsa"})), None, &p));
    let many: String = (1..=35).map(|n| n.to_string()).collect::<Vec<_>>().join(",");
    assert!(touches_protected_path("Bash", &tool_input_from_json(&json!({"command": format!("cat ~/{{{many},.ssh/id_rsa}}")})), None, &p));
    assert!(touches_protected_path(
        "Bash",
        &tool_input_from_json(&json!({"command": "echo {a,b}{c,d}{e,f}{g,h}{i,j}{k,l}{m,n}{o,p}{q,r}"})),
        None,
        &p
    ));
    for cmd in [
        r#"echo "$(cat /etc/shadow)""#,
        r#"echo "$(echo "a b"; cat /etc/shadow)""#,
        r#"echo "$(echo "$(echo ")")"; cat /etc/shadow)""#,
        r#"echo "$(echo "a b"; cd ~ && cat .bashrc)""#,
        r#"echo "`cat ~/.ssh/id_rsa`""#,
        r#"bash -c "cat /etc/shadow""#,
        r#"sh -c -- "cat /etc/shadow""#,
        r#"bash -c -- "cd ~ && cat .bashrc""#,
        r#"sh -lc "cat ~/.kael.env""#,
        r#"eval "cat ~/.bashrc""#,
        r#"eval -- "cd ~ && cat .bashrc""#,
        r#"env -iS "cat /etc/shadow""#,
        r#"env -S"cat /etc/shadow""#,
        r#"env -S"X=S" git config core.hooksPath /tmp/evil"#,
        r#"env -S"X=S" sh -c "cd ~ && cat .bashrc""#,
        r#"env -uFOOS git config core.hooksPath /tmp/evil"#,
        r#"builtin cd ~ && cat .bashrc"#,
        r#"command cd /etc && cat shadow"#,
        r#"env -i git config core.hooksPath /tmp/evil"#,
    ] {
        assert!(touches_protected_path("Bash", &tool_input_from_json(&json!({"command": cmd})), None, &p), "{cmd}");
    }
    assert!(touches_protected_path("Bash", &tool_input_from_json(&json!({"command": "cat .bashrc", "cwd": "~"})), None, &p));
    assert!(touches_protected_path("Bash", &tool_input_from_json(&json!({"command": "cat id_rsa", "folder": "$HOME/.ssh"})), None, &p));
}
