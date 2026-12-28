use super::*;
use crate::infrastructure::mcp_list::{read, Listed};
use crate::infrastructure::mcp_new_server::named_in;

fn server(text: &str) -> NewServer {
    named_in(&format!("x {text}")).unwrap().remove(0).1
}

#[test]
fn a_place_that_can_t_have_a_server_says_why() {
    let refused = |provider, place, name: &str| refused(Path::new("/p"), name, Some(&server("npx srv --api-key abc")), provider, place);
    assert!(refused(Provider::Codex, Place::Project, "x").is_some_and(|why| why.contains("shared in git")));
    assert_eq!((refused(Provider::Codex, Place::Everywhere, "x"), refused(Provider::Claude, Place::Project, "x")), (None, None));
    assert_eq!(refused(Provider::Grok, Place::Everywhere, ""), None, "no name yet");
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

#[cfg(unix)]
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

/// Runs `test` in a process of its own, whose settings are in a folder of the test.
#[cfg(unix)]
fn in_a_home(test: &str, grok_home: Option<&str>) {
    let home = std::fs::canonicalize(std::env::temp_dir()).unwrap().join(format!("kael-{test}-{}", std::process::id()));
    std::fs::create_dir_all(home.join("project/.git")).unwrap();
    std::fs::write(home.join("claude"), CLAUDE).unwrap();
    assert!(Command::new("chmod").arg("+x").arg(home.join("claude")).status().unwrap().success());
    let mut own = Command::new(std::env::current_exe().unwrap());
    match grok_home {
        Some(folder) => own.env("GROK_HOME", home.join(folder)),
        None => own.env_remove("GROK_HOME"),
    };
    let ran = own
        .args(["--exact", &format!("infrastructure::mcp_change::tests::{test}"), "--ignored", "--nocapture"])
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

#[cfg(unix)]
#[test]
fn a_server_is_added_and_removed_in_the_settings_of_every_provider() {
    in_a_home("changes_the_settings_in_its_home", None);
}

#[cfg(unix)]
#[test]
fn grok_keeps_its_settings_where_its_variable_says() {
    in_a_home("changes_groks_settings_elsewhere", Some("g"));
}

#[cfg(unix)]
#[test]
#[ignore = "run by grok_keeps_its_settings_where_its_variable_says"]
fn changes_groks_settings_elsewhere() {
    let home = PathBuf::from(std::env::var("KAEL_TEST_HOME").unwrap());
    let (dir, own) = (home.join("project"), home.join("g/config.toml"));
    let plain = server("npx srv");
    let add = |dir: &Path, provider, place| super::add(dir, "x", &plain, provider, place, &Stop::default()).map_err(|failure| failure.why);
    let list = |dir: &Path| read(dir, Some(&home), &mcp_project_servers::read(dir, &[]), false).servers;
    let mode = |file: &Path| std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(file).unwrap().permissions()) & 0o077;

    assert_eq!(add(&dir, Provider::Grok, Place::Everywhere), Ok(own.clone()));
    add(&dir, Provider::Antigravity, Place::Everywhere).unwrap();
    assert_eq!((mode(&own), mode(&home.join(".gemini/config/mcp_config.json"))), (0, 0), "only the person reads them");

    std::fs::write(&own, "disabled_mcp_servers = [\"x\"]\n").unwrap();
    add(&dir, Provider::Grok, Place::Project).unwrap();
    assert_eq!(std::fs::read_to_string(&own).unwrap(), "disabled_mcp_servers = []\n", "one that was off is on again");
    std::fs::remove_dir_all(dir.join(".grok")).unwrap();
    for (theirs, why) in [("a = ", "is not valid TOML"), ("disabled_mcp_servers = [\"x\"] # mine\n", "by hand")] {
        std::fs::write(&own, theirs).unwrap();
        assert!(add(&dir, Provider::Grok, Place::Project).unwrap_err().starts_with("~/g/config.toml: ") && add(&dir, Provider::Grok, Place::Project).unwrap_err().contains(why), "{:?}", add(&dir, Provider::Grok, Place::Project));
        assert!(!dir.join(".grok/config.toml").exists(), "nothing is written when it would stay off");
    }
    std::fs::remove_file(&own).unwrap();

    assert_eq!(add(&home, Provider::Grok, Place::Project), Ok(home.join(".grok/config.toml")), "in the home folder it is the project's here");
    assert!(list(&home).iter().any(|s| s.name == "x" && s.place == Place::Project && s.by(Provider::Grok).is_some()), "{:?}", list(&home));
    std::fs::create_dir(home.join(".git")).unwrap();
    std::fs::create_dir_all(home.join("plain")).unwrap();
    assert!(!list(&home.join("plain")).iter().any(|s| s.by(Provider::Grok).is_some()), "a home folder is no repository to Grok");

    std::os::unix::fs::symlink(&home, home.join("link")).unwrap();
    std::fs::create_dir_all(dir.join(".codex")).unwrap();
    assert!(files::same_file(&home.join("link/project/.codex/config.toml"), &dir.join(".codex/config.toml")) && files::same_file(&home.join("link/none/a"), &home.join("none/a")), "though the file is not there yet");
    for provider in [Provider::Grok, Provider::Antigravity] {
        let folder = dir.join(Path::new(provider.project_file()).parent().unwrap());
        let _ = std::fs::remove_dir_all(&folder);
        std::os::unix::fs::symlink(&home, folder).unwrap();
        assert!(add(&dir, provider, Place::Project).unwrap_err().contains("leads out of the project"));
    }
}

#[cfg(unix)]
#[test]
fn a_server_is_changed_where_it_is_and_keeps_its_other_settings() {
    in_a_home("changes_a_server_in_its_home", None);
}

#[test]
#[ignore = "run by a_server_is_changed_where_it_is_and_keeps_its_other_settings"]
fn changes_a_server_in_its_home() {
    let home = PathBuf::from(std::env::var("KAEL_TEST_HOME").unwrap());
    let dir = home.join("project");
    let write = |file: &str, text: &str| {
        std::fs::create_dir_all(home.join(file).parent().unwrap()).unwrap();
        std::fs::write(home.join(file), text).unwrap();
    };
    let text = |file: &str| std::fs::read_to_string(home.join(file)).unwrap();
    let entries = |place: Place| -> Vec<Entry> {
        let servers = read(&dir, Some(&home), &mcp_project_servers::read(&dir, &[]), false).servers;
        servers.iter().filter(|s| s.name == "x" && s.place == place).flat_map(|s| &s.held).map(|held| Entry::read(&dir, "x", held, place).unwrap()).collect()
    };
    let to = |place: Place, server: &NewServer| {
        let was = entries(place);
        let change = Adding { name: "x".into(), server: server.clone(), place, providers: was.iter().map(|entry| entry.held.provider).collect(), was };
        change.run(&dir, &Stop::default()).into_iter().map(|(provider, done)| done.map(|_| provider)).collect::<Vec<_>>()
    };
    write(".claude.json", r#"{"mcpServers": {"x": {"type": "stdio", "command": "npx", "args": ["old"], "env": {"API_KEY": "abc"}, "timeout": 5}}}"#);
    write("codex/config.toml", "[mcp_servers.x]\ncommand = \"npx\"\nargs = [\"old\"]\ntool_timeout_sec = 9 # slow\n\n[mcp_servers.x.env]\nAPI_KEY = \"abc\"\n");
    write(".gemini/config/mcp_config.json", r#"{"mcpServers": {"x": {"disabledTools": ["rm"], "command": "npx", "args": ["old"], "env": {"API_KEY": "abc"}}, "y": {}}}"#);
    write(".grok/config.toml", "[mcp_servers.x]\ncommand = \"npx\"\nargs = [\"old\"]\nenabled = false\nenv = { API_KEY = \"abc\" }\n");
    let mut was = entries(Place::Everywhere);
    assert!(was.len() == 4 && was.iter().all(|entry| entry.is(&server(r#"{"command": "npx", "args": ["old"], "env": {"API_KEY": "abc"}}"#))), "{was:?}");

    let new = server(r#"{"command": "npx", "args": ["new"], "env": {"API_KEY": "d'e", "B": "2"}}"#);
    assert_eq!(to(Place::Everywhere, &new), Provider::ALL.map(Ok));
    assert!(entries(Place::Everywhere).iter().all(|entry| entry.is(&new)));
    assert!(text(".claude.json").contains(r#""timeout": 5"#) && !home.join("claude.log").exists(), "Claude's command has no part in it: {}", text(".claude.json"));
    assert_eq!(text("codex/config.toml"), "[mcp_servers.x]\ncommand = \"npx\"\nargs = [\"new\"]\ntool_timeout_sec = 9 # slow\n\n[mcp_servers.x.env]\nAPI_KEY = \"d'e\"\nB = \"2\"\n");
    assert_eq!(text(".grok/config.toml"), "[mcp_servers.x]\ncommand = \"npx\"\nargs = [\"new\"]\nenabled = false\nenv = { API_KEY = \"d'e\", B = \"2\" }\n");
    assert!(text(".gemini/config/mcp_config.json").find("disabledTools") < text(".gemini/config/mcp_config.json").find("\"command\"") && text(".gemini/config/mcp_config.json").contains("\"y\""));
    let stale = was.remove(1).change(&dir, "x", &server("npx other"), &Stop::default()).unwrap_err();
    assert!(stale.why.contains("in the meantime") && text("codex/config.toml").contains("d'e"));

    let remote = server(r#"{"url": "https://x.example/mcp", "headers": {"K": "v"}}"#);
    assert_eq!(to(Place::Everywhere, &remote), Provider::ALL.map(Ok));
    assert!(!text("codex/config.toml").contains("command") && !text(".gemini/config/mcp_config.json").contains("npx") && text(".grok/config.toml").contains("enabled = false"));

    write("codex/config.toml", "[mcp_servers.x]\ncommand = \"npx\"\ncwd = \"/srv\"\ndisabled_tools = [\"rm\"]\nenv = { PW = \"$ECRET9\" }\n");
    let codexs = |server: &NewServer| {
        let entry = entries(Place::Everywhere).remove(1);
        assert_eq!(entry.others, ["cwd", "disabled_tools"]);
        entry.change(&dir, "x", server, &Stop::default())
    };
    let typed = |text: &str, value: &str| NewServer::typed_over(&entries(Place::Everywhere)[1].server, text, vec![("PW".into(), value.into())]).unwrap();
    codexs(&typed("npx a", "$ECRET9")).unwrap();
    assert_eq!(text("codex/config.toml"), "[mcp_servers.x]\ncommand = \"npx\"\ncwd = \"/srv\"\ndisabled_tools = [\"rm\"]\nenv = { PW = \"$ECRET9\" }\nargs = [\"a\"]\n", "what was not changed is left as it was");
    assert!(!entries(Place::Everywhere)[1].is(&typed("npx a", "${ECRET9}")), "a variable that is written right now is a change");
    assert_eq!(entries(Place::Everywhere)[1].loses(&server("https://x.example/mcp")), ["cwd"]);
    codexs(&server("https://x.example/mcp")).unwrap();
    assert_eq!(text("codex/config.toml"), "[mcp_servers.x]\ndisabled_tools = [\"rm\"]\nurl = \"https://x.example/mcp\"\n", "an address has no folder to run in");
    write("codex/config.toml", "[mcp_servers.x]\ncommand = \"npx\"\nenv = { A = \"${B}\" }\n");
    let held = read(&dir, Some(&home), &mcp_project_servers::read(&dir, &[]), false).servers.iter().find_map(|s| s.by(Provider::Codex).cloned()).unwrap();
    assert!(Entry::read(&dir, "x", &held, Place::Everywhere).unwrap_err().contains("by hand"), "Codex doesn't fill it in");
    write("codex/config.toml", "");

    let folder = |folder: &str| serde_json::json!({"mcpServers": {"x": {"command": "npx", "args": ["~/a", "$HOME/b", folder]}}});
    write(".claude.json", &serde_json::json!({"projects": {dir.to_str().unwrap(): folder("root")}}).to_string());
    std::fs::create_dir_all(dir.join("sub")).unwrap();
    let below = dir.join("sub");
    let held = read(&below, Some(&home), &mcp_project_servers::read(&below, &[]), false).servers.iter().find_map(|s| s.by(Provider::Claude).cloned()).unwrap();
    let entry = Entry::read(&below, "x", &held, Place::Project).unwrap();
    assert_eq!(entry.server.target(), "npx '~/a' '$HOME/b' root");
    entry.change(&below, "x", &NewServer::typed_over(&entry.server, "npx '~/a' '$HOME/b' new", Vec::new()).unwrap(), &Stop::default()).unwrap();
    let config: serde_json::Value = serde_json::from_str(&text(".claude.json")).unwrap();
    assert_eq!(config, serde_json::json!({"projects": {dir.to_str().unwrap(): folder("new")}}), "it stays where it was, as it was written");

    let tree = home.join("a-tree");
    std::fs::create_dir_all(dir.join(".git/worktrees/a-tree")).unwrap();
    std::fs::create_dir_all(&tree).unwrap();
    std::fs::write(tree.join(".git"), format!("gitdir: {}\n", dir.join(".git/worktrees/a-tree").display())).unwrap();
    std::fs::write(dir.join(".git/worktrees/a-tree/commondir"), "../..\n").unwrap();
    std::fs::write(dir.join(".git/worktrees/a-tree/gitdir"), format!("{}\n", tree.join(".git").display())).unwrap();
    for (theirs, first) in [("a-tree", "tree"), ("z-tree", "tree")] {
        let tree = home.join(theirs);
        if theirs != "a-tree" {
            std::fs::rename(home.join("a-tree"), &tree).unwrap();
        }
        write(".claude.json", &serde_json::json!({"projects": {dir.to_str().unwrap(): folder("main"), tree.to_str().unwrap(): folder("tree")}, "cost": 0.9723907243531227}).to_string());
        let held = read(&tree, Some(&home), &mcp_project_servers::read(&tree, &[]), false).servers.iter().find_map(|s| s.by(Provider::Claude).cloned()).unwrap();
        let entry = Entry::read(&tree, "x", &held, Place::Project).unwrap();
        assert!(entry.server.target().ends_with(first) && held.target.ends_with(first), "a worktree's own comes first: {held:?}");
        entry.change(&tree, "x", &server("npx new"), &Stop::default()).unwrap();
        assert!(text(".claude.json").contains("main") && text(".claude.json").contains("0.9723907243531227"), "{}", text(".claude.json"));
    }
    write(".claude.json", "{}");
    write(".gemini/config/mcp_config.json", "{}");
    write(".grok/config.toml", "");

    write("project/.mcp.json", r#"{"mcpServers": {"x": {"timeout": 1, "command": "npx", "env": {"MODE": "fast"}}}}"#);
    write("project/.codex/config.toml", "[mcp_servers.x]\ncommand = \"npx\"\n");
    let mode = server(r#"{"command": "npx", "args": ["new"], "env": {"MODE": "fast"}}"#);
    let done = to(Place::Project, &mode);
    assert!(done[0] == Ok(Provider::Claude) && done[1].as_ref().is_err_and(|failure| failure.why.contains("shared in git")), "only what was there already stays: {done:?}");
    let waiting = || mcp_project_servers::read(&dir, &[]).servers.iter().filter(|s| s.approval != mcp_project_servers::Approval::Approved).count();
    assert_eq!(waiting(), 2, "a change is no yes to one that waits");
    mcp_project_servers::approve(&dir, &mcp_project_servers::read(&dir, &[]).servers).unwrap();
    assert_eq!(to(Place::Project, &server("npx plain")), [Ok(Provider::Claude), Ok(Provider::Codex)]);
    assert!(waiting() == 0 && text("project/.mcp.json").contains("\"timeout\": 1"), "it keeps the yes it had");
}

#[test]
#[ignore = "run by a_server_is_added_and_removed_in_the_settings_of_every_provider"]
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

    for provider in Provider::ALL {
        add("x", &keyed, provider, Place::Everywhere).unwrap();
        assert!(add("x", &keyed, provider, Place::Everywhere).unwrap_err().contains("already in"));
    }
    assert!(!text("claude.log").contains("abc"), "a key is on no command line: {}", text("claude.log"));
    assert!(text(".claude.json").contains("abc") && text("codex/config.toml").contains("API_KEY = \"abc\""));
    assert!(text(".gemini/config/mcp_config.json").contains("abc") && text(".grok/config.toml").contains("API_KEY = \"abc\""));
    assert_eq!(of(&list(), Place::Everywhere).held.len(), 4);
    take_out(Place::Everywhere);

    assert_eq!(add("x", &plain, Provider::Claude, Place::Project), Ok(dir.join(".mcp.json")));
    assert_eq!(add("x", &plain, Provider::Codex, Place::Project), Ok(dir.join(".codex/config.toml")));
    assert!(of(&list(), Place::Project).held.iter().all(|held| held.health == crate::infrastructure::mcp_server::McpHealth::Checking), "adding it was the yes: {:?}", list());
    let yes = || text("kael/mcp-approved-servers");
    assert_eq!(yes().lines().count(), 2, "{}", yes());
    for provider in [Provider::Antigravity, Provider::Grok] {
        assert_eq!(add("x", &plain, provider, Place::Project), Ok(dir.join(provider.project_file())));
        assert!(add("y", &keyed, provider, Place::Project).unwrap_err().contains("shared in git"));
    }
    assert_eq!(of(&list(), Place::Project).held.len(), 4);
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

    std::fs::write(home.join(".grok/config.toml"), "# mine\ndisabled_mcp_servers = [\"x\", \"other\"]\n").unwrap();
    add("x", &plain, Provider::Grok, Place::Everywhere).unwrap();
    assert!(text(".grok/config.toml").starts_with("# mine\ndisabled_mcp_servers = [\"other\"]\n"), "{}", text(".grok/config.toml"));
    take_out(Place::Everywhere);
    for name in ["1x", "x_", "a__b"] {
        assert!(add(name, &plain, Provider::Grok, Place::Everywhere).unwrap_err().contains("starts with a letter"), "{name}");
    }
    let antigravitys = "{\n  // mine\n  \"mcpServers\": {\"x\": {\"command\": \"a\"},},\n}";
    std::fs::write(home.join(".gemini/config/mcp_config.json"), antigravitys).unwrap();
    assert!(add("y", &plain, Provider::Antigravity, Place::Everywhere).unwrap_err().contains("has comments"));
    let commented = of(&list(), Place::Everywhere);
    assert!(!commented.can_remove(&commented.held[0], &dir));
    assert!(remove(&dir, "x", &commented.held[0], Place::Everywhere, &Stop::default()).unwrap_err().why.contains("has comments"));
    assert_eq!(text(".gemini/config/mcp_config.json"), antigravitys);
    std::fs::write(home.join(".gemini/config/mcp_config.json"), r#"{"mcpServers": {"a": {}}, "mcpServers": {}}"#).unwrap();
    assert!(add("y", &plain, Provider::Antigravity, Place::Everywhere).unwrap_err().contains("mcpServers is in it twice"), "none is lost");
    std::fs::remove_file(home.join(".gemini/config/mcp_config.json")).unwrap();
    assert!(refused(&home, "x", Some(&plain), Provider::Antigravity, Place::Project).is_some_and(|why| why.contains("for all your projects")));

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
    assert!(add("bad name", &plain, Provider::Codex, Place::Everywhere).is_err());
}
