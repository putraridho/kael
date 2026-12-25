//! The files that a server goes to, and whether Kael can change them.

use std::path::{Path, PathBuf};

use super::toml_tables;
use crate::infrastructure::codex::codex_plan::codex_home;
use crate::infrastructure::grok::grok_cli::key_home::real_home;
use crate::infrastructure::json_file::Json;
use crate::infrastructure::mcp_list::{shown_file, Provider};
use crate::infrastructure::mcp_new_server::without_comments;
use crate::infrastructure::mcp_project_servers::{claude_config_file, settings_text};

fn variable(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|value| !value.is_empty())
}

/// The file that `provider` reads the person's own servers from.
pub(in crate::infrastructure) fn own_file(provider: Provider) -> Option<PathBuf> {
    let home = variable("HOME").map(PathBuf::from);
    match provider {
        Provider::Claude => claude_config_file(),
        Provider::Codex => codex_home().map(|home| home.join("config.toml")),
        Provider::Antigravity => home.map(|home| home.join(".gemini/config/mcp_config.json")),
        Provider::Grok => real_home(&variable, home.as_deref()).map(|home| home.join("config.toml")),
    }
}

/// Whether `a` and `b` are one file, which need not be there yet.
pub(in crate::infrastructure) fn same_file(a: &Path, b: &Path) -> bool {
    fn real(path: &Path) -> PathBuf {
        path.canonicalize().unwrap_or_else(|_| match (path.parent(), path.file_name()) {
            (Some(folder), Some(name)) => real(folder).join(name),
            _ => path.into(),
        })
    }
    let whole = |path: &Path| std::path::absolute(path).map_or_else(|_| path.into(), |path| real(&path));
    whole(a) == whole(b)
}

/// Why Kael can't change `file`, which `provider` reads and is the project's or the person's
/// `own`. Claude's are left to its command.
pub(in crate::infrastructure) fn by_hand(provider: Provider, file: &Path, own: bool) -> Option<String> {
    let said = |why: &str| Some(format!("{} {why}", file.display()));
    if provider == Provider::Claude {
        return None;
    }
    let text = match settings_text(file, own) {
        Ok(text) => text.filter(|text| !text.trim().is_empty())?,
        Err(why) => return Some(why),
    };
    let as_json = |text: &str| serde_json::from_str::<Json>(text);
    match provider {
        Provider::Antigravity => match (as_json(&text), as_json(&without_comments(&text))) {
            (Ok(_), _) => None,
            (_, Ok(_)) => said("has comments or a comma after the last item, which Kael can't keep: change it by hand"),
            (_, Err(why)) => said(&format!("can't be changed: {why}")),
        },
        _ => text.parse::<toml::Table>().err().and_then(|_| said("is not valid TOML")),
    }
}

/// Grok keeps the names of the servers it has switched off in the person's settings `own`, and
/// one that was off before stays off: the settings with `name` on, when it is off in them.
pub(super) fn with_it_on(own: &Path, name: &str) -> Result<Option<String>, String> {
    let text = settings_text(own, true)?.unwrap_or_default();
    let on = toml_tables::without(&text, "disabled_mcp_servers", name).map_err(|why| format!("{}: {why}", own.display()))?;
    Ok((on != text).then_some(on))
}

/// `why` with `file` as the person would write it.
pub(super) fn shown(why: &str, file: &Path, dir: &Path) -> String {
    why.replacen(&file.display().to_string(), &shown_file(file, dir, variable("HOME").map(PathBuf::from).as_deref()), 1)
}
