use super::*;
use crate::infrastructure::mcp_list::{read, Listed};
use crate::infrastructure::mcp_new_server::named_in;

fn server(text: &str) -> NewServer {
    named_in(&format!("x {text}")).unwrap().remove(0).1
}

#[test]
fn codex_gets_an_entry_it_can_read() {
    let entry = |text: &str| codex_entry(&server(text)).map(Value::from);
    assert_eq!(entry("npx -y srv"), Ok(json!({"command": "npx", "args": ["-y", "srv"]})));
    assert_eq!(entry(r#"{"command": "npx", "env": {"A": "1", "KEY": "${KEY}"}}"#), Ok(json!({"command": "npx", "env": {"A": "1"}, "env_vars": ["KEY"]})));
    let headers = r#"{"url": "https://x.example/mcp", "headers": {"Authorization": "Bearer ${TOKEN}", "X-Team": "a", "X-Key": "${KEY}"}}"#;
    assert_eq!(entry(headers), Ok(json!({"url": "https://x.example/mcp", "bearer_token_env_var": "TOKEN", "http_headers": {"X-Team": "a"}, "env_http_headers": {"X-Key": "KEY"}})));
    for (text, why) in [
        ("https://x.example/sse", "SSE"),
        (r#"{"command": "npx", "env": {"A": "${B}"}}"#, "another name"),
        (r#"{"command": "npx", "env": {"A": "pre${B}"}}"#, "${…} in A"),
        (r#"{"command": "npx", "args": ["${DIR}/x"]}"#, "${…} in ${DIR}/x"),
        (r#"{"url": "https://x.example/${TEAM}"}"#, "fill in"),
    ] {
        assert!(entry(text).as_ref().is_err_and(|e| e.contains(why)), "{text}: {:?}", entry(text));
    }
    let refused = |provider, place, name: &str| refused(Path::new("/p"), name, Some(&server("npx srv --api-key abc")), provider, place);
    assert!(refused(Provider::Codex, Place::Project, "x").is_some_and(|why| why.contains("shared in git")));
    assert_eq!((refused(Provider::Codex, Place::Everywhere, "x"), refused(Provider::Claude, Place::Project, "x")), (None, None));
    assert!(["kael", "kaelplan", "kael__web"].iter().all(|name| refused(Provider::Claude, Place::Everywhere, name).is_some_and(|why| why.contains("of its own"))));
}

#[test]
fn a_claude_that_reads_a_pipe_is_known_by_its_version() {
    let reads = |text: &str| version(text).is_none_or(|version| version >= READS_A_PIPE);
    assert_eq!(["2.1.327 (Claude Code)", "2.2.0", "3.0.1\n", "dev", "2.1.326 (Claude Code)", "1.9.900"].map(reads), [true, true, true, true, false, false]);
}

#[test]
fn what_a_command_says_never_repeats_a_key() {
    let server = server(r#"{"command": "npx", "env": {"PIN": "471", "DB_CODE": "hunter2", "REF": "${REF}"}}"#);
    assert_eq!(without_values("no: -e PIN=471 -e DB_CODE=hunter2 (hunter2, 471 lines, ${REF})".into(), &server), "no: -e PIN=•••• -e DB_CODE=•••• (••••, 471 lines, ${REF})");
}

const CLAUDE: &str = r#"#!/bin/sh
echo "$*" >> "$0.log"
file="$CLAUDE_CONFIG_DIR/.claude.json"
[ "$1" = "--version" ] && { [ -e "$0.old" ] && echo "2.1.300 (Claude Code)" || echo "2.1.400 (Claude Code)"; exit 0; }
[ -e "$0.liar" ] && exit 0
[ -e "$0.angry" ] && { echo "not allowed: API_KEY=abc" >&2; exit 1; }
case "$2 $5$6" in
  "add-json --scopeuser") printf '{"mcpServers": {"%s": %s}}' "$3" "$(sed '')" > "$file" ;;
  "add-json --scopelocal"|add-json*local) printf '{"projects": {"%s": {"mcpServers": {"%s": %s}}}}' "$PWD" "$3" "$(sed '')" > "$file" ;;
  add\ *) printf '{"mcpServers": {"%s": {"command": "x"}}}' "$5" > "$file" ;;
  remove*) echo '{}' > "$file"; [ -e "$0.late" ] && exit 1 ;;
esac
"#;

/// Runs its own copy, whose settings are in a folder of the test.
#[test]
fn a_server_is_added_and_removed_in_the_settings_of_claude_and_codex() {
    let home = std::fs::canonicalize(std::env::temp_dir()).unwrap().join(format!("kael-mcp-change-{}", std::process::id()));
    std::fs::create_dir_all(home.join("project/.git")).unwrap();
    std::fs::write(home.join("claude"), CLAUDE).unwrap();
    assert!(Command::new("chmod").arg("+x").arg(home.join("claude")).status().unwrap().success());
    let ran = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "infrastructure::mcp_change::tests::changes_the_settings_in_its_home", "--ignored", "--nocapture"])
        .env("KAEL_TEST_HOME", &home)
        .env("HOME", &home)
        .env("CLAUDE_CONFIG_DIR", &home)
        .env("CODEX_HOME", home.join("codex"))
        .env("KAEL_CONFIG_DIR", home.join("kael"))
        .env("CLAUDE_BIN", home.join("claude"))
        .output()
        .unwrap();
    let _ = std::fs::remove_dir_all(&home);
    assert!(ran.status.success(), "{}{}", String::from_utf8_lossy(&ran.stdout), String::from_utf8_lossy(&ran.stderr));
}

#[test]
#[ignore = "run by a_server_is_added_and_removed_in_the_settings_of_claude_and_codex"]
fn changes_the_settings_in_its_home() {
    let home = PathBuf::from(std::env::var("KAEL_TEST_HOME").unwrap());
    let dir = home.join("project");
    let text = |file: &str| std::fs::read_to_string(home.join(file)).unwrap_or_default();
    let list = || read(&dir, Some(&home), &mcp_project_servers::read(&dir, &[]), false).servers;
    let of = |list: &[Listed], place| -> Listed { list.iter().find(|s| s.name == "x" && s.place == place).cloned().unwrap_or_else(|| panic!("{list:?}")) };
    let take_out = |place| {
        let listed = of(&list(), place);
        for held in &listed.held {
            assert!(listed.can_remove(held, &dir), "{held:?}");
            remove(&dir, "x", held, place, &Stop::default()).unwrap();
        }
        assert!(!list().iter().any(|s| s.name == "x"), "{:?}", list());
    };
    let add = |name: &str, server: &NewServer, provider, place| add(&dir, name, server, provider, place, &Stop::default()).map_err(|failure| failure.why);
    let keyed = server(r#"{"command": "npx", "env": {"API_KEY": "abc"}}"#);
    let plain = server("npx srv");

    for provider in [Provider::Claude, Provider::Codex] {
        add("x", &keyed, provider, Place::Everywhere).unwrap();
        assert!(add("x", &keyed, provider, Place::Everywhere).unwrap_err().contains("already in"));
    }
    assert!(!text("claude.log").contains("abc"), "a key is on no command line: {}", text("claude.log"));
    assert!(text(".claude.json").contains("abc") && text("codex/config.toml").contains("API_KEY = \"abc\""));
    assert_eq!(of(&list(), Place::Everywhere).held.len(), 2);
    take_out(Place::Everywhere);

    assert_eq!(add("x", &plain, Provider::Claude, Place::Project), Ok(dir.join(".mcp.json")));
    assert_eq!(add("x", &plain, Provider::Codex, Place::Project), Ok(dir.join(".codex/config.toml")));
    assert!(of(&list(), Place::Project).held.iter().all(|held| held.health == crate::infrastructure::mcp_server::McpHealth::Checking), "adding it was the yes: {:?}", list());
    let yes = || text("kael/mcp-approved-servers");
    assert_eq!(yes().lines().count(), 2, "{}", yes());
    take_out(Place::Project);
    assert_eq!(yes(), "", "one that comes back is asked about");
    assert!(!text("project/.claude/settings.local.json").contains("\"x\""), "by Claude Code too");
    let stopped = super::add(&dir, "x", &plain, Provider::Codex, Place::Everywhere, &Stop::new(true.into())).unwrap_err();
    assert!(stopped.why.contains("you stopped it") && !text("codex/config.toml").contains("mcp_servers.x"));
    std::fs::write(dir.join(".mcp.json"), r#"{"mcpServers": {"//": "ours"}}"#).unwrap();
    let why = add("x", &plain, Provider::Claude, Place::Project).unwrap_err();
    assert!(why.contains("goes without") && !std::fs::read_to_string(dir.join(".mcp.json")).unwrap().contains("npx"), "nothing Claude can't see is said to be added: {why}");
    let theirs = r#"{"mcpServers":{"a":{"command":"b"}}}"#;
    std::fs::write(dir.join(".mcp.json"), theirs).unwrap();
    let approvals = dir.join(".claude/settings.local.json");
    let before = std::fs::read_to_string(&approvals).unwrap();
    std::fs::write(&approvals, "{ // mine\n}").unwrap();
    assert!(add("x", &plain, Provider::Claude, Place::Project).unwrap_err().contains("not valid JSON"));
    assert_eq!(std::fs::read_to_string(dir.join(".mcp.json")).unwrap(), theirs, "nothing is changed when it can't be approved");
    std::fs::write(&approvals, before).unwrap();
    std::fs::remove_file(dir.join(".mcp.json")).unwrap();
    assert_eq!((repository_of(&dir.join(".codex/config.toml")), repository_of(&home.join("codex/config.toml")).is_none_or(|root| !root.starts_with(&home))), (Some(dir.clone()), true));

    assert!(add("x", &keyed, Provider::Codex, Place::Project).is_err());
    add("x", &keyed, Provider::Claude, Place::Project).unwrap();
    assert!(!dir.join(".mcp.json").exists() || !std::fs::read_to_string(dir.join(".mcp.json")).unwrap().contains("abc"));
    assert_eq!(of(&list(), Place::Project).held[0].file, Some(home.join(".claude.json")));
    std::fs::write(home.join("claude.late"), "").unwrap();
    take_out(Place::Project);
    std::fs::remove_file(home.join("claude.late")).unwrap();

    let below = dir.join("below");
    std::fs::create_dir(&below).unwrap();
    let old = serde_json::json!({"projects": {below.to_str().unwrap(): {"mcpServers": {"x": {"command": "x"}}}}}).to_string();
    std::fs::write(home.join(".claude.json"), &old).unwrap();
    let list = read(&below, Some(&home), &mcp_project_servers::read(&below, &[]), false).servers;
    std::fs::write(home.join("claude.liar"), "").unwrap();
    assert!(remove(&below, "x", &of(&list, Place::Project).held[0], Place::Project, &Stop::default()).is_err(), "it is still in the file");
    std::fs::remove_file(home.join("claude.liar")).unwrap();
    std::fs::write(home.join(".claude.json"), "{}").unwrap();

    #[cfg(unix)]
    {
        std::fs::remove_dir_all(dir.join(".codex")).unwrap();
        std::fs::create_dir(home.join("elsewhere")).unwrap();
        std::os::unix::fs::symlink(home.join("elsewhere"), dir.join(".codex")).unwrap();
        assert!(add("x", &plain, Provider::Codex, Place::Project).unwrap_err().contains("leads out of the project"));
        std::fs::remove_file(dir.join(".codex")).unwrap();
        std::fs::remove_dir_all(dir.join(".claude")).unwrap();
        std::os::unix::fs::symlink(home.join("elsewhere"), dir.join(".claude")).unwrap();
        assert!(add("x", &plain, Provider::Claude, Place::Project).unwrap_err().contains("leads out of the project"));
        assert_eq!(std::fs::read_dir(home.join("elsewhere")).unwrap().count(), 0);
        std::fs::remove_file(dir.join(".claude")).unwrap();
    }

    std::fs::write(home.join("claude.angry"), "").unwrap();
    let why = add("x", &keyed, Provider::Claude, Place::Everywhere).unwrap_err();
    assert!(why.contains("not allowed: API_KEY=••••") && !text("claude.log").contains("abc"), "a refusal is no reason to put the key in the arguments: {why}");
    std::fs::remove_file(home.join("claude.angry")).unwrap();
    std::fs::write(home.join("claude.old"), "").unwrap();
    add("x", &keyed, Provider::Claude, Place::Everywhere).expect("an older Claude Code gets it in its arguments");
    assert!(text("claude.log").contains("API_KEY=abc"));
    take_out(Place::Everywhere);
    std::fs::write(home.join("claude.liar"), "").unwrap();
    assert!(add("x", &keyed, Provider::Claude, Place::Everywhere).unwrap_err().contains("it is not in"));
    let approvals = home.join("kael/mcp-approved-servers");
    let _ = std::fs::remove_file(&approvals);
    std::fs::create_dir_all(&approvals).unwrap();
    let half = super::add(&dir, "x", &plain, Provider::Codex, Place::Project, &Stop::default()).unwrap_err();
    assert!(half.changed && half.why.contains("waits for your yes"), "{half:?}");
    std::fs::write(home.join("codex/config.toml"), "broken = ").unwrap();
    assert!(add("x", &plain, Provider::Codex, Place::Everywhere).unwrap_err().contains("not valid TOML"));
    assert!(add("bad name", &plain, Provider::Codex, Place::Everywhere).is_err() && add("x", &plain, Provider::Grok, Place::Everywhere).is_err());
}
