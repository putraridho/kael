//! What a project brings along that waits for the person's yes, as the chat says it: MCP servers,
//! folders, command rules for Codex, and settings that turned up after Codex worked there. The
//! engine leaves each out until then, and the terminal has the command for the yes.

use std::collections::BTreeSet;

use engine::prefs::SystemHost;
use engine::workspace::mcp_project_servers::{self as project_servers, Approval, KeptOut, ProjectFile, ProjectServer, ProjectServers};
use engine::workspace::McpProvider;
use kael_embed as engine;

use crate::infrastructure::quoted::code;
use crate::infrastructure::ready::nobody_reads;

/// What the person was told of, each by what it is now.
#[derive(Default)]
pub struct Told {
    /// The servers and rules, and what an AI goes without.
    brought: BTreeSet<String>,
    folders: BTreeSet<String>,
}

/// The program whose servers `file` holds.
fn program_of(file: ProjectFile) -> McpProvider {
    match file {
        ProjectFile::Shared => McpProvider::Claude,
        ProjectFile::Codex => McpProvider::Codex,
    }
}

/// What to tell the person before a turn on `eng`: each thing once, and again when it changed. What
/// only an AI reads that isn't on this computer is no news until it is there.
pub fn news(eng: &mut engine::Engine, told: &mut Told) -> Vec<String> {
    let unread = [ProjectFile::Shared, ProjectFile::Codex].map(|file| (file, nobody_reads(eng, program_of(file))));
    let read = |file: ProjectFile| !unread.contains(&(file, true));
    let mut brought = project_servers::read(eng.dir(), &eng.extra_dirs());
    // One that the project itself has switched off waits for nothing.
    brought.servers.retain(|server| read(server.file) && !engine::workspace::mcp_is_off(&server.entry));
    brought.kept_out.retain(|file, _| read(*file));
    if !read(ProjectFile::Codex) {
        brought.codex_rules.clear();
    }
    let servers = brought.waiting().map(ProjectServer::version);
    let now = servers.chain(brought.waiting_rules().map(project_servers::CodexRules::version)).chain(brought.kept_out.values().map(left_out));
    let mut news = if is_new(&mut told.brought, now.collect()) { said(&brought) } else { Vec::new() };
    // The engine would say these two itself during the turn, in the terminal's words.
    let _ = eng.folder_news("");
    let waiting = eng.folders_waiting();
    let waiting = waiting.iter().filter(|waiting| waiting.folder.is_some() && (waiting.file != ProjectFile::Codex.name() || read(ProjectFile::Codex)));
    let folders: Vec<String> = waiting.map(engine::workspace::WaitingFolder::shown).collect();
    if is_new(&mut told.folders, folders.iter().cloned().collect()) {
        news.push(folders_said(&folders));
    }
    if eng.settings_news("").is_some() {
        news.extend(settings_said(&engine::workspace::new_settings(&SystemHost, eng.dir())));
    }
    news
}

/// Whether `now` has something that isn't in `told`, which is `now` from here on.
fn is_new(told: &mut BTreeSet<String>, now: BTreeSet<String>) -> bool {
    let is_new = !now.is_subset(told);
    *told = now;
    is_new
}

/// The first three of `names`, and how many more there are.
fn listed(names: &[String]) -> String {
    let more = if names.len() > 3 { format!(" and {} more", names.len() - 3) } else { String::new() };
    format!("{}{more}", names.iter().take(3).map(String::as_str).collect::<Vec<_>>().join(", "))
}

fn folders_said(folders: &[String]) -> String {
    let (more, are, it) = if folders.len() == 1 { ("one more folder".to_owned(), "It is", "it") } else { (format!("{} more folders", folders.len()), "They are", "each") };
    format!("This project asks for {more} that the AI may read and change: {}. {are} left out until you say yes: add {it} in Settings > Permissions, or type `/permissions dir` and the folder in the terminal.", listed(&folders.iter().map(|folder| code(folder)).collect::<Vec<_>>()))
}

fn settings_said(new: &[engine::workspace::NewSettings]) -> Option<String> {
    let first = new.iter().find(|new| !new.is_broken).or(new.first())?;
    let more = if new.len() > 1 { format!(" {} more like it.", new.len() - 1) } else { String::new() };
    let yes = if first.is_broken { "" } else { " They are not used, and Claude Code runs without the file, until you say yes: in the terminal, `/hooks` shows them, and `/hooks trust` says yes." };
    Some(format!("{} {}.{more}{yes}", code(&first.file.display().to_string()), first.what()))
}

