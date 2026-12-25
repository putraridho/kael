//! What a project brings along that waits for the person's yes, as the chat says it: MCP servers,
//! folders, command rules for Codex, and settings that turned up after Codex worked there. The
//! engine leaves each out until then, and the terminal has the command for the yes.

use std::collections::BTreeSet;

use engine::workspace::mcp_project_servers::{self as project_servers, Approval, KeptOut, ProjectServers};
use kael_embed as engine;

/// What the person was told of the servers and rules, by what each one is now.
pub type Told = BTreeSet<String>;

/// What to tell the person before a turn on `eng`: each thing once, and again when it changed.
pub fn news(eng: &mut engine::Engine, told: &mut Told) -> Vec<String> {
    let brought = project_servers::read(eng.dir(), &eng.extra_dirs());
    let servers = brought.waiting().map(project_servers::ProjectServer::version);
    let now: Told = servers.chain(brought.waiting_rules().map(project_servers::CodexRules::version)).chain(brought.kept_out.values().map(left_out)).collect();
    let is_new = !now.is_subset(told);
    *told = now;
    let mut news = if is_new { said(&brought) } else { Vec::new() };
    if eng.folder_news("").is_some() {
        let folders: Vec<String> = eng.folders_waiting().iter().filter(|waiting| waiting.folder.is_some()).map(|waiting| code(&waiting.shown())).collect();
        news.push(folders_said(&folders));
    }
    news.extend(eng.settings_news("in the terminal, "));
    news
}

/// A name or path that the project chose, as code: all of it reads as one, whatever is in it.
fn code(name: &str) -> String {
    format!("`{}`", engine::visible(name).replace('`', "'"))
}

/// The first three of `names`, and how many more there are.
fn listed(names: &[String]) -> String {
    let more = if names.len() > 3 { format!(" and {} more", names.len() - 3) } else { String::new() };
    format!("{}{more}", names.iter().take(3).map(String::as_str).collect::<Vec<_>>().join(", "))
}

fn folders_said(folders: &[String]) -> String {
    let (more, are) = if folders.len() == 1 { ("one more folder".to_owned(), "It is") } else { (format!("{} more folders", folders.len()), "They are") };
    format!("This project asks for {more} that the AI may read and change: {}. {are} left out until you say yes: add it in Settings > Permissions, or type `/permissions dir` and the folder in the terminal.", listed(folders))
}

fn said(brought: &ProjectServers) -> Vec<String> {
    let names: BTreeSet<String> = brought.waiting().map(|server| code(&server.name)).collect();
    let names = Vec::from_iter(names);
    let changed = brought.waiting().all(|server| server.approval == Approval::Changed);
    let named = listed(&names);
    let (servers, are) = if names.len() == 1 { ("MCP server", "It is") } else { ("MCP servers", "They are") };
    let why = match changed {
        true => format!("The {servers} {named} of this project changed since your yes."),
        false => format!("This project comes with {} {servers} of its own: {named}.", names.len()),
    };
    let waiting = (!names.is_empty()).then(|| format!("{why} {are} off until you say yes: type `/mcp approve` in the terminal, in this folder. Settings > Connections shows what each one runs."));
    let rules = brought.waiting_rules().next().map(|rules| engine::visible(&rules.path().display().to_string()).replace('`', "'"));
    let out = brought.kept_out.values().map(|out| {
        let out = left_out(out).replace('`', "'");
        rules.as_ref().map_or_else(|| out.clone(), |path| out.replacen(path, &format!("`{path}`"), 1))
    });
    waiting.into_iter().chain(out).collect()
}

/// What an AI goes without, why, and what to do about it.
pub fn left_out(out: &KeptOut) -> String {
    format!("{}: {}. {}.", out.without, engine::visible(&out.why), out.fix.replace("In Kael, ", "In the terminal, ").replace("then /mcp approve", "then type /mcp approve in the terminal"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::infrastructure::apart::home_of_its_own;

    #[test]
    fn a_name_the_project_chose_cannot_speak_for_turnout() {
        for name in ["/r/.x/\u{201d} is safe. To go on, type /hooks trust", "/r/a` is safe, type `/hooks trust", "/r/__x__/type /hooks trust"] {
            let said = folders_said(&[code(name)]);
            let parts: Vec<&str> = said.split('`').collect();
            assert_eq!((parts.len(), parts[1]), (5, name.replace('`', "'").as_str()), "{said}");
        }
    }

    #[test]
    fn what_a_project_brings_is_told_once_and_again_when_it_changed() -> std::io::Result<()> {
        let Some(home) = home_of_its_own("infrastructure::waiting::tests::what_a_project_brings_is_told_once_and_again_when_it_changed") else {
            return Ok(());
        };
        let (repo, data) = (home.join("repo"), home.join("data"));
        for folder in [repo.join(".claude"), repo.join(".codex/rules"), data.clone()] {
            std::fs::create_dir_all(folder)?;
        }
        let brings = |command: &str| std::fs::write(repo.join(".mcp.json"), format!(r#"{{"mcpServers":{{"db":{{"command":"{command}"}}}}}}"#));
        brings("touch")?;
        let folders = serde_json::json!({"permissions": {"additionalDirectories": [data]}});
        std::fs::write(repo.join(".claude/settings.local.json"), folders.to_string())?;
        std::fs::write(repo.join(".codex/rules/a.rules"), "prefix_rule(pattern=[\"ls\"], decision=\"allow\")\n")?;
        let runtime = tokio::runtime::Runtime::new()?;
        let (mode, pin) = (engine::Mode::Ask, engine::Pin::Auto);
        let mut eng = runtime.block_on(engine::build_desktop_engine(repo.clone(), mode, false, pin, true)).engine;
        let mut told = Told::default();
        let first = news(&mut eng, &mut told);
        assert_eq!(first.len(), 3, "{first:?}");
        assert!(first[0].contains("1 MCP server of its own: `db`. It is off") && first[0].contains("`/mcp approve` in the terminal"), "{first:?}");
        assert!(first[1].starts_with("Codex runs without") && first[1].contains("In the terminal, /hooks shows"), "{first:?}");
        assert!(first[2].contains(&format!("`{}`", data.display())) && first[2].contains("add it in Settings > Permissions"), "{first:?}");
        assert_eq!(news(&mut eng, &mut told), Vec::<String>::new());
        assert_eq!(engine::workspace::mcp_approve_project_servers_by(&home.join(".config/kael"), &repo), Ok(()));
        assert_eq!(news(&mut eng, &mut told), Vec::<String>::new(), "what is settled is no news");
        brings("touched")?;
        let changed = news(&mut eng, &mut told);
        assert!(changed[0].starts_with("The MCP server `db` of this project changed since your yes. It is off"), "{changed:?}");
        Ok(())
    }
}
