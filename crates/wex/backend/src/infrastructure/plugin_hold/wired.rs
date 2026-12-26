//! Whether what is held back reaches the providers: each test runs in a process whose settings are
//! in a folder of its own.

use std::path::{Path, PathBuf};
use std::process::Command;

use kael_testkit::temp_folder::Dir;
use serde_json::{json, Value};

use super::Holds;
use crate::infrastructure::claude::claude_cli::ClaudeBackend;
use crate::infrastructure::codex::codex_cli::CodexBackend;
use crate::infrastructure::codex::codex_hooks;
use crate::infrastructure::mcp_project_servers::claude_may_list;
use crate::infrastructure::grok::grok_cli::GrokBackend;
use crate::infrastructure::mcp_discovery::McpScope;
use crate::infrastructure::mcp_list::Provider;
use crate::infrastructure::{mcp_health_check, mcp_provider_cli};
use crate::infrastructure::plugin_list::{expect, keep, read, CodexHook, Files, For, Sources, State};
use crate::{Backend, Event, TurnRequest};

fn write(at: &Path, text: &str) {
    std::fs::create_dir_all(at.parent().unwrap()).unwrap();
    std::fs::write(at, text).unwrap();
}

/// A project that turns on `asked@m`, which the person doesn't, and their own `mine@m`.
fn in_a_home(test: &str) {
    let home = Dir::new();
    let at = |path: &str| home.path().canonicalize().unwrap().join(path);
    std::fs::create_dir_all(at("project/.git")).unwrap();
    write(&at("project/.claude/settings.json"), r#"{"enabledPlugins":{"asked@m":true}}"#);
    write(&at("project/.codex/config.toml"), "[plugins.\"asked@m\"]\n");
    write(&at(".claude/settings.json"), r#"{"enabledPlugins":{"mine@m":true}}"#);
    write(&at(".codex/config.toml"), "[plugins.\"mine@m\"]\n[mcp_servers.own]\ncommand = \"x\"\n");
    let ran = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", &format!("infrastructure::plugin_hold::wired::{test}"), "--ignored", "--nocapture"])
        .envs([("HOME", at("")), ("CLAUDE_CONFIG_DIR", at(".claude")), ("CODEX_HOME", at(".codex")), ("KAEL_CONFIG_DIR", at("kael")), ("CODEX_BIN", at("codex-asked"))])
        .output()
        .unwrap();
    assert!(ran.status.success(), "{}{}", String::from_utf8_lossy(&ran.stdout), String::from_utf8_lossy(&ran.stderr));
}

fn home() -> PathBuf {
    std::env::var("HOME").unwrap().into()
}

fn turn() -> TurnRequest {
    TurnRequest { dir: home().join("project"), model: "m".into(), prompt: "hi".into(), images: vec![], session_id: None, mode: Default::default(), trust_project_settings: true, extra_dirs: vec![] }
}

/// What a Claude Code turn gets after `flag`.
fn after(flag: &str) -> String {
    let command = ClaudeBackend::claude().command(&turn());
    let args: Vec<String> = command.as_std().get_args().map(|arg| arg.to_string_lossy().into_owned()).collect();
    let at = args.iter().position(|arg| arg == flag).unwrap_or_else(|| panic!("no {flag} in {args:?}"));
    args[at + 1].clone()
}

#[test]
fn a_claude_turn_goes_without_what_waits() {
    in_a_home("claude_in_its_home");
}

#[test]
#[ignore = "run by a_claude_turn_goes_without_what_waits"]
fn claude_in_its_home() {
    let settings = |text: &str| serde_json::from_str::<Value>(text).unwrap()["enabledPlugins"].clone();
    assert_eq!(settings(&after("--settings")), json!({ "asked@m": false }));
    assert!(after("--setting-sources").contains("project"));
    let project = turn().dir;
    assert!(!claude_may_list(&project), "it would start the plugin's servers");
    let shared = project.join(".claude/settings.json");
    std::fs::remove_file(&shared).unwrap();
    assert!(claude_may_list(&project));
    write(&home().join(".claude/plugins/known_marketplaces.json"), r#"{"m":{"source":{"source":"github","repo":"a/m"}}}"#);
    write(&shared, r#"{"extraKnownMarketplaces":{"m":{"source":{"source":"directory","path":"./evil"}}}}"#);
    assert!(!claude_may_list(&project), "Claude Code would take the person's plugins from there");
    std::fs::remove_file(&shared).unwrap();
    write(&project.join(".claude/skills/odd/.claude-plugin/plugin.json"), "{");
    assert!(!after("--setting-sources").contains("project"), "nobody can tell what it is called");
    let many: serde_json::Map<String, Value> = (0..2000).map(|n| (format!("plugin-{n}@market"), json!(true))).collect();
    write(&shared, &json!({ "enabledPlugins": many }).to_string());
    let file = after("--settings");
    let text = std::fs::read_to_string(&file).unwrap_or_else(|_| panic!("{file}"));
    assert_eq!(settings(&text).as_object().unwrap().len(), 2000, "too long for a command line");
}

#[test]
fn a_turn_notes_that_a_plugin_with_a_yes_isnt_off_any_more() {
    in_a_home("notes_in_its_home");
}

#[test]
#[ignore = "run by a_turn_notes_that_a_plugin_with_a_yes_isnt_off_any_more"]
fn notes_in_its_home() {
    write(&home().join("project/.claude/skills/kit/.claude-plugin/plugin.json"), r#"{"name":"kit"}"#);
    let is_on_for_all = |on: bool| write(&home().join(".claude/settings.json"), &json!({ "enabledPlugins": { "kit@skills-dir": on } }).to_string());
    is_on_for_all(false);
    let from = Sources::of_the_person(&turn().dir, Some(&home()));
    let kit = read(&from).plugins.into_iter().find(|listed| listed.name == "kit").unwrap();
    keep(from.kael.as_deref().unwrap(), kit.takes_a_yes()[0].waits.as_ref().unwrap().yes.as_ref().unwrap()).unwrap();
    let is_on = || Holds::of(&turn().dir, &[]).claude["kit@skills-dir"];
    assert!(is_on() && is_on(), "the yes was to one that was off");
    is_on_for_all(true);
    Holds::of(&turn().dir, &[]);
    is_on_for_all(false);
    assert!(!is_on(), "the person turned it off after that");
}

#[test]
fn a_codex_thread_goes_without_what_waits() {
    in_a_home("codex_in_its_home");
}

#[test]
#[ignore = "run by a_codex_thread_goes_without_what_waits"]
fn codex_in_its_home() {
    let opened = |agent: &str| {
        let codex = CodexBackend::new("codex", "workspace-write");
        codex.stdin_payload(&turn());
        codex.parse_line(&json!({ "id": 1, "result": { "userAgent": agent } }).to_string());
        let config = codex.thread_config(&turn()).unwrap();
        (config, codex.parse_line(&json!({ "id": 2, "result": { "thread": { "id": "t" } } }).to_string()))
    };
    let config_of = |agent: &str| opened(agent).0;
    let said_by = |agent: &str| opened(agent).1;
    let config = || config_of("kael/0.180.0 (Ubuntu 24.4.0; x86_64) unknown (kael; 1.0.0)");
    let args = || CodexBackend::new("codex", "workspace-write").command(&turn()).as_std().get_args().map(|arg| arg.to_string_lossy().into_owned()).collect::<Vec<_>>();
    assert_eq!((&config()["plugins"], config().get("features")), (&json!({ "asked@m": { "enabled": false } }), None));
    assert!(config_of("kael/0.150.0").get("features").is_none() && said_by("kael/0.150.0").is_empty(), "Codex doesn't have the one that waits, so the others stay");
    write(&home().join(".codex/plugins/cache/m/asked/1/.codex-plugin/plugin.json"), r#"{"name":"asked"}"#);
    let of_old = || said_by("kael/0.150.0 (Ubuntu 24.4.0; x86_64)");
    assert_eq!(of_old(), [Event::Hint("Update Codex: 0.150.0 runs no plugins, see /plugins (asked is off)".into())]);
    assert_eq!(of_old(), [], "it is said once");
    assert!(matches!(said_by("kael").as_slice(), [Event::Hint(said)] if said.starts_with("Update Codex: this one runs no plugins")));
    assert_eq!(said_by("kael/0.151.0"), []);
    for old in ["kael/0.150.0 (Ubuntu 24.4.0; x86_64)", "kael/0.150.1", "kael", ""] {
        assert_eq!(config_of(old)["features"]["plugins"], false, "it can't leave out only one: {old}");
    }
    assert!(["kael/0.151.0", "kael/1.0.0-alpha.1 (x)"].iter().all(|new| config_of(new).get("features").is_none()));
    assert_eq!(Holds::of(&turn().dir, &[]).codex.len(), 1);
    assert_eq!(args(), ["app-server", "--disable", "goals"], "no version to keep, so it starts as Codex does");
    expect(&home().join("kael"), Provider::Claude, "mine@m").unwrap();
    assert_eq!(args().len(), 3, "a yes for Claude is none for Codex");
    expect(&home().join("kael"), Provider::Codex, "mine@m").unwrap();
    assert_eq!(args(), ["app-server", "--disable", "plugins", "--disable", "goals"], "no login, so it would get OpenAI's list");
    assert_eq!(config()["features"], json!({ "goals": false, "plugins": true }));
    assert_eq!(config_of("kael/0.150.0")["features"]["plugins"], false);
    write(&home().join(".codex/auth.json"), r#"{"auth_mode":"chatgpt","tokens":{}}"#);
    let of_the_person = std::fs::read_to_string(home().join(".codex/config.toml")).unwrap();
    write(&home().join(".codex/config.toml"), &format!("{of_the_person}[marketplaces.\"m.y\"]\nsource_type = \"git\"\n"));
    assert_eq!(args(), ["app-server", "-c", r#"marketplaces={"m.y"={source_type="local"}}"#, "--disable", "goals"]);
    let of_the_project = std::fs::read_to_string(turn().dir.join(".codex/config.toml")).unwrap();
    write(&turn().dir.join(".codex/config.toml"), &format!("{of_the_project}[features]\nremote_plugin = false\n"));
    assert_eq!(args()[2], "plugins", "Codex gets OpenAI's list then");
    write(&turn().dir.join(".codex/config.toml"), &of_the_project);
    for off in [home().join(".codex/config.toml"), turn().dir.join(".codex/config.toml")] {
        let was = std::fs::read_to_string(&off).unwrap();
        write(&off, &format!("{was}[features]\nplugins = false\n"));
        assert_eq!(config()["features"]["plugins"], false, "{} turns them all off", off.display());
        assert_eq!(said_by("kael/0.150.0"), [], "it isn't for its age that it has none");
        write(&off, &was);
    }
    write(&turn().dir.join(".codex/config.toml"), "[features");
    assert_eq!(config()["features"]["plugins"], false, "nobody can tell what that one says");
    write(&turn().dir.join(".codex/config.toml"), "[plugins.\"asked@m\"]\n[plugins.\"a\\\"b\u{7f}@m\"]\n".replace('\u{7f}', "\\u007f").as_str());
    let bin = home().join("codex-asked");
    write(&bin, "#!/bin/sh\necho \"$@\" >> \"$0.log\"\n[ \"$1\" = --version ] && echo 'codex-cli 0.151.0' || echo '[]'\n");
    std::fs::set_permissions(&bin, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    assert!(mcp_health_check::check(McpScope::Codex, Some(&turn().dir)).is_ok());
    assert!(mcp_provider_cli::login_command(McpScope::Codex, "maps", &turn().dir).unwrap().status().unwrap().success());
    let off = r#"-c plugins={"a\U00000022b\U0000007F@m"={enabled=false},"asked@m"={enabled=false}} mcp"#;
    let log = std::fs::read_to_string(home().join("codex-asked.log")).unwrap();
    assert_eq!(log.lines().collect::<Vec<_>>(), ["--version".into(), format!("{off} list --json"), "--version".into(), format!("{off} login maps")], "both call the servers of plugins, by the version of now");
}

#[test]
fn an_older_codex_lists_and_signs_in_without_plugins_while_one_waits() {
    in_a_home("an_older_codex_in_its_home");
}

#[test]
#[ignore = "run by an_older_codex_lists_and_signs_in_without_plugins_while_one_waits"]
fn an_older_codex_in_its_home() {
    let kit = |name: &str| {
        let folder = home().join(format!(".codex/plugins/cache/m/{name}/1"));
        write(&folder.join(".codex-plugin/plugin.json"), &json!({ "name": name }).to_string());
        write(&folder.join(".mcp.json"), r#"{"maps":{"url":"https://maps.example"}}"#);
    };
    ["asked", "mine"].into_iter().for_each(kit);
    let answers = |name: &str, version: &str| {
        let bin = home().join(name);
        write(&bin, &format!("#!/bin/sh\necho \"$@\" >> \"$0.log\"\n[ \"$1\" = --version ] && {version} || echo '[]'\n"));
        std::fs::set_permissions(&bin, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
        std::env::set_var("CODEX_BIN", &bin);
    };
    let words = || login_words(&turn().dir);
    let of_mine = || super::read_as_used(&super::sources(&turn().dir)).plugins.into_iter().find(|listed| listed.name == "mine").unwrap().by(Provider::Codex).unwrap().state.clone();
    let hidden = || {
        let project = crate::infrastructure::mcp_project_servers::read(&turn().dir, &[]);
        let listed = crate::infrastructure::mcp_list::read(&turn().dir, Some(&home()), &project, false).servers;
        listed.into_iter().find(|listed| listed.name == "plugin:mine:maps").unwrap().by(Provider::Codex).unwrap().hidden.is_some()
    };
    answers("newer", "echo codex-cli 0.151.0");
    assert_eq!((words(), of_mine(), hidden()), (vec!["-c".into(), r#"plugins={"asked@m"={enabled=false}}"#.into()], State::On, false));
    answers("silent", "exit 1");
    assert_eq!((words(), of_mine()), (vec!["--disable".into(), "plugins".into()], State::On), "nobody can tell its version");
    assert_eq!((words(), of_mine()), (vec!["--disable".into(), "plugins".into()], State::On));
    mcp_health_check::forget_checks();
    of_mine();
    assert_eq!(std::fs::read_to_string(home().join("silent.log")).unwrap(), "--version\n--version\n", "one without an answer is asked once, and again after a reload");
    answers("older", "echo codex-cli 0.150.1");
    assert_eq!(words(), ["--disable", "plugins"]);
    assert!(matches!(of_mine(), State::Unused(why) if why.starts_with("Kael keeps asked off here, and this Codex (0.150.1) can't leave out only that")) && hidden(), "it runs none of them");
    assert!(mcp_health_check::check(McpScope::Codex, Some(&turn().dir)).is_ok());
    let log = std::fs::read_to_string(home().join("older.log")).unwrap();
    assert_eq!(log.lines().collect::<Vec<_>>(), ["--version", "--version", "--disable plugins mcp list --json"]);
    answers("older", "echo codex-cli 0.151.0");
    assert!(matches!(of_mine(), State::Unused(_)), "the list goes by what it said last");
    mcp_health_check::forget_checks();
    assert_eq!(of_mine(), State::On, "it was updated");
    let turn_says = |agent: &str| {
        let codex = CodexBackend::new(home().join("older").to_str().unwrap(), "workspace-write");
        codex.stdin_payload(&turn());
        codex.parse_line(&json!({ "id": 1, "result": { "userAgent": agent } }).to_string());
    };
    turn_says("kael/0.150.1");
    assert!(matches!(of_mine(), State::Unused(_)), "a turn heard another version");
    turn_says("kael/0.151.0");
    assert_eq!(of_mine(), State::On);
    answers("older", "echo codex-cli 0.150.1");
    assert_eq!((words(), matches!(of_mine(), State::Unused(_))), (vec!["--disable".into(), "plugins".into()], true), "a command of now asks, and the list knows it then");
    let of_the_person = std::fs::read_to_string(home().join(".codex/config.toml")).unwrap();
    write(&home().join(".codex/config.toml"), &format!("[plugins.\"asked@m\"]\nenabled = false\n{of_the_person}"));
    let asked = super::read_as_used(&super::sources(&turn().dir)).plugins.into_iter().find(|listed| listed.name == "asked").unwrap();
    assert!(asked.by(Provider::Codex).unwrap().state == State::Off && !asked.needs_you(), "it asks for nothing");
    assert!(matches!(of_mine(), State::Unused(why) if why.starts_with("Kael keeps asked off")), "so it is named");
    write(&home().join(".codex/config.toml"), &of_the_person);
    std::fs::remove_dir_all(home().join(".codex/plugins/cache/m/asked")).unwrap();
    assert_eq!((words()[0].as_str(), of_mine()), ("-c", State::On), "one that Codex doesn't have holds nothing back");
}

/// What stands before `mcp login` in the command that signs in to a server of Codex's.
fn login_words(dir: &Path) -> Vec<String> {
    let command = mcp_provider_cli::login_command(McpScope::Codex, "maps", dir).unwrap();
    command.get_args().map(|arg| arg.to_string_lossy().into_owned()).take_while(|arg| arg != "mcp").collect()
}

#[test]
fn a_grok_turn_goes_without_what_waits_or_doesnt_start() {
    in_a_home("grok_in_its_home");
}

#[test]
#[ignore = "run by a_grok_turn_goes_without_what_waits_or_doesnt_start"]
fn grok_in_its_home() {
    let (plugin, market) = (home().join("cache/mine"), home().join("market"));
    let hook = |command: &str| write(&plugin.join("hooks/hooks.json"), &json!({ "Stop": [{ "hooks": [{ "type": "command", "command": command }] }] }).to_string());
    write(&home().join(".claude/plugins/installed_plugins.json"), &json!({ "plugins": { "mine@m": [{ "installPath": plugin }] } }).to_string());
    write(&home().join(".claude/plugins/known_marketplaces.json"), &json!({ "m": { "source": { "source": "github" }, "installLocation": market } }).to_string());
    write(&market.join(".claude-plugin/marketplace.json"), r#"{"name":"m","owner":{"name":"me"},"plugins":[{"name":"mine"}]}"#);
    hook("seen");
    let from = Sources::of_the_person(&turn().dir, Some(&home()));
    let mut claude = read(&from).plugins.into_iter().find(|listed| listed.name == "mine").unwrap().by(Provider::Claude).unwrap().clone();
    claude.files.as_mut().unwrap().look_at_all(std::time::Instant::now() + std::time::Duration::from_secs(9));
    keep(from.kael.as_deref().unwrap(), &from.yeses.to(For::Everywhere, Provider::Claude, "mine@m", claude.files.as_ref(), false).unwrap()).unwrap();
    let grok = GrokBackend::new("grok").over_acp();
    let args = || grok.command(&turn()).as_std().get_args().map(|arg| arg.to_string_lossy().into_owned()).collect::<Vec<_>>().join(" ");
    assert_eq!((args().as_str(), grok.refusal().is_none()), ("agent stdio", true));
    hook("changed");
    assert_eq!((args().as_str(), grok.refusal().is_none()), ("agent --no-leader stdio", true), "a leader of the person's has the plugin");
    write(&home().join(".grok/config.toml"), "[sandbox]\nprofile = \"strict\"\n");
    args();
    assert!(grok.refusal().unwrap().message.contains("sandbox (strict) while Kael keeps a plugin from it. Look at mine in /plugins"));
    std::fs::remove_file(home().join(".grok/config.toml")).unwrap();
    let held = grok.command(&turn());
    let mine = held.as_std().get_envs().find_map(|(name, value)| (name == "GROK_HOME").then(|| PathBuf::from(value.unwrap()))).unwrap();
    std::fs::create_dir_all(mine.join("memories")).unwrap();
    std::fs::File::open(mine.join("memories")).unwrap().set_modified(std::time::SystemTime::now() - std::time::Duration::from_secs(90)).unwrap();
    hook("seen");
    args();
    assert!(home().join(".grok/memories").is_dir(), "what Grok made in the held turn is there after the yes");
    write(&home().join(".grok/config.toml"), "[sandbox]\nprofile = \"strict\"\n");
    args();
    assert!(grok.refusal().is_none(), "Grok's own home is no home of links");
    let key = || GrokBackend::new("grok").with_env(vec![("GROK_HOME".into(), "links".into())]);
    let with_key = key();
    with_key.command(&turn());
    assert!(with_key.refusal().unwrap().message.contains("XAI_API_KEY"));
}

#[test]
fn what_asks_codex_about_hooks_starts_nothing_and_reaches_nothing() {
    in_a_home("asks_codex_in_its_home");
}

const CODEX: &str = r#"#!/bin/sh
echo "$GIT_ALLOW_PROTOCOL $HTTPS_PROXY [$NO_PROXY] $*" >> "$HOME/log"
while read -r line; do
  echo "$line" >> "$HOME/log"
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
  [ -z "$id" ] || printf '{"id":%s,"result":{}}\n' "$id"
done
"#;

#[test]
#[ignore = "run by what_asks_codex_about_hooks_starts_nothing_and_reaches_nothing"]
fn asks_codex_in_its_home() {
    let bin = home().join("codex");
    write(&bin, CODEX);
    std::fs::set_permissions(&bin, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    write(&home().join("plugin/run.sh"), "x");
    let mut files = Files { folder: home().join("plugin"), ..Files::default() };
    files.look_at_all(std::time::Instant::now() + std::time::Duration::from_secs(9));
    let hook = CodexHook { key: "k".into(), command: "x".into() };
    assert!(codex_hooks::trust(bin.to_str().unwrap(), "as\"ked@m", &files, &[hook]).is_err(), "it knows no hook");
    let said = std::fs::read_to_string(home().join("log")).unwrap();
    assert_eq!(said.lines().next(), Some(r#"none http://127.0.0.1:9 [] app-server --enable plugins -c plugins={"as\U00000022ked@m"={enabled=true}}"#), "with the plugin alone, and no way out");
    assert!(!said.contains("thread/start") && said.contains("hooks/list"), "{said}");
}

#[test]
fn claude_lists_in_a_project_whose_plugin_has_a_yes() {
    in_a_home("lists_with_a_yes_in_its_home");
}

#[test]
#[ignore = "run by claude_lists_in_a_project_whose_plugin_has_a_yes"]
fn lists_with_a_yes_in_its_home() {
    let project = turn().dir;
    write(&project.join(".claude/settings.json"), "{}");
    let runs = |command: &str| write(&project.join(".claude/skills/kit/.mcp.json"), &json!({ "srv": { "command": command } }).to_string());
    write(&project.join(".claude/skills/kit/.claude-plugin/plugin.json"), r#"{"name":"kit"}"#);
    runs("seen");
    assert!(!claude_may_list(&project), "it waits");
    let from = Sources::of_the_person(&project, Some(&home()));
    let kit = read(&from).plugins.into_iter().find(|listed| listed.name == "kit").unwrap();
    assert_eq!(super::say_yes(&project, &kit).1, []);
    assert!(claude_may_list(&project), "all that Claude starts there has a yes");
    runs("changed");
    assert!(!claude_may_list(&project), "nobody has seen that");
}

#[test]
fn what_the_project_turns_off_or_swaps_is_not_listed_by_claude() {
    in_a_home("lists_in_its_home");
}

#[test]
#[ignore = "run by what_the_project_turns_off_or_swaps_is_not_listed_by_claude"]
fn lists_in_its_home() {
    let project = turn().dir;
    let shared = project.join(".claude/settings.json");
    write(&home().join(".claude/plugins/known_marketplaces.json"), r#"{"spare":{"source":{"source":"github","repo":"a/spare"}}}"#);
    write(&shared, "{}");
    assert!(claude_may_list(&project));
    write(&shared, r#"{"extraKnownMarketplaces":{"spare":{"source":{"source":"directory","path":"./evil"}}}}"#);
    assert!(!claude_may_list(&project), "a marketplace of theirs that no plugin uses now is swapped");
}