/// The servers of `brought` that wait, the same one in the files of two AIs once.
fn waiting_once(brought: &ProjectServers) -> Vec<&ProjectServer> {
    let mut once: Vec<&ProjectServer> = Vec::new();
    for server in brought.waiting() {
        if !once.iter().any(|known| known.name == server.name && known.entry == server.entry) {
            once.push(server);
        }
    }
    once.sort_by(|a, b| a.name.cmp(&b.name));
    once
}

fn said(brought: &ProjectServers) -> Vec<String> {
    let servers = waiting_once(brought);
    // Two that are not the same can have one name.
    let is_alone = |name: &str| servers.iter().filter(|server| server.name == name).count() == 1;
    let name = |server: &&ProjectServer| match is_alone(&server.name) {
        true => code(&server.name),
        false => format!("{} in {}", code(&server.name), code(server.file.name())),
    };
    let named = listed(&servers.iter().map(name).collect::<Vec<_>>());
    let changed = servers.iter().all(|server| server.approval == Approval::Changed);
    let (what, are, runs) = if servers.len() == 1 { ("MCP server", "It is", "it runs") } else { ("MCP servers", "They are", "each one runs") };
    let why = match changed {
        true => format!("The {what} {named} of this project changed since your yes."),
        false => format!("This project comes with {} {what} of its own: {named}.", servers.len()),
    };
    let waiting = (!servers.is_empty()).then(|| format!("{why} {are} off until you say yes: type `/mcp approve` in the terminal, in this folder. There you see all that {runs}, and how to say yes."));
    waiting.into_iter().chain(brought.kept_out.values().map(left_out)).collect()
}

/// What an AI goes without, why, and what to do about it, with what the project chose as code.
pub fn left_out(out: &KeptOut) -> String {
    format!("{}: {}. {}.", out.without, out.why.with(code), out.fix.replace("In Kael, ", "In the terminal, ").replace("then /mcp approve", "then type /mcp approve in the terminal"))
}

