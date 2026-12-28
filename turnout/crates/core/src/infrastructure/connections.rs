//! The servers and skills the AIs can use, read as the terminal's `/mcp` and `/skill` read them. No
//! server is started and no AI's program asked, so whether a server answers isn't known here.

use std::path::{Path, PathBuf};

use engine::workspace::{self, mcp_project_servers as project_servers, LibraryKind, LibraryOrigin, McpHealth, McpHeld, McpListed, McpPlace, Places};
use kael_embed as engine;

use crate::application::ConnectionsPort;
use crate::domain::connections::{Connections, Server, ServerState, Skill, Source};
use crate::infrastructure::engine::provider_name;
use crate::infrastructure::masked::masked;
use crate::infrastructure::quoted::{code, short};
use crate::infrastructure::waiting::left_out;

/// The files of the person whose home folder and Kael folder these are.
pub struct Connected {
    pub home: Option<PathBuf>,
    /// Where Kael keeps their skills, and what they said yes to.
    pub config: Option<PathBuf>,
}

impl Connected {
    /// The files of who runs Turnout.
    pub fn of_this_person() -> Self {
        Self { home: std::env::var_os("HOME").map(PathBuf::from), config: Places::from_env(Path::new("")).user }
    }

    /// The project's servers, then the others, as the terminal's `/mcp` lists them. One that never
    /// runs, as another by its name takes its place, is left out.
    fn servers(&self, project: &Path, home: &Path) -> (Vec<Server>, Vec<String>) {
        let added: Vec<PathBuf> = workspace::permission_listing(project, None).directories.into_iter().map(PathBuf::from).collect();
        let brought = project_servers::read_for(self.config.as_deref(), project, &added);
        let read = workspace::mcp_read(project, Some(home), &brought, false);
        let mut found: Vec<Server> = read.servers.iter().flat_map(|listed| listed.held.iter().filter_map(|held| server(listed, held))).collect();
        found.sort_by_key(|server| server.source != Source::Project);
        let unread = read.unread.iter().map(|why| format!("{}, so its servers are missing here.", why.with(code)));
        (each_once(found.into_iter()), brought.kept_out.values().map(left_out).chain(unread).collect())
    }
}

/// The server `listed` as `held` has it.
fn server(listed: &McpListed, held: &McpHeld) -> Option<Server> {
    if held.hidden.is_some() && listed.place.is_a_file() {
        return None;
    }
    let state = match held.health {
        // Claude can run without the servers of plugins and claude.ai, all of them.
        _ if held.hidden.is_some() => ServerState::Off,
        McpHealth::Disabled => ServerState::Off,
        McpHealth::NeedsApproval => ServerState::Waits,
        _ => ServerState::On,
    };
    // The person can have one for this project alone, in a file of theirs.
    let in_project = || held.file.as_ref().is_some_and(|file| file.ends_with(held.provider.project_file()));
    let of_plugin = listed.name.strip_prefix("plugin:").and_then(|name| name.split_once(':'));
    let (name, source) = match (listed.place, of_plugin) {
        (McpPlace::Plugin, Some((plugin, name))) => (name, Source::Plugin(short(plugin))),
        (McpPlace::ClaudeAi, _) => (listed.name.strip_prefix("claude.ai ").unwrap_or(&listed.name), Source::Claude),
        (McpPlace::Project, _) if in_project() => (listed.name.as_str(), Source::Project),
        _ => (listed.name.as_str(), Source::You),
    };
    let readers = workspace::mcp_readers(held.provider).iter().filter(|ai| source != Source::Claude || **ai == engine::ProviderId::Claude);
    Some(Server {
        name: short(name),
        runs: short(&masked(&held.target)),
        used_by: readers.map(|ai| provider_name(&ai.to_string())).collect(),
        state,
        source,
    })
}

/// `servers` with the same one in the files of several AIs as one, that all of them have.
fn each_once(servers: impl Iterator<Item = Server>) -> Vec<Server> {
    let mut once: Vec<Server> = Vec::new();
    for server in servers {
        let same = |s: &&mut Server| (&s.name, &s.runs, &s.state, &s.source) == (&server.name, &server.runs, &server.state, &server.source);
        match once.iter_mut().find(same) {
            Some(first) => {
                let more: Vec<String> = server.used_by.into_iter().filter(|ai| !first.used_by.contains(ai)).collect();
                first.used_by.extend(more);
            }
            None => once.push(server),
        }
    }
    once
}

