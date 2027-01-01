use super::*;

fn seen(add: impl FnOnce(&mut FilesSeen)) -> FilesSeen {
    let mut files = FilesSeen::default();
    add(&mut files);
    files
}

#[test]
fn a_written_text_names_only_what_looks_like_a_path() {
    let files = seen(|files| files.content(".env\ntarget/\nsecrets/\nimport secrets\nopen(\"ops/key.yml\") load('.env')\ncat ops/live/x"));
    let named: Vec<&str> = files.named().collect();
    assert!(named.contains(&"ops/live/x") && named.contains(&"ops/key.yml"), "{named:?}");
    assert!([".env", "secrets", "secrets/", "target/"].iter().all(|name| !named.contains(name)), "{named:?}");
}

#[test]
fn a_path_is_also_named_from_the_folder_it_was_used_in() {
    let files = seen(|files| files.path("live/a key.yml", &["ops".into()]));
    assert_eq!(files.named().collect::<Vec<_>>(), ["live/a key.yml", "ops/live/a key.yml"]);
    let files = seen(|files| files.path("/etc/x", &["ops".into()]));
    assert_eq!(files.named().collect::<Vec<_>>(), ["/etc/x"]);
}

#[test]
fn a_turn_with_too_many_files_can_have_read_any() {
    let mut files = seen(|files| (0..=MOST).for_each(|n| files.name(&format!("f{n}"))));
    files.keep_the_most();
    assert_eq!(files.named().count(), MOST);
    assert_eq!(files.untold().map(|(path, _)| path).collect::<Vec<_>>(), [ANY_PATH]);
}

#[test]
fn a_link_is_named_by_what_it_leads_to_too() {
    let mut files = seen(|files| files.path("notes.yml", &[]));
    files.follow_links(|path| (path == "notes.yml").then(|| "secrets/prod.yml".into()));
    assert_eq!(files.named().collect::<Vec<_>>(), ["notes.yml", "secrets/prod.yml"]);
}

/// Every text that is kept of `files`.
fn kept(files: &FilesSeen) -> String {
    files.named().chain(files.untold().flat_map(|(path, by)| [path, by])).collect::<Vec<_>>().join("\n")
}

#[test]
fn a_secret_in_a_command_is_kept_nowhere() {
    let bearer = concat!("made", "UpTokenValue12345");
    let password = concat!("hunter2", "hunter2");
    for command in [
        format!("curl -H \"Authorization: Bearer {bearer}\" https://example.com/x/y"),
        format!("ls\ncurl -H 'Authorization: Bearer {bearer}' https://example.com"),
        format!("DB_PASSWORD={password} cat $FILE"),
        format!("ls\nexport DB_PASSWORD='{password}'\ncat $FILE"),
        format!("mysql --password {password} -e 'select 1'"),
        format!("ls\ncurl -u me:{password} https://example.com"),
        format!("python3 - <<'E'\nrun(\"cat x\", password=\"{password}\")\nE"),
    ] {
        let mut files = seen(|files| _ = files.command(&command, &["ops".into()]));
        files.text(&command);
        files.content(&command);
        files.path(&command, &[]);
        assert!(!kept(&files).contains(bearer) && !kept(&files).contains(password), "{command}: {}", kept(&files));
    }
    let key = ["-----BEGIN ", "PRIVATE KEY-----\nMIIEvQIBADANBgkq/hkiG9w0B\nAQEFAASCBKcwggSj\n-----END ", "PRIVATE KEY-----"].concat();
    assert!(!kept(&seen(|files| files.text(&key))).contains("AQEFAASC"));
    let named = seen(|files| files.value("api_key", password));
    assert!(!kept(&named).contains(password), "{}", kept(&named));
}

#[test]
fn a_path_under_a_secret_name_is_still_a_path() {
    let files = seen(|files| _ = files.command("export TOKEN_FILE=secrets/prod.yml PASSWORD=$(cat secrets/db.txt)", &[]));
    assert!(files.named().any(|path| path == "secrets/prod.yml") && files.named().any(|path| path == "secrets/db.txt"), "{files:?}");
}

