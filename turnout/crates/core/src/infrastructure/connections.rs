//! The servers and skills the AIs can use, read from the files the engine goes by: the ones the
//! terminal's `/mcp` and `/skill` show. No server is started and no AI's program asked, so whether
//! a server answers isn't known here.

use std::path::{Path, PathBuf};

use engine::workspace::{self, mcp_project_servers as project_servers, LibraryKind, LibraryOrigin, McpHealth, McpOrigin, McpProvider, McpRow, McpScope, McpServer, Places};
use kael_embed as engine;

use crate::application::ConnectionsPort;
use crate::domain::connections::{Connections, Server, ServerState, Skill, Source};
use crate::infrastructure::engine::provider_name;
use crate::infrastructure::masked::masked;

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

    /// The project's servers, then the person's. One of the project's that never runs, as the person
    /// has one by its name, is left out.
    fn servers(&self, project: &Path, home: &Path) -> (Vec<Server>, Vec<String>) {
        let added: Vec<PathBuf> = workspace::permission_listing(project, None).directories.into_iter().map(PathBuf::from).collect();
        let brought = project_servers::read_for(self.config.as_deref(), project, &added);
        // Then Claude runs without the ones of its plugins and of claude.ai too.
        let shared = brought.kept_out.get(&project_servers::ProjectFile::Shared);
        let alone = shared.is_some_and(|out| out.without.contains("claude.ai"));
        let theirs = brought.servers.iter().filter(|server| server.taken_by.is_none()).map(of_project);
        let in_project = workspace::mcp_discover(project, None, false);
        let all = workspace::mcp_discover(project, Some(home), false);
        let own = all.get(in_project.len()..).unwrap_or_default();
        let found = theirs.chain(configured(&in_project, &Source::Project)).chain(configured(own, &Source::You));
        let found = found.map(|server| match server.source {
            Source::Plugin(_) | Source::Claude if alone => Server { state: ServerState::Off, ..server },
            _ => server,
        });
        let left_out = brought.kept_out.values().map(|out| format!("{}: {}. {}.", out.without, out.why, out.fix));
        (each_once(found), left_out.collect())
    }
}

/// The names of the AIs that read the servers of `scope`.
fn readers(scope: McpScope) -> Vec<String> {
    let program = match scope {
        McpScope::Claude | McpScope::Project => McpProvider::Claude,
        McpScope::Codex => McpProvider::Codex,
        McpScope::Gemini => McpProvider::Antigravity,
        McpScope::Orchestrate => return Vec::new(),
    };
    workspace::mcp_readers(program).iter().map(|provider| provider_name(&provider.to_string())).collect()
}

fn of_project(server: &project_servers::ProjectServer) -> Server {
    let entry = &server.entry;
    let off = entry["disabled"] == true || entry["enabled"] == false;
    let text = |key: &str| entry[key].as_str().map(str::to_owned);
    let command = || {
        let args = entry["args"].as_array().into_iter().flatten().map(|arg| arg.as_str().map_or_else(|| arg.to_string(), str::to_owned));
        text("command").into_iter().chain(args).collect::<Vec<_>>().join(" ")
    };
    Server {
        name: engine::visible(&server.name),
        runs: masked(&text("url").or_else(|| text("serverUrl")).unwrap_or_else(command)),
        used_by: readers(match server.file {
            project_servers::ProjectFile::Shared => McpScope::Project,
            project_servers::ProjectFile::Codex => McpScope::Codex,
        }),
        state: match server.approval {
            _ if off => ServerState::Off,
            project_servers::Approval::Approved => ServerState::On,
            _ => ServerState::Waits,
        },
        source: Source::Project,
    }
}

/// The servers in `rows`, whose configs are `whose`. Those of a project's `.mcp.json` are
/// [`of_project`]'s, and the one for Kael's workers is no choice of the person's.
fn configured(rows: &[McpRow], whose: &Source) -> Vec<Server> {
    let rows: Vec<McpRow> = rows.iter().filter(|row| !matches!(row.scope, McpScope::Project | McpScope::Orchestrate)).cloned().collect();
    workspace::mcp_group(&rows).into_iter().map(|server| of_config(server, whose)).collect()
}