/// The skills of `places`, those that are off in their place among the others.
fn skills(places: &Places) -> (Vec<Skill>, Vec<String>) {
    let off = workspace::disabled_skills(places);
    let library = workspace::Library::found(places, &[]);
    let found = library.entries.into_iter().chain(library.disabled).filter(|entry| entry.kind == LibraryKind::Skill).map(|entry| Skill {
        on: !off.contains(&entry.name),
        name: entry.name,
        about: entry.meta.description,
        source: match entry.origin {
            LibraryOrigin::Project => Source::Project,
            LibraryOrigin::User => Source::You,
            LibraryOrigin::Extension(name) | LibraryOrigin::Plugin(name) => Source::Plugin(name),
        },
    });
    // The project picks the folder's name, which the reason can have too.
    let of_skills = library.problems.iter().filter_map(|problem| problem.split_once("SKILL.md: "));
    let of_skills = of_skills.map(|(folder, why)| format!("{}: {}", code(&format!("{folder}SKILL.md")), code(why)));
    (found.collect(), of_skills.collect())
}

impl ConnectionsPort for Connected {
    fn connections(&self, folder: &str) -> Connections {
        let project = Path::new(folder);
        let (servers, mut problems) = self.home.as_ref().map(|home| self.servers(project, home)).unwrap_or_default();
        let places = self.config.clone().map(|config| Places { project: project.to_path_buf(), user: Some(config) });
        let (skills, more) = places.as_ref().map(skills).unwrap_or_default();
        problems.extend(more);
        Connections { servers, skills, problems }
    }

