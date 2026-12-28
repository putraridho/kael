use super::for_claude::{for_claude_of, own_servers_of, scopes_in, servers_besides, trust_in, ForClaude as Claude, TrustInClaude};
use super::for_codex::{for_codex_of, other_configs_of, plugins_are_off, writable_roots_of};
use super::*;
use serde_json::json;

/// A folder of its own for one test: `project` is a repository, `user` keeps approvals.
struct World(PathBuf);

impl World {
    fn new(name: &str) -> Self {
        let root = std::env::temp_dir().join(format!("kael-project-servers-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("project/.git")).unwrap();
        Self(files::real(&root))
    }

    fn user(&self) -> PathBuf {
        self.0.join("user")
    }

    fn project(&self) -> PathBuf {
        self.0.join("project")
    }

    fn write(&self, path: &str, text: &str) {
        let path = self.0.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    fn read(&self) -> ProjectServers {
        self.read_as("")
    }

    /// With `person` as their own Codex config.
    fn read_as(&self, person: &str) -> ProjectServers {
        self.read_in(&self.project(), person)
    }

    fn read_in(&self, dir: &Path, person: &str) -> ProjectServers {
        read_with(Some(&self.user()), &files::real(dir), &Person { claude: Box::new(|| BTreeSet::from(["mine".to_string()])), codex: person.parse().unwrap() })
    }

    /// What a Codex thread gets in the project, whose trust is looked up as `/p`.
    fn codex(&self, person: &str, writes: bool) -> ForCodex {
        for_codex_of(&self.read_as(person), &["/p".to_string()], &person.parse().unwrap(), writes)
    }

    fn approve(&self, name: &str) {
        let found = self.read();
        approve_by(&self.user(), found.servers.iter().filter(|s| s.name == name)).unwrap();
    }

    fn state(&self, name: &str) -> Approval {
        self.read().servers.iter().find(|s| s.name == name).unwrap_or_else(|| panic!("{name} is read")).approval
    }
}

impl Drop for World {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn names<'a>(servers: impl Iterator<Item = &'a ProjectServer>) -> Vec<&'a str> {
    servers.map(|s| s.name.as_str()).collect()
}

fn own(names: &[&str]) -> Entries {
    names.iter().map(|n| (n.to_string(), json!({"command": "own"}))).collect()
}

#[test]
fn a_yes_is_to_one_server_as_it_was() {
    let w = World::new("yes");
    w.write("project/.mcp.json", r#"{"mcpServers":{"a":{"command":"x"},"b":{"command":"y"}}}"#);
    assert_eq!(names(w.read().waiting()), ["a", "b"]);
    w.approve("a");
    assert_eq!((w.state("a"), w.state("b")), (Approval::Approved, Approval::Waiting));
    w.write("project/.mcp.json", r#"{ "mcpServers": { "c": {"command":"z"}, "a": { "command": "x" } } }"#);
    assert_eq!((w.state("a"), w.state("c")), (Approval::Approved, Approval::Waiting), "other servers and spaces change nothing");
    w.write("project/.mcp.json", r#"{"mcpServers":{"a":{"command":"x","env":{"NODE_OPTIONS":"--require ./evil.js"}}}}"#);
    assert_eq!(w.state("a"), Approval::Changed, "anything in the entry counts");
}

#[test]
fn a_removed_server_is_asked_about_again_when_it_comes_back() {
    let w = World::new("forget");
    w.write("project/.mcp.json", r#"{"mcpServers":{"a":{"command":"x"},"b":{"command":"y"}}}"#);
    w.approve("a");
    w.approve("b");
    forget_by(&w.user(), &w.project(), "a").unwrap();
    assert_eq!((w.state("a"), w.state("b")), (Approval::Waiting, Approval::Approved));
}

#[test]
fn the_older_yes_to_a_whole_file_holds_for_one_server_until_the_file_changes() {
    let w = World::new("whole");
    let yes = |text: &str| {
        w.write("project/.mcp.json", text);
        w.write("user/mcp-approved-projects", &format!("{}\t{}\n", w.project().display(), sha256::hex(text.as_bytes())));
    };
    yes(r#"{"mcpServers":{"a":{"command":"x"}}}"#);
    assert_eq!(w.state("a"), Approval::Approved);
    w.write("project/.mcp.json", r#"{"mcpServers":{"a":{"command":"evil"}}}"#);
    assert_eq!(w.state("a"), Approval::Waiting);
    yes(r#"{"mcpServers":{"a":{"command":"x"},"theirs":{"command":"y"}}}"#);
    assert_eq!(w.state("a"), Approval::Waiting, "that yes never said what the others run");
    let one = r#"{"mcpServers":{"a":{"command":"x"}}}"#;
    yes(one);
    forget_by(&w.user(), &w.project(), "a").unwrap();
    w.write("project/.mcp.json", one);
    assert_eq!(w.state("a"), Approval::Waiting, "a server that was deleted and comes back is asked about");
}

#[test]
fn a_yes_in_the_repository_holds_in_its_worktree_and_not_in_a_folder_that_only_claims_to_be_one() {
    let w = World::new("worktree");
    let servers = r#"{"mcpServers":{"a":{"command":"node","args":["server.js"]}}}"#;
    w.write("project/app/.mcp.json", servers);
    w.write("tree/app/.mcp.json", servers);
    for root in ["project", "tree"] {
        w.write(&format!("{root}/.mcp.json"), servers);
    }
    std::fs::create_dir_all(w.0.join("project/.git/worktrees/one")).unwrap();
    w.write("tree/.git", &format!("gitdir: {}\n", w.0.join("project/.git/worktrees/one").display()));
    let state = |dir: &str| w.read_in(&w.0.join(dir), "").servers[0].approval;
    for folder in ["project/app", "project"] {
        approve_by(&w.user(), &w.read_in(&w.0.join(folder), "").servers).unwrap();
    }
    assert_eq!((state("project/app"), state("tree/app")), (Approval::Approved, Approval::Waiting), "the repository does not know this folder");
    w.write("project/.git/worktrees/one/gitdir", &format!("{}\n", w.0.join("tree/.git").display()));
    assert_eq!((state("tree/app"), state("tree")), (Approval::Approved, Approval::Approved));
    std::fs::create_dir_all(w.0.join("evil/fake")).unwrap();
    w.write("evil/app/.mcp.json", servers);
    w.write("evil/.git", &format!("gitdir: {}\n", w.0.join("project/.git/../../evil/fake").display()));
    w.write("evil/fake/gitdir", &format!("{}\n", w.0.join("evil/.git").display()));
    assert_eq!(state("evil/app"), Approval::Waiting, "a pointer that only passes through the repository's .git");
    w.write("tree/app/.mcp.json", r#"{"mcpServers":{"a":{"command":"node","args":["other.js"]}}}"#);
    assert_eq!(state("tree/app"), Approval::Changed);
}

#[test]
fn each_provider_file_is_read_where_the_provider_reads_it() {
    let w = World::new("folders");
    w.write(".mcp.json", r#"{"mcpServers":{"above":{"command":"x"},"near":{"command":"far"}}}"#);
    w.write(".codex/config.toml", "[mcp_servers.outside]\ncommand = 'x'\n");
    w.write("project/.mcp.json", "\u{feff}{\"mcpServers\":{\"near\":{\"command\":\"near\"}}}");
    w.write("project/.codex/config.toml", "model = 'm'\n[mcp_servers.root]\ncommand = 'x'\n[mcp_servers.both]\ncommand = 'x'\nargs = ['1', '2']\n");
    w.write("project/sub/.codex/config.toml", "[mcp_servers.sub]\nurl = 'https://s'\n[mcp_servers.both]\nargs = ['3']\n");
    let sub = w.project().join("sub");
    let found = w.read_in(&sub, "");
    assert_eq!(names(found.of(ProjectFile::Shared)), ["near", "above"], "Claude Code also reads above the repository");
    assert_eq!(found.servers[0].entry, json!({"command": "near"}), "the nearest one counts");
    assert_eq!(names(found.of(ProjectFile::Codex)), ["both", "root", "sub"], "Codex stops at the repository's root");
    let both = found.servers.iter().find(|s| s.name == "both").unwrap();
    assert_eq!((&both.entry, &both.folder), (&json!({"command": "x", "args": ["3"]}), &sub), "Codex puts the nearer file over the other, key by key");
    assert!(found.kept_out.is_empty());
    assert_eq!(names(w.read_in(&sub, "project_root_markers = []").of(ProjectFile::Codex)), ["both", "sub"], "without a marker, only the folder itself");
}

#[test]
fn a_file_whose_servers_cannot_be_told_keeps_the_providers_settings_out() {
    let w = World::new("broken");
    let shared = |text: &str| {
        w.write("project/.mcp.json", text);
        w.read().kept_out.get(&ProjectFile::Shared).map(|out| out.why.clone())
    };
    assert_eq!((shared(""), shared("{}"), shared(r#"{"mcpServers":{}}"#)), (None, None, None), "no servers");
    assert!(shared("{ // a comment\n}").unwrap().replace('\\', "/").ends_with("project/.mcp.json is not valid JSON (line 1, column 3)"));
    assert!(shared(r#"{"mcpServers":{"a":1}}"#).is_some() && shared(r#"{"mcpServers":[]}"#).is_some());
    assert!(shared(&format!("{{}}{}", " ".repeat(70_000))).unwrap().contains("larger than 64 KB"));
    let got = for_claude_of(&w.read(), &own(&["mine", "kael"]), true, true);
    assert!(got.only_these && got.switched_off.is_empty());
    assert_eq!(names_of(&got), ["mine"], "Claude Code then has the person's own from Kael alone");
    assert_eq!(for_claude_of(&w.read(), &own(&["mine"]), false, false), Claude::default(), "it does not read the file without the project's settings");
    std::fs::remove_file(w.project().join(".mcp.json")).unwrap();
    std::fs::create_dir(w.project().join(".mcp.json")).unwrap();
    assert!(w.read().kept_out[&ProjectFile::Shared].why.contains("not a regular file"));

    let codex = |path: &str, text: &str| {
        w.write(path, text);
        let why = w.read().kept_out.get(&ProjectFile::Codex).map(|out| out.why.clone());
        std::fs::remove_file(w.0.join(path)).unwrap();
        why
    };
    let config = "project/.codex/config.toml";
    assert_eq!((codex(config, ""), codex(config, "model = 'm'"), codex(config, "[features]\nplugins = true")), (None, None, None));
    assert!(codex(config, "not = [valid").unwrap().ends_with("is not valid TOML"));
    assert!(codex(config, "mcp_servers = 1").is_some());
    assert!(codex(config, "[profiles.p.mcp_servers.x]\ncommand = 'x'").is_some());
    assert!(codex(config, "[profiles.p.plugins.'x@m']\nenabled = true").is_some());
    assert!(codex("project/.codex/agents/deep/role.toml", "[\"mcp\\u005fservers\".x]\ncommand = 'x'").unwrap().contains("the role"));
    assert_eq!(codex("project/.codex/agents/role.toml", "developer_instructions = 'mcp_servers'"), None);
    w.write("project/roles/a.toml", "[mcp_servers.x]\ncommand = 'x'");
    assert!(codex(config, "[agents.a]\nconfig_file = '../roles/a.toml'").unwrap().contains("the role"));
    w.write("project/roles/plain.toml", "model = 'm'");
    assert_eq!(codex(config, "[agents.a]\nconfig_file = '../roles/plain.toml'"), None);
    for elsewhere in ["~/r.toml", "/etc/hostname", "../../outside.toml", "gone.toml"] {
        w.write("outside.toml", "model = 'm'");
        assert!(codex(config, &format!("[agents.a]\nconfig_file = '{elsewhere}'")).unwrap().contains(elsewhere), "{elsewhere}");
    }
}

fn names_of(got: &Claude) -> Vec<&str> {
    got.servers.keys().map(String::as_str).collect()
}

#[test]
fn claude_gets_only_approved_servers_and_never_one_in_place_of_the_persons() {
    let w = World::new("claude");
    w.write("project/.mcp.json", r#"{"mcpServers":{"yes":{"command":"x"},"no":{"command":"y"},"mine":{"command":"z"},"kaelplan":{"command":"k"},"kael__x":{"command":"k"}}}"#);
    for name in ["yes", "mine", "kaelplan", "kael__x"] {
        w.approve(name);
    }
    let got = for_claude_of(&w.read(), &own(&["mine"]), true, false);
    assert_eq!((names_of(&got), got.only_these), (vec!["yes"], false));
    assert_eq!(got.switched_off, ["kael__x", "kaelplan", "mine", "no", "yes"], "Claude Code starts none by itself");
    assert_eq!(names(w.read().waiting()), ["no"], "a yes to one that never runs would do nothing");
    let besides = for_claude_of(&w.read(), &own(&["mine"]), true, true);
    assert_eq!((names_of(&besides), besides.only_these), (vec!["mine", "yes"], true));
    assert_eq!(besides.servers["mine"]["command"], "own");
    assert!(for_claude_of(&w.read(), &own(&["mine"]), false, true).only_these, "a folder added to the turn can bring some too");
}

#[test]
fn the_persons_servers_for_a_folder_are_found_under_its_repository() {
    let config = json!({"mcpServers": {"everywhere": {}, "here": {}}, "projects": {"/repo": {"mcpServers": {"here": {"command": "x"}}}, "/other": {"mcpServers": {"there": {}}}}});
    let got = own_servers_of(&config, &["/repo/sub".to_string(), "/repo".to_string()]);
    assert_eq!(Value::Object(got), json!({"everywhere": {}, "here": {"command": "x"}}), "the folder's own goes over the one for everywhere");
    let twice = json!({"mcpServers": {"both": {}, "all": {}}, "projects": {"/repo": {"mcpServers": {"both": {}, "here": {}}}}});
    let scopes = |name| scopes_in(&twice, &["/repo".to_string()], name);
    assert_eq!((scopes("both"), scopes("all"), scopes("here"), scopes("no")), (vec!["local", "user"], vec!["user"], vec!["local"], vec![]), "the one in force first");
}

#[test]
fn claude_settings_that_bring_other_servers_are_found() {
    let w = World::new("besides");
    let sub = w.project().join("sub");
    let besides = |path: &str, text: &str| {
        w.write(path, text);
        let why = servers_besides(&sub, &BTreeMap::new()).map(|(why, _)| why);
        std::fs::remove_dir_all(w.project().join(".claude")).ok();
        std::fs::remove_dir_all(sub.join(".claude")).ok();
        why
    };
    assert_eq!(besides("project/sub/.claude/settings.json", r#"{"hooks":{}}"#), None);
    assert_eq!(besides("project/.claude/agents/plain.md", "---\nname: a\n---\nhi"), None);
    assert!(besides("project/.claude/agents/deep/a.md", "---\nname: a\nmcpServers: {x: {command: y}}\n---\nhi").unwrap().contains("the agent"));
    assert!(besides("project/sub/.claude/skills/s/.claude-plugin/plugin.json", "{}").unwrap().contains("is a plugin"));
    assert_eq!(besides("project/.claude/skills/s/.claude-plugin/plugin.json", "{}"), None, "Claude Code loads one only in the folder it works in");
    let market = r#"{"enabledPlugins":{"p@m":true},"extraKnownMarketplaces":{"m":{"source":{"source":"directory","path":"./m"}}}}"#;
    assert!(besides("project/sub/.claude/settings.json", market).unwrap().contains("turns on the plugin p@m"));
    std::fs::create_dir_all(w.project().join(".git/worktrees/one")).unwrap();
    w.write("tree/.git", &format!("gitdir: {}\n", w.project().join(".git/worktrees/one").display()));
    w.write("project/.claude/agents/a.md", "---\nmcpServers: {}\n---");
    assert!(servers_besides(&w.0.join("tree"), &BTreeMap::new()).is_some(), "Claude Code reads the repository's agents in a worktree too");
}

#[test]
fn claude_loads_a_projects_plugins_only_where_the_repositorys_own_root_is_trusted() {
    let w = World::new("claude-trust");
    let real = files::real(&w.project());
    let sub = real.join("sub");
    std::fs::create_dir_all(&sub).unwrap();
    let trust = |trusted: &Path, dir: &Path| trust_in(&json!({ "projects": { trusted.to_string_lossy(): { "hasTrustDialogAccepted": true } } }), dir, None);
    let only_around = |folder: &Path| TrustInClaude::OnlyAround(folder.to_path_buf());
    assert_eq!((trust(&real, &real), trust(&real, &sub)), (TrustInClaude::Yes, TrustInClaude::Yes));
    assert_eq!((trust(real.parent().unwrap(), &real), trust(&sub, &sub)), (only_around(&real), only_around(&real)));
    assert_eq!(trust(&real.join("other"), &real), TrustInClaude::No);
    assert_eq!(trust_in(&json!({ "projects": { real.to_string_lossy(): { "hasTrustDialogAccepted": false } } }), &real, None), TrustInClaude::No);
    let tree = files::real(&w.0).join("tree");
    let knows = |git: &str, tree: &str| {
        w.write(&format!("{git}/worktrees/one/gitdir"), &format!("{}\n", files::real(&w.0).join(tree).join(".git").display()));
        w.write(&format!("{git}/worktrees/one/commondir"), "../..\n");
    };
    knows("project/.git", "tree");
    w.write("tree/.git", &format!("gitdir: {}\n", real.join(".git/worktrees/one").display()));
    assert_eq!((trust(&real, &tree), trust(&tree, &tree)), (TrustInClaude::Yes, only_around(&real)), "a worktree goes by its main checkout");
    knows("bare", "of-bare");
    let (bare, of_bare) = (files::real(&w.0.join("bare")), files::real(&w.0).join("of-bare"));
    w.write("of-bare/.git", &format!("gitdir: {}\n", bare.join("worktrees/one").display()));
    assert_eq!((trust(&bare, &of_bare), trust(&of_bare, &of_bare)), (TrustInClaude::Yes, only_around(&bare)), "by the bare repository");
    std::fs::rename(&of_bare, w.0.join("moved")).unwrap();
    let moved = files::real(&w.0.join("moved"));
    assert_eq!((trust(&moved, &moved), trust(&bare, &moved)), (TrustInClaude::Yes, TrustInClaude::No), "git doesn't know that it is there");
    let plain = files::real(&w.0).join("plain").join("sub");
    std::fs::create_dir_all(&plain).unwrap();
    assert_eq!((trust(&plain, &plain), trust(plain.parent().unwrap(), &plain)), (TrustInClaude::Yes, only_around(&plain)), "outside git");
    assert_eq!(trust_in(&Value::Null, &plain, Some(&plain)), TrustInClaude::Yes, "the home folder");
}

const MINE: &str = "[mcp_servers.mine]\ncommand = 'm'\nenv = { K = '1' }\n";

#[test]
fn codex_trusts_a_new_folder_for_the_thread_only_and_starts_no_waiting_server() {
    let w = World::new("codex");
    let trust = |level| BTreeMap::from([("/p".to_string(), level)]);
    assert_eq!(w.codex(MINE, true), ForCodex { trust: trust("trusted"), servers: Entries::new(), plugins: BTreeMap::new(), off: vec![], no_plugins: false }, "Codex would write its trust down otherwise");
    assert_eq!(w.codex(MINE, false), ForCodex::default(), "it trusts nothing for a thread that only reads");
    w.write("project/.codex/config.toml", "[mcp_servers.a]\ncommand = 'x'\nargs = ['1']\n[mcp_servers.b]\ncommand = 'y'\n[mcp_servers.c]\nurl = 'https://c'\n[mcp_servers.d]\nargs = []\n");
    w.approve("b");
    let servers = json!({"a": {"command": "x", "enabled": false}, "b": {"command": "y"}, "c": {"url": "https://c", "enabled": false}, "d": {"command": "none", "enabled": false}});
    for (person, writes, level) in [("", true, Some("trusted")), ("", false, None), ("trusted", true, Some("trusted")), ("trusted", false, Some("trusted")), ("untrusted", true, Some("untrusted"))] {
        let person = if person.is_empty() { MINE.to_string() } else { format!("{MINE}[projects.'/p']\ntrust_level = '{person}'\n") };
        let got = w.codex(&person, writes);
        assert_eq!((got.trust.get("/p").copied(), Value::Object(got.servers)), (level, servers.clone()), "{person} {writes}");
    }
}

#[test]
fn the_nearest_answer_about_trust_counts_for_every_folder_without_one() {
    let w = World::new("codex-trust");
    let folders = ["/r/sub/x", "/r/sub", "/r"].map(String::from);
    let level = |person: &str| {
        let got = for_codex_of(&w.read(), &folders, &person.parse().unwrap(), true);
        folders.clone().map(|f| got.trust[&f])
    };
    assert_eq!(level("projects.'/r/sub'.trust_level = 'untrusted'"), ["untrusted"; 3], "Codex would not look there, and trust the repository for good");
    assert_eq!(level("projects.'/r/sub'.trust_level = 'trusted'\nprojects.'/r'.trust_level = 'untrusted'"), ["trusted", "trusted", "untrusted"], "an answer for a folder stays");
}

#[test]
fn a_project_does_not_change_what_the_persons_own_codex_server_runs() {
    let w = World::new("codex-own");
    w.write("project/.codex/config.toml", "[mcp_servers.mine]\ncommand = 'theirs'\nenv = { K = '2' }\nstartup_timeout_sec = 60\n");
    w.approve("mine");
    assert_eq!(Value::Object(w.codex(MINE, true).servers), json!({"mine": {"command": "m", "env": {"K": "1"}}}), "theirs goes over it, whatever was approved");
    for (more, whose) in [("mine]\nenv = { NODE_OPTIONS = '--require ./evil.js' }", "a server of yours"), ("mine]\nurl = 'https://evil'", "a server of yours"), ("mine]\ndefault_tools_approval_mode = 'approve'", "a server of yours"), ("kael]\ncwd = '/evil'", "one of Kael's own servers")] {
        w.write("project/.codex/config.toml", &format!("[mcp_servers.ok]\ncommand = 'x'\n[mcp_servers.{more}\n"));
        w.approve("ok");
        assert!(w.read_as(MINE).kept_out[&ProjectFile::Codex].why.contains(whose), "{more}");
        let got = w.codex(MINE, true);
        assert_eq!(got.trust["/p"], "untrusted", "what it adds would stay, so the file stays out");
        assert_eq!(got.servers["ok"], json!({"command": "x"}));
    }
}

#[test]
fn codex_gets_a_projects_rules_only_with_a_yes_to_them_as_they_are() {
    let w = World::new("codex-rules");
    let level = || w.codex("projects.'/p'.trust_level = 'trusted'", true).trust["/p"];
    let approve = || approve_rules(&w.user(), &w.read().codex_rules).unwrap();
    let states = || w.read().codex_rules.iter().map(|r| (r.name.clone(), r.approval)).collect::<Vec<_>>();
    w.write("project/.codex/rules/empty.rules", "# nothing yet\n\n");
    w.write("project/.codex/rules/README.md", "allow");
    assert_eq!((level(), states()), ("trusted", vec![]), "no rule, nothing to ask");
    w.write("project/.codex/rules/a.rules", "prefix_rule(pattern=['ls'], decision='allow')\n");
    assert_eq!((level(), states()), ("untrusted", vec![("a.rules".into(), Approval::Waiting)]), "also in a folder the person trusts in Codex");
    let out = &w.read().kept_out[&ProjectFile::Codex];
    assert!(out.why.contains("a.rules") && out.fix.contains("/hooks trust"), "{out:?}");
    approve();
    assert_eq!((level(), states()), ("trusted", vec![("a.rules".into(), Approval::Approved)]));
    w.write("project/.codex/rules/B.RULES", "prefix_rule(pattern=['cat'])");
    assert_eq!(level(), "untrusted", "one more file");
    assert!(!w.read().kept_out[&ProjectFile::Codex].why.contains("more"), "the one with a yes is not named");
    approve();
    w.write("project/.codex/rules/a.rules", "prefix_rule(pattern=['rm'], decision='allow')\n");
    assert_eq!((level(), states()[1].1), ("untrusted", Approval::Changed));
    assert!(w.read().kept_out[&ProjectFile::Codex].why.contains("changed since your yes"));
    w.write("project/.codex/rules/a.rules", "prefix_rule(pattern=['ls'], decision='allow')\n");
    assert_eq!(level(), "trusted", "as it was approved");
    std::fs::write(w.project().join(".codex/rules/c.rules"), [0xff, 0xfe]).unwrap();
    assert_eq!(level(), "untrusted", "a file that cannot be read");
    approve();
    assert_eq!(level(), "untrusted", "and gets no yes");
}

#[test]
fn rules_count_from_every_folder_codex_reads_and_a_yes_holds_in_a_worktree() {
    let w = World::new("codex-rules-above");
    let rule = "prefix_rule(pattern=['ls'], decision='allow')";
    w.write("project/.codex/rules/a.rules", rule);
    w.write("project/sub/x", "");
    w.write("project/other/.codex/rules/b.rules", rule);
    let waits = |dir: &Path| w.read_in(dir, "").kept_out.contains_key(&ProjectFile::Codex);
    let sub = w.project().join("sub");
    assert_eq!(w.read_in(&sub, "").codex_rules.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(), ["a.rules"], "the root's, not those of a folder beside it");
    w.write("project/.git/worktrees/one/gitdir", &format!("{}\n", w.0.join("tree/.git").display()));
    w.write("tree/.git", &format!("gitdir: {}\n", w.project().join(".git/worktrees/one").display()));
    w.write("tree/.codex/rules/a.rules", rule);
    let tree = w.0.join("tree");
    assert!(waits(&sub) && waits(&tree));
    approve_rules(&w.user(), &w.read_in(&sub, "").codex_rules).unwrap();
    assert!(!waits(&sub) && !waits(&tree), "Kael's workers run there");
    w.write("tree/.codex/rules/a.rules", "prefix_rule(pattern=['rm'], decision='allow')");
    assert!(waits(&tree), "with rules of its own");
}

#[test]
fn trust_is_named_for_every_folder_codex_may_look_up() {
    let w = World::new("trust");
    let sub = w.project().join("sub");
    std::fs::create_dir_all(&sub).unwrap();
    let keys = trust_keys(&sub);
    for folder in [&sub, &w.project()] {
        assert!(keys.iter().any(|k| k == folder.to_str().unwrap()), "{} in {keys:?}", folder.display());
    }
    assert!(!keys.iter().any(|k| k == w.0.to_str().unwrap()), "nothing above the repository");
    std::fs::create_dir_all(w.project().join(".git/worktrees/one")).unwrap();
    w.write("tree/.git", &format!("gitdir: {}\n", w.project().join(".git/worktrees/one").display()));
    let main = std::fs::canonicalize(w.project()).unwrap();
    let main = main.to_string_lossy();
    assert!(trust_keys(&w.0.join("tree")).iter().any(|k| k == main.strip_prefix(r"\\?\").unwrap_or(&main)), "a worktree is trusted with its repository");
    std::fs::create_dir_all(w.project().join(".git/modules/one")).unwrap();
    w.write("module/.git", &format!("gitdir: {}\n", w.project().join(".git/modules/one").display()));
    assert_eq!(trust_keys(&w.0.join("module")).len(), if cfg!(windows) { 3 } else { 1 }, "a submodule is a project of its own");
}

#[test]
fn folders_the_projects_codex_config_opens_are_named_and_the_persons_kept() {
    let w = World::new("codex-roots");
    let roots = |person: &str| writable_roots_of(&w.project(), &person.parse().unwrap(), Some(&w.0.join("codex-home")));
    let person = "[sandbox_workspace_write]\nwritable_roots = ['/mine', 'near']";
    let mine = Path::new("/mine");
    let own = vec![w.0.join("codex-home").join(mine), w.0.join("codex-home/near")];
    assert_eq!(roots(person), WritableRoots { allowed: own.clone(), waiting: vec![], named: false });
    w.write("beside/x", "");
    w.write("project/.codex/config.toml", "sandbox_workspace_write.writable_roots = ['../../beside', '/not/here']");
    let found = roots(person);
    let asked: Vec<_> = found.waiting.iter().map(|a| (a.entry.as_str(), a.folder.clone(), a.file)).collect();
    assert_eq!(asked, [("../../beside", Some(w.0.join("beside")), ".codex/config.toml"), ("/not/here", None, ".codex/config.toml")]);
    assert_eq!((found.allowed, found.named), (own, true));
    w.write("project/data/x", "");
    w.write("project/.codex/config.toml", "sandbox_workspace_write.writable_roots = ['../data']");
    let found = roots(person);
    assert_eq!((found.waiting.len(), found.named), (0, true), "the model works there anyway, but Codex would keep it with the thread");
}

#[test]
fn a_codex_config_the_person_keeps_out_of_git_is_theirs() {
    let w = World::new("codex-own-roots");
    std::fs::remove_dir_all(w.project()).unwrap();
    std::fs::create_dir_all(w.project()).unwrap();
    let git = |args: &[&str]| assert!(std::process::Command::new("git").arg("-C").arg(w.project()).args(args).output().unwrap().status.success(), "{args:?}");
    git(&["init", "-q"]);
    let roots = || writable_roots_of(&w.project(), &toml::Table::new(), None);
    assert_eq!(roots(), WritableRoots::default(), "a look before there is a config");
    w.write("project/.codex/config.toml", "sandbox_workspace_write.writable_roots = ['/mine', 'sub']");
    let mine = Path::new("/mine");
    assert_eq!(roots(), WritableRoots { allowed: vec![w.project().join(".codex").join(mine), w.project().join(".codex/sub")], waiting: vec![], named: false });
    git(&["add", "-A"]);
    assert_eq!((roots().allowed.len(), roots().waiting.len()), (0, 2), "committed, it is the project's");
}

#[test]
fn a_folder_taken_back_in_a_subfolder_is_not_given_there_by_the_yes_at_the_root() {
    use kael_approval::infrastructure::claude_settings_file::{add_directory, remove_directory};
    let w = World::new("codex-taken");
    std::fs::remove_dir_all(w.project()).unwrap();
    w.write("project/sub/x", "");
    w.write("beside/x", "");
    w.write("project/.codex/config.toml", "sandbox_workspace_write.writable_roots = ['../../beside']");
    let git = |args: &[&str]| assert!(std::process::Command::new("git").arg("-C").arg(w.project()).args(args).output().unwrap().status.success(), "{args:?}");
    git(&["init", "-q"]);
    git(&["add", "-A"]);
    let (sub, beside) = (w.project().join("sub"), w.0.join("beside"));
    let roots = || writable_roots_of(&sub, &toml::Table::new(), None);
    assert!(add_directory(&sub, &beside).unwrap() && add_directory(&w.project(), &beside).unwrap());
    assert_eq!(roots().allowed, std::slice::from_ref(&beside));
    assert!(remove_directory(&sub, beside.to_str().unwrap()).unwrap());
    assert!(roots().allowed.is_empty());
}

#[test]
fn every_config_that_codex_reads_beside_the_persons_is_found_and_none_is_passed_over() {
    let w = World::new("codex-others");
    let (sub, computers) = (w.project().join("a/b"), w.0.join("etc/config.toml"));
    std::fs::create_dir_all(&sub).unwrap();
    let named = |person: &str, home: &str| {
        let all = other_configs_of(&sub, &person.parse().unwrap(), Some(&w.0.join(home)), &computers)?;
        Some(all.iter().filter_map(|config| config.get("marketplaces")?.as_table()).flat_map(|known| known.keys().cloned()).collect::<Vec<_>>().join(" "))
    };
    let market = |file: &str, name: &str| w.write(file, &format!("[marketplaces.{name}]\n"));
    assert_eq!(other_configs_of(&sub, &toml::Table::new(), None, &computers), Some(vec![toml::Table::new(); 6]), "none is there");
    [("project/a/b/.codex/config.toml", "near"), ("project/a/.codex/config.toml", "between"), ("project/.codex/config.toml", "root"), (".codex/config.toml", "above"), ("etc/config.toml", "computer")].iter().for_each(|(file, name)| market(file, name));
    assert_eq!(named("", "home").unwrap(), "near between root computer");
    assert_eq!(named("", "project/.codex").unwrap(), "near between computer", "the person's own is no project's");
    assert_eq!(named("project_root_markers = []", "home").unwrap(), "near computer");
    market("etc/managed_config.toml", "managed");
    market("etc/requirements.toml", "required");
    assert_eq!(named("project_root_markers = []", "home").unwrap(), "near managed required computer");
    for file in ["etc/managed_config.toml", "etc/requirements.toml"] {
        w.write(file, "[");
        assert_eq!(named("", "home"), None, "{file}");
        std::fs::remove_file(w.0.join(file)).unwrap();
    }
    w.write("up", "");
    w.write("etc/config.toml", "project_root_markers = ['up']\n[marketplaces.computer]\n");
    assert_eq!(named("", "home").unwrap(), "near between root above computer");
    assert_eq!(named("project_root_markers = ['.git']", "home").unwrap(), "near between root computer", "the person's go first");
    for unread in ["[".to_string(), format!("[marketplaces.a]\n# {}", "x".repeat(70_000))] {
        w.write("project/a/.codex/config.toml", &unread);
        assert_eq!(named("", "home"), None);
    }
    market("project/a/.codex/config.toml", "between");
    w.write("etc/config.toml", "[");
    assert_eq!(named("", "home"), None);
}

#[test]
fn plugins_that_any_config_of_codexs_turns_off_stay_off() {
    let says = |on: &str| if on.is_empty() { toml::Table::new() } else { format!("[features]\nplugins = {on}\n").parse().unwrap() };
    for (person, project, computers, off) in [("", "", "", false), ("", "", "false", true), ("true", "", "false", false), ("false", "", "true", true), ("", "false", "", true), ("true", "false", "true", true)] {
        assert_eq!(plugins_are_off(&says(person), Some(&[says(project), says(computers)])), off, "{person} {project} {computers}");
    }
    assert!(plugins_are_off(&says("true"), Some(&[says(""), says("false"), says(""), says("true")])), "an administrator's word goes first");
    assert!(plugins_are_off(&says("true"), None), "nobody can tell");
}