#[test]
fn a_list_from_before_secrets_were_blanked_is_exported_without_what_may_be_one() {
    let old = || seen(|files| ["secrets/prod.yml", "a.rs", "madeUpTokenValue12345", "swordfish", "x=ab/c1"].iter().for_each(|name| files.name(name)));
    let mut files = old().as_kept(Kept::WithSecrets);
    files.cannot_tell("ops/*", &["curl", "swordfish"].join(" --password "));
    files.leave_out_what_may_be_secret();
    assert_eq!(files.named().collect::<Vec<_>>(), ["a.rs", "secrets/prod.yml"]);
    assert!(files.untold().any(|(path, _)| path == ANY_PATH) && !kept(&files).contains("swordfish"));
    let mut files = old().as_kept(Kept::Whole);
    files.name("Makefile");
    files.leave_out_what_may_be_secret();
    assert_eq!(files.named().collect::<Vec<_>>(), ["Makefile", "a.rs", "secrets/prod.yml"]);
}

#[test]
fn a_password_in_the_way_each_program_takes_it_is_in_no_exported_list() {
    let word = concat!("made", "Up", "Word9");
    for command in [
        format!("docker login -u me -p {word}"),
        format!("sshpass -p {word} ssh web ls"),
        format!("redis-cli -a {word} ping"),
        format!("http -a admin:{word} example.com"),
        format!("curl --user=me:{word} https://example.com"),
        format!("curl -ume:{word} https://example.com"),
        format!("zip -P {word} a.zip a.txt"),
        format!("mysql -p{word} -h $H"),
        format!("mysql --password={word}$X db"),
        format!("PGPASSWORD={word}$S psql < $F"),
        format!("psql postgres://u:{word}@db/$DB"),
        format!("mycli {word} $F"),
        format!("psql -h db.local -c \"ALTER USER app WITH PASSWORD '{word}'; select 1 from a.b\""),
        format!("mysql -e \"CREATE USER 'a'@'%' IDENTIFIED BY '{word}'; GRANT ALL ON app.* TO 'a'\""),
        format!("python3 -c \"import psycopg2; psycopg2.connect('db', 'me', '{word}')\""),
        format!("curl -X POST https://a.b/login -d 'user=me&pw={word}&next=/home'"),
        format!("git clone https://{word}@git.example.com/a/b.git"),
        format!("ssh me@h.local \"echo {word} | sudo -S systemctl restart app.service\""),
        format!("pass={word} ./run a/b"),
        format!("curl -H 'X-Auth: {word}' https://a.b/c"),
        format!("python3 - <<'E'\nlogin('me', '{word}', 'https://a.b/c')\nE"),
        format!("printf '%s\\n' '{word}, a/b.txt' > x.env"),
        format!("./deploy.sh prod {word}:a/b"),
    ] {
        let mut files = seen(|files| _ = files.command(&format!("cd /tmp\n{command}"), &[]));
        files.leave_out_what_may_be_secret();
        assert!(!kept(&files).contains(word), "{command}: {files:?}");
    }
    let mut files = seen(|files| _ = files.command("cat notes/a.txt src/b.rs && sed -n 's/a.b/c/p' ~/x/y.md && curl https://a.b/c", &[]));
    files.leave_out_what_may_be_secret();
    assert!(["notes/a.txt", "src/b.rs", "~/x/y.md"].iter().all(|path| files.named().any(|name| name == *path)) && files.untold().count() == 0, "{files:?}");
    let mut old = seen(|files| files.cannot_tell(&format!("postgres://u:{word}@db/**"), "psql")).as_kept(Kept::WithSecrets);
    old.leave_out_what_may_be_secret();
    assert!(!kept(&old).contains(word) && old.untold().any(|(path, _)| path == ANY_PATH), "{old:?}");
}