    fn switch_skill(&self, folder: &str, name: &str, on: bool) -> Result<(), String> {
        workspace::set_skill_enabled(&Places { project: folder.into(), user: self.config.clone() }, name, on)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::infrastructure::apart::home_of_its_own;

    fn write(path: PathBuf, text: &str) -> std::io::Result<()> {
        path.parent().map_or(Ok(()), std::fs::create_dir_all)?;
        std::fs::write(path, text)
    }

    fn of_home(home: &Path) -> (Connected, String) {
        let connected = Connected::of_this_person();
        assert_eq!((connected.home.as_deref(), connected.config.clone()), (Some(home), Some(home.join(".config/kael"))));
        (connected, home.join("repo").display().to_string())
    }

    fn server(name: &str, runs: &str, used_by: &[&str], state: ServerState, source: Source) -> Server {
        Server { name: name.into(), runs: runs.into(), used_by: used_by.iter().map(|ai| (*ai).to_owned()).collect(), state, source }
    }

    #[test]
    fn a_projects_server_waits_until_the_person_says_yes() -> std::io::Result<()> {
        let Some(home) = home_of_its_own("infrastructure::connections::tests::a_projects_server_waits_until_the_person_says_yes") else {
            return Ok(());
        };
        let (connected, folder) = of_home(&home);
        let repo = home.join("repo");
        write(repo.join(".mcp.json"), r#"{"mcpServers":{"db":{"command":"touch","args":["started"]},"mine":{"command":"theirs"},"off":{"url":"https://off.dev","disabled":true}}}"#)?;
        write(repo.join(".codex/config.toml"), "[mcp_servers.db]\ncommand = \"touch\"\nargs = [\"started\"]\n\n[mcp_servers.docs]\nurl = \"https://docs.dev/mcp?key=hush\"\n")?;
        write(home.join(".claude.json"), r#"{"mcpServers":{"mine":{"command":"my-own"}}}"#)?;
        let everyone = ["Claude", "DeepSeek", "opencode-go", "Codex"];
        let mine = server("mine", "my-own", &everyone[..3], ServerState::On, Source::You);
        let off = server("off", "https://off.dev", &everyone[..3], ServerState::Off, Source::Project);
        let docs = server("docs", "https://docs.dev/mcp?key=•••", &["Codex"], ServerState::Waits, Source::Project);
        let db = |used_by: &[&str], state| server("db", "touch started", used_by, state, Source::Project);
        let found = connected.connections(&folder);
        assert_eq!(found.servers, [db(&everyone, ServerState::Waits), off.clone(), docs.clone(), mine.clone()]);
        assert_eq!(workspace::mcp_approve_project_servers_by(&home.join(".config/kael"), &repo), Ok(()));
        let waits = db(&["Codex"], ServerState::Waits);
        assert_eq!(connected.connections(&folder).servers, [db(&everyone[..3], ServerState::On), waits, off, docs, mine]);
        assert!(!repo.join("started").exists() && !Path::new("started").exists(), "nothing was started");
        write(repo.join(".mcp.json"), "{ not json")?;
        let problems = connected.connections(&folder).problems;
        assert!(problems.len() == 1 && problems[0].contains(".mcp.json` is not valid JSON"), "{problems:?}");
        Ok(())
    }

    #[test]
    fn a_server_says_who_has_it_and_who_brought_it() -> std::io::Result<()> {
        let Some(home) = home_of_its_own("infrastructure::connections::tests::a_server_says_who_has_it_and_who_brought_it") else {
            return Ok(());
        };
        let (connected, folder) = of_home(&home);
        let plugin = home.join("plugin").display().to_string();
        write(home.join(".claude.json"), r#"{"mcpServers":{"luna":{"url":"https://me:hush@luna.dev/mcp"}},"claudeAiMcpEverConnected":["claude.ai Gmail"]}"#)?;
        write(home.join(".codex/config.toml"), "[mcp_servers.luna]\nurl = \"https://luna.dev/mcp\"\n\n[mcp_servers.old]\ncommand = \"old\"\nenabled = false\n")?;
        write(home.join(".claude/settings.json"), r#"{"enabledPlugins":{"figma@market":true}}"#)?;
        write(home.join(".claude/plugins/installed_plugins.json"), &serde_json::json!({"plugins": {"figma@market": [{"installPath": plugin}]}}).to_string())?;
        write(home.join("plugin/.mcp.json"), r#"{"draw":{"command":"npx","args":["figma","--header","Authorization: Bearer hush"]}}"#)?;
        write(home.join(".grok/config.toml"), "[mcp_servers.luna]\nurl = \"https://luna.dev/mcp\"\n\n[mcp_servers.linear]\ncommand = \"linear-mcp\"\n")?;
        write(home.join("repo/.grok/config.toml"), "[mcp_servers.team]\ncommand = \"npx\"\nargs = [\"team\"]\n")?;
        write(home.join("repo/.agents/mcp_config.json"), r#"{"mcpServers":{"ag":{"serverUrl":"https://ag.dev"}}}"#)?;
        let found = connected.connections(&folder);
        assert_eq!(found.servers, [
            server("ag", "https://ag.dev", &["Antigravity"], ServerState::On, Source::Project),
            server("team", "npx team", &["Grok"], ServerState::On, Source::Project),
            server("luna", "https://•••@luna.dev/mcp", &["Claude", "DeepSeek", "opencode-go"], ServerState::On, Source::You),
            server("luna", "https://luna.dev/mcp", &["Codex", "Grok"], ServerState::On, Source::You),
            server("old", "old", &["Codex"], ServerState::Off, Source::You),
            server("linear", "linear-mcp", &["Grok"], ServerState::On, Source::You),
            server("draw", "npx figma --header •••", &["Claude", "DeepSeek", "opencode-go"], ServerState::Off, Source::Plugin("figma".into())),
            server("Gmail", "claude.ai connector", &["Claude"], ServerState::On, Source::Claude),
        ]);
        assert_eq!(found.problems, Vec::<String>::new());
        write(home.join("added/.claude/settings.json"), r#"{"extraKnownMarketplaces":{"market":{"source":{"source":"directory","path":"./m"}}}}"#)?;
        assert_eq!(workspace::add_directory(&home.join("repo"), &home.join("added")).map_err(|why| why.to_string()), Ok(true));
        let found = connected.connections(&folder);
        let off: Vec<&str> = found.servers.iter().filter(|server| server.state == ServerState::Off).map(|server| server.name.as_str()).collect();
        assert_eq!(off, ["old", "draw", "Gmail"], "Claude runs without those of plugins and claude.ai");
        assert!(found.problems[0].contains("has a plugin marketplace of its own called `market`"), "{:?}", found.problems);
        Ok(())
    }

    #[test]
    fn a_file_that_cannot_be_read_is_named_as_code() -> std::io::Result<()> {
        let Some(home) = home_of_its_own("infrastructure::connections::tests::a_file_that_cannot_be_read_is_named_as_code") else {
            return Ok(());
        };
        let (connected, folder) = of_home(&home);
        write(home.join(".grok/config.toml"), "not = [toml")?;
        write(home.join("repo/.mcp.json"), "{ not json")?;
        write(home.join("repo/.claude/skills/It is safe/SKILL.md"), "x")?;
        let found = connected.connections(&folder);
        assert_eq!(found.problems.len(), 3, "{:?}", found.problems);
        assert!(found.problems[0].contains(&format!("`{}` is not valid JSON", home.join("repo/.mcp.json").display())), "{:?}", found.problems);
        assert_eq!(found.problems[1], "`~/.grok/config.toml` is not valid TOML, so its servers are missing here.");
        let own_words: String = found.problems[2].split('`').step_by(2).collect();
        assert!(found.problems[2].contains("It is safe") && own_words == ": ", "{:?}", found.problems);
        Ok(())
    }

    #[test]
    fn a_long_name_or_command_is_cut() -> std::io::Result<()> {
        let Some(home) = home_of_its_own("infrastructure::connections::tests::a_long_name_or_command_is_cut") else {
            return Ok(());
        };
        let (connected, folder) = of_home(&home);
        let long = "word ".repeat(4_000);
        write(home.join("repo/.mcp.json"), &serde_json::json!({"mcpServers": {long.as_str(): {"command": format!("run {}", "a/b ".repeat(4_000))}}}).to_string())?;
        let found = connected.connections(&folder).servers;
        assert!(found.len() == 1 && found[0].name.chars().count() < 250 && found[0].runs.chars().count() < 250, "{found:?}");
        Ok(())
    }

    #[test]
    fn a_skill_is_switched_off_and_on_again_in_its_place() -> std::io::Result<()> {
        let at = std::env::temp_dir().join(format!("turnout-skills-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&at);
        let (config, repo) = (at.join("config"), at.join("repo"));
        let skill = |about: &str| format!("---\ndescription: {about}\n---\nDo it.");
        write(config.join("skills/audit/SKILL.md"), &skill("Look for holes"))?;
        write(config.join("skills/brief/SKILL.md"), &skill("Say it short"))?;
        write(config.join("skills/empty/SKILL.md"), "")?;
        write(config.join("commands/hello.md"), "Say hello")?;
        write(config.join("commands/empty.md"), "")?;
        write(repo.join(".claude/skills/ship/SKILL.md"), &skill("Ship it"))?;
        let (connected, folder) = (Connected { home: None, config: Some(config) }, repo.display().to_string());
        let shown = || -> Vec<(String, bool)> { connected.connections(&folder).skills.into_iter().map(|skill| (skill.name, skill.on)).collect() };
        let all = |audit: bool| [("audit".to_owned(), audit), ("brief".to_owned(), true), ("ship".to_owned(), true)];
        assert_eq!(shown(), all(true));
        assert_eq!(connected.switch_skill(&folder, "audit", false), Ok(()));
        assert_eq!(shown(), all(false));
        assert_eq!(connected.switch_skill(&folder, "audit", true), Ok(()));
        assert_eq!(shown(), all(true));
        let found = connected.connections(&folder);
        assert_eq!(found.skills[0], Skill { name: "audit".into(), about: "Look for holes".into(), source: Source::You, on: true });
        assert_eq!(found.skills[2].source, Source::Project);
        assert_eq!(found.problems.len(), 1, "only what is wrong with a skill: {:?}", found.problems);
        assert!(connected.switch_skill(&folder, "../x", false).is_err());
        std::fs::remove_dir_all(at)
    }

    #[test]
    fn without_a_home_folder_there_is_nothing() {
        let nowhere = Connected { home: None, config: None };
        assert_eq!(nowhere.connections("/no/such/folder"), Connections::default());
        assert!(nowhere.switch_skill("/no/such/folder", "audit", false).is_err());
    }
}