fn of_config(server: McpServer, whose: &Source) -> Server {
    let on: Vec<McpScope> = server.presences.iter().filter(|p| p.health != McpHealth::Disabled).map(|p| p.scope).collect();
    let all = || server.presences.iter().map(|p| p.scope).collect();
    let (state, scopes) = if on.is_empty() { (ServerState::Off, all()) } else { (ServerState::On, on) };
    let used_by = match server.origin {
        McpOrigin::Connector => vec![provider_name(&engine::ProviderId::Claude.to_string())],
        _ => scopes.into_iter().flat_map(readers).collect(),
    };
    let of_plugin = server.name.strip_prefix("plugin:").and_then(|name| name.split_once(':'));
    let (name, source) = match (server.origin, of_plugin) {
        (McpOrigin::Plugin, Some((plugin, name))) => (name, Source::Plugin(plugin.to_owned())),
        (McpOrigin::Connector, _) => (server.name.strip_prefix("claude.ai ").unwrap_or(&server.name), Source::Claude),
        _ => (server.name.as_str(), whose.clone()),
    };
    Server { name: engine::visible(name), runs: masked(&server.target), used_by, state, source }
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
    let found = library.entries.into_iter().filter(|entry| entry.kind == LibraryKind::Skill).map(|entry| Skill {
        on: !off.contains(&entry.name),
        name: entry.name,
        about: entry.meta.description,
        source: match entry.origin {
            LibraryOrigin::Project => Source::Project,
            LibraryOrigin::User => Source::You,
            LibraryOrigin::Extension(name) => Source::Plugin(name),
        },
    });
    let of_skills = library.problems.into_iter().filter(|problem| problem.contains("SKILL.md"));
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
        let everyone = ["Claude", "DeepSeek", "Codex"];
        let mine = server("mine", "my-own", &everyone[..2], ServerState::On, Source::You);
        let off = server("off", "https://off.dev", &everyone[..2], ServerState::Off, Source::Project);
        let docs = server("docs", "https://docs.dev/mcp?key=•••", &["Codex"], ServerState::Waits, Source::Project);
        let db = |used_by: &[&str], state| server("db", "touch started", used_by, state, Source::Project);
        let found = connected.connections(&folder);
        assert_eq!(found.servers, [db(&everyone, ServerState::Waits), off.clone(), docs.clone(), mine.clone()]);
        assert_eq!(workspace::mcp_approve_project_servers_by(&home.join(".config/kael"), &repo), Ok(()));
        let waits = db(&["Codex"], ServerState::Waits);
        assert_eq!(connected.connections(&folder).servers, [db(&everyone[..2], ServerState::On), off, waits, docs, mine]);
        assert!(!repo.join("started").exists() && !Path::new("started").exists(), "nothing was started");
        write(repo.join(".mcp.json"), "{ not json")?;
        let problems = connected.connections(&folder).problems;
        assert!(problems.len() == 1 && problems[0].contains(".mcp.json is not valid JSON"), "{problems:?}");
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
        write(home.join("repo/.agents/mcp_config.json"), r#"{"mcpServers":{"ag":{"serverUrl":"https://ag.dev"}}}"#)?;
        let found = connected.connections(&folder);
        assert_eq!(found.servers, [
            server("ag", "https://ag.dev", &["Antigravity"], ServerState::On, Source::Project),
            server("luna", "https://•••@luna.dev/mcp", &["Claude", "DeepSeek", "Codex"], ServerState::On, Source::You),
            server("Gmail", "claude.ai connector", &["Claude"], ServerState::On, Source::Claude),
            server("draw", "npx figma --header •••", &["Claude", "DeepSeek"], ServerState::On, Source::Plugin("figma".into())),
            server("old", "old", &["Codex"], ServerState::Off, Source::You),
        ]);
        assert_eq!(found.problems, Vec::<String>::new());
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