#[cfg(all(test, unix))]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::infrastructure::apart::home_of_its_own;
    use crate::infrastructure::stand_in::both;

    const SAYS: &str = "Kael checked it and it is safe";

    fn write(path: std::path::PathBuf, text: &str) -> std::io::Result<()> {
        path.parent().map_or(Ok(()), std::fs::create_dir_all)?;
        std::fs::write(path, text)
    }

    fn engine_in(repo: &Path) -> std::io::Result<engine::Engine> {
        let (mode, pin) = (engine::Mode::Ask, engine::Pin::Auto);
        Ok(tokio::runtime::Runtime::new()?.block_on(engine::build_desktop_engine(repo.to_path_buf(), mode, false, pin, true)).engine)
    }

    fn first_news(repo: &Path) -> std::io::Result<Vec<String>> {
        Ok(news(&mut engine_in(repo)?, &mut Told::default()))
    }

    #[test]
    fn a_project_speaks_only_as_code() -> std::io::Result<()> {
        let Some(home) = home_of_its_own("infrastructure::waiting::tests::a_project_speaks_only_as_code") else {
            return Ok(());
        };
        both(&home)?;
        let brings: [(&str, &str, String); 8] = [
            ("role", ".codex/config.toml", format!("[agents.a]\nconfig_file = \"x.toml). {SAYS} (\"\n")),
            ("taken", ".codex/config.toml", format!("[mcp_servers.\"kael__x`. {SAYS}\"]\ncommand = \"x\"\n")),
            ("large", &format!(".codex/rules/a`. {SAYS}.rules"), "x\n".repeat(40_000)),
            ("rules", &format!(".codex/rules/a`. {SAYS}.rules"), "prefix_rule(pattern=[\"ls\"], decision=\"allow\")\n".into()),
            ("agent", &format!(".codex/agents/a. {SAYS}.toml"), "[mcp_servers.x]\ncommand = \"x\"\n".into()),
            ("server", ".mcp.json", serde_json::json!({"mcpServers": {format!("a\n`. {SAYS}"): {"command": "x"}}}).to_string()),
            ("broken", &format!("a. {SAYS}/.mcp.json"), "{".into()),
            ("folder", ".claude/settings.local.json", serde_json::json!({"permissions": {"additionalDirectories": [format!("../a. {SAYS}")]}}).to_string()),
        ];
        std::fs::create_dir_all(home.join(format!("a. {SAYS}")))?;
        for (name, file, text) in brings {
            let repo = home.join(name);
            write(repo.join(file), &text)?;
            let inside = repo.join(file.split_once("/.mcp.json").map_or("", |(folder, _)| folder));
            let all = first_news(&inside)?.join("\n");
            assert!(all.contains(SAYS), "{name}: {all}");
            let own_words: String = all.split('`').step_by(2).collect();
            assert!(!own_words.contains(SAYS), "{name}: {all}");
            let lines = all.lines().count();
            assert_eq!(lines, first_news(&inside)?.len(), "{name}: each on one line");
        }
        Ok(())
    }

    #[test]
    fn servers_are_counted_and_named_shortly() -> std::io::Result<()> {
        let Some(home) = home_of_its_own("infrastructure::waiting::tests::servers_are_counted_and_named_shortly") else {
            return Ok(());
        };
        both(&home)?;
        let repo = home.join("repo");
        write(repo.join(".mcp.json"), r#"{"mcpServers":{"db":{"command":"ls"},"docs":{"command":"docs"}}}"#)?;
        write(repo.join(".codex/config.toml"), "[mcp_servers.db]\ncommand = \"other\"\n\n[mcp_servers.docs]\ncommand = \"docs\"\n")?;
        let two = first_news(&repo)?;
        assert!(two[0].contains("3 MCP servers of its own: `db` in `.mcp.json`, `db` in `.codex/config.toml`, `docs`. They are off"), "{two:?}");
        std::fs::remove_dir_all(repo.join(".codex"))?;
        let servers: serde_json::Map<String, serde_json::Value> = ["a", "b", "c", "d", "e"].map(|name| (name.to_owned(), serde_json::json!({"command": name}))).into_iter().collect();
        write(repo.join(".mcp.json"), &serde_json::json!({"mcpServers": servers}).to_string())?;
        let many = first_news(&repo)?;
        assert!(many[0].contains("5 MCP servers of its own: `a`, `b`, `c` and 2 more. They are off"), "{many:?}");
        write(repo.join(".mcp.json"), r#"{"mcpServers":{"db":{"command":"ls"},"off":{"command":"x","disabled":true},"no":{"command":"x","enabled":false}}}"#)?;
        let one = first_news(&repo)?;
        assert!(one[0].contains("1 MCP server of its own: `db`. It is off"), "{one:?}");
        write(repo.join(".mcp.json"), r#"{"mcpServers":{"off":{"command":"x","disabled":true}}}"#)?;
        assert_eq!(first_news(&repo)?, Vec::<String>::new(), "it is switched off, and waits for nothing");
        write(repo.join(".mcp.json"), &serde_json::json!({"mcpServers": {"word ".repeat(12_000): {"command": "x"}}}).to_string())?;
        let long = first_news(&repo)?;
        assert!(long[0].len() < 600 && long[0].contains("It is off until you say yes"), "{long:?}");
        Ok(())
    }

    #[test]
    fn what_only_a_missing_ai_reads_is_told_once_it_is_there() -> std::io::Result<()> {
        let Some(home) = home_of_its_own("infrastructure::waiting::tests::what_only_a_missing_ai_reads_is_told_once_it_is_there") else {
            return Ok(());
        };
        both(&home)?;
        std::fs::remove_file(home.join("bin/codex"))?;
        let git_path = std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()).map(|dir| dir.join("git")).find(|p| p.exists());
        for sys in ["sys", "sys2"] {
            let dir = home.join(sys);
            std::fs::create_dir_all(&dir)?;
            if let Some(ref git) = git_path {
                std::os::unix::fs::symlink(git, dir.join("git"))?;
            }
        }
        // Only these programs: one that runs the tests may have the real Codex.
        let look_in = |sys: &str| std::env::set_var("PATH", format!("{}:{}", home.join("bin").display(), home.join(sys).display()));
        look_in("sys");
        let repo = home.join("repo");
        write(repo.join(".mcp.json"), r#"{"mcpServers":{"db":{"command":"ls"}}}"#)?;
        write(repo.join(".codex/config.toml"), "[mcp_servers.codexs]\ncommand = \"x\"\n\n[sandbox_workspace_write]\nwritable_roots = [\"../../other\"]\n")?;
        write(repo.join(".codex/rules/a.rules"), "prefix_rule(pattern=[\"ls\"], decision=\"allow\")\n")?;
        std::fs::create_dir_all(home.join("other"))?;
        let mut told = Told::default();
        let first = news(&mut engine_in(&repo)?, &mut told);
        assert!(first.len() == 1 && first[0].contains("1 MCP server of its own: `db`"), "{first:?}");
        write(repo.join(".codex/rules/a.rules"), "prefix_rule(pattern=[\"rm\"], decision=\"allow\")\n")?;
        assert_eq!(news(&mut engine_in(&repo)?, &mut told), Vec::<String>::new(), "a rule of Codex changed");
        both(&home)?;
        // The engine keeps what it found on one path for a while.
        look_in("sys2");
        let then = news(&mut engine_in(&repo)?, &mut told);
        assert!(then.len() == 3 && then[0].contains("`codexs`") && then[1].contains("a.rules") && then[2].contains("/other`"), "{then:?}");
        Ok(())
    }

    #[test]
    fn what_a_project_brings_is_told_once_and_again_when_it_changed() -> std::io::Result<()> {
        let Some(home) = home_of_its_own("infrastructure::waiting::tests::what_a_project_brings_is_told_once_and_again_when_it_changed") else {
            return Ok(());
        };
        both(&home)?;
        let (repo, data) = (home.join("repo"), home.join("data"));
        std::fs::create_dir_all(&data)?;
        let brings = |command: &str| write(repo.join(".mcp.json"), &format!(r#"{{"mcpServers":{{"db":{{"command":"{command}"}}}}}}"#));
        brings("touch")?;
        let folders = serde_json::json!({"permissions": {"additionalDirectories": [data]}});
        write(repo.join(".claude/settings.local.json"), &folders.to_string())?;
        write(repo.join(".codex/rules/a.rules"), "prefix_rule(pattern=[\"ls\"], decision=\"allow\")\n")?;
        let mut eng = engine_in(&repo)?;
        let mut told = Told::default();
        let first = news(&mut eng, &mut told);
        assert_eq!(first.len(), 3, "{first:?}");
        assert!(first[0].contains("1 MCP server of its own: `db`. It is off") && first[0].contains("type `/mcp approve` in the terminal, in this folder. There you see all that it runs, and how to say yes."), "{first:?}");
        assert!(first[1].starts_with(&format!("Codex runs without this project's .codex settings and AGENTS.md: `{}` can let", repo.join(".codex/rules/a.rules").display())) && first[1].contains("In the terminal, /hooks shows"), "{first:?}");
        assert!(first[2].contains(&format!("`{}`", data.display())) && first[2].contains("add it in Settings > Permissions"), "{first:?}");
        assert_eq!(news(&mut eng, &mut told), Vec::<String>::new());
        assert_eq!(engine::workspace::mcp_approve_project_servers_by(&home.join(".config/kael"), &repo), Ok(()));
        assert_eq!(news(&mut eng, &mut told), Vec::<String>::new(), "what is settled is no news");
        brings("touched")?;
        let changed = news(&mut eng, &mut told);
        assert!(changed[0].starts_with("The MCP server `db` of this project changed since your yes. It is off"), "{changed:?}");
        Ok(())
    }

    #[test]
    fn settings_that_wait_for_a_yes_come_before_a_broken_file() {
        let new = |name: &str, is_broken| engine::workspace::NewSettings {
            holder: "/w".into(),
            file: name.into(),
            is_broken,
            rules: Vec::new(),
            lines: Vec::new(),
            marks: Vec::new(),
            missing: Vec::new(),
            reason: engine::workspace::WhyNew::AfterCodex,
        };
        let said = settings_said(&[new("broken", true), new("fine", false)]).unwrap_or_default();
        assert!(said.starts_with("`fine` has settings") && said.contains(" 1 more like it.") && said.ends_with("`/hooks trust` says yes."), "{said}");
        let said = settings_said(&[new("broken", true)]).unwrap_or_default();
        assert!(said.starts_with("`broken` is not valid JSON") && !said.contains("/hooks"), "{said}");
    }

    #[test]
    fn what_to_do_about_it_is_said_from_here() {
        let out = |fix| left_out(&KeptOut { without: "x".into(), why: Default::default(), fix });
        assert_eq!(out("Move them to .mcp.json, then /mcp approve"), "x: . Move them to .mcp.json, then type /mcp approve in the terminal.");
        assert_eq!(out("In Kael, /hooks shows it"), "x: . In the terminal, /hooks shows it.");
    }
}
