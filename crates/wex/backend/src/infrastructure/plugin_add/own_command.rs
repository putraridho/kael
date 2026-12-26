//! The plugin commands of the AIs.

use std::path::Path;
use std::process::Command;
use std::sync::atomic::Ordering;
use std::time::Duration;

use kael_shared::infrastructure::env_file;
use serde_json::Value;

use super::marketplaces::known_as;
use super::{is_antigravitys, Offer, Origin, Repo, Source, Stop, ToAdd, FROM_MARKETPLACES, STOPPED};
use crate::infrastructure::mcp_health_check::run_command;
use crate::infrastructure::mcp_list::Provider;
use crate::infrastructure::mcp_project_servers::outside;
use crate::infrastructure::plugin_list::Sources;

/// Claude Code gives a clone two minutes, and an npm install one.
const TIMEOUT: Duration = Duration::from_secs(240);
const JSON: &str = "--json";
/// FOUND with claude 2.1.358 (2026-12-26): with it, it asks nothing.
const KEEPS_DATA: &str = "--keep-data";

/// Run `<provider> plugin <words>`, which says what came of it as JSON. A Claude Code that is too
/// old for that says it in words. It runs outside the project in `dir`, because what it does is for all of
/// the person's projects.
fn run(dir: &Path, provider: Provider, words: &[&str], stop: &Stop) -> Result<(), String> {
    answer(dir, provider, words, TIMEOUT, stop).map(drop)
}

fn answer(dir: &Path, provider: Provider, words: &[&str], timeout: Duration, stop: &Stop) -> Result<String, String> {
    let dir = outside(dir).ok_or("there is no folder outside this project to run it in")?;
    let (variable, command) = provider.command();
    let bin = env_file::lookup(variable).unwrap_or_else(|| command.into());
    let once = |without: &[&str]| {
        let mut command = Command::new(&bin);
        command.arg("plugin").args(words.iter().chain(&[JSON]).filter(|word| !without.contains(word))).current_dir(&dir);
        run_command(command, None, timeout, stop, |_| {})
    };
    let mut unknown: Vec<&str> = if FROM_MARKETPLACES.contains(&provider) { Vec::new() } else { vec![JSON] };
    let done = loop {
        let done = once(&unknown);
        let new = [JSON, KEEPS_DATA].into_iter().find(|option| !unknown.contains(option) && done.as_ref().is_err_and(|failure| failure.why.contains("unknown option") && failure.why.contains(option)));
        match new {
            Some(option) => unknown.push(option),
            None => break done,
        }
    };
    done.map_err(|failure| {
        if stop.load(Ordering::Relaxed) {
            return STOPPED.into();
        }
        if ["unrecognized subcommand", "unexpected argument"].iter().any(|said| failure.why.contains(said)) {
            return format!("this {} is too old to have such commands for plugins. Update it first", provider.name());
        }
        let last = failure.partial.trim().lines().last().and_then(|line| serde_json::from_str::<Value>(line).ok());
        last.and_then(|said| said["message"].as_str().map(str::to_string)).unwrap_or(failure.why).trim_end_matches('.').to_string()
    })
}

/// How `provider` is told of the marketplace. An address for ssh stays one, because a private
/// repository can need it.
fn address(provider: Provider, origin: &Origin) -> Option<Vec<String>> {
    match origin {
        Origin::Folder(folder) => Some(vec![folder.to_str()?.into()]),
        Origin::Repo(repo @ Repo { url, at }) => Some(match (repo.github_name().filter(|_| url.starts_with("https:")), at) {
            (Some(name), None) => vec![name.into()],
            (Some(name), Some(at)) => vec![format!("{name}@{at}")],
            (None, None) => vec![url.clone()],
            (None, Some(at)) if provider == Provider::Codex => vec![url.clone(), "--ref".into(), at.clone()],
            (None, Some(at)) => vec![format!("{url}#{at}")],
        }),
        Origin::OnlyIn(_) => None,
    }
}

/// Have `provider` know the marketplace called `name`, as it is now. Codex installs from the copy
/// that it has, which can be an old one, and Claude Code gets a new one by itself only where its
/// settings let it, and not twice in a few seconds. When one can't, what it installs is compared all
/// the same.
/// <https://code.claude.com/docs/en/plugins/loading.md>
/// FOUND with codex 0.180.0 (2026-12-25) and claude 2.1.358 (2026-12-26).
pub fn know(from: &Sources, provider: Provider, name: &str, origin: &Origin, stop: &Stop) -> Result<(), String> {
    match known_as(from, provider, name) {
        Some(known) if known.is(origin) => {
            if matches!(origin, Origin::Repo(_)) {
                let _ = run(&from.dir, provider, &["marketplace", if provider == Provider::Codex { "upgrade" } else { "update" }, name], stop);
            }
            return Ok(());
        }
        Some(known) => return Err(format!("it has another marketplace called {name}{}. To use this one instead, run {} plugin marketplace remove {name}, which can also delete the plugins from there", known.shown().map(|from| format!(", from {from}")).unwrap_or_default(), provider.name())),
        None => {}
    }
    let address = address(provider, origin).ok_or_else(|| format!("it doesn't know the marketplace {name}"))?;
    let words = ["marketplace", "add"].into_iter().chain(address.iter().map(String::as_str)).collect::<Vec<_>>();
    run(&from.dir, provider, &words, stop)
}

/// The names of the marketplaces that Codex knows, OpenAI's too; `None` when it doesn't say.
pub(super) fn marketplaces_of_codex(dir: &Path) -> Option<Vec<String>> {
    const SOON: Duration = Duration::from_secs(5);
    let said = answer(dir, Provider::Codex, &["marketplace", "list"], SOON, &Stop::default()).ok()?;
    let said = serde_json::from_str::<Value>(&said).ok()?;
    Some(said["marketplaces"].as_array()?.iter().filter_map(|known| known["name"].as_str().map(str::to_string)).collect())
}

/// What Grok is told to get, as `owner/repo@branch#folder`, so that it can update the plugin later. One
/// that lies in the repository of its marketplace is read at a commit, which stays out of that.
/// FOUND with grok 1.0.116 (2026-12-26).
pub(super) fn for_grok(offer: &Offer, read_in: &Path) -> Result<String, String> {
    let Source::Repo { repo, folder } = &offer.source else {
        let folder = read_in.display().to_string();
        return if folder.contains('#') { Err("it can't be told of a folder with a # in its path".into()) } else { Ok(folder) };
    };
    let repo = match &offer.origin {
        Origin::Repo(its) if its.url == repo.url && offer.entry["source"].is_string() => its,
        _ => repo,
    };
    if let Some(odd) = repo.at.iter().chain(folder).find(|word| word.contains(['@', '#'])) {
        return Err(format!("it can't be told of {odd}, because of the @ or # in it"));
    }
    let name = repo.github_name().filter(|_| repo.url.starts_with("https:")).unwrap_or(&repo.url);
    let at = repo.at.iter().map(|at| format!("@{at}"));
    Ok(std::iter::once(name.to_string()).chain(at).chain(folder.iter().map(|folder| format!("#{folder}"))).collect())
}

/// What Grok says where a clone was stopped before. It clears that away, and the next one works.
/// FOUND with grok 1.0.116 (2026-12-26).
const LEFT_OVER: &str = "already exists and is not an empty directory";

/// `id`: what the provider calls the plugin. Antigravity gets the folder that was read, and makes a
/// plugin of its own of one that is Claude Code's.
/// <https://antigravity.google/docs/plugins>
pub fn install(dir: &Path, provider: Provider, id: &str, plugin: &ToAdd, stop: &Stop) -> Result<(), String> {
    match provider {
        Provider::Claude => run(dir, provider, &["install", id, "--scope", "user"], stop),
        Provider::Codex => run(dir, provider, &["add", id], stop),
        Provider::Grok => {
            let from = for_grok(&plugin.offer, &plugin.folder)?;
            let go = || run(dir, provider, &["install", &from, "--trust"], stop);
            go().or_else(|why| if why.contains(LEFT_OVER) { go() } else { Err(why) })
        }
        Provider::Antigravity => run(dir, provider, &[if is_antigravitys(&plugin.folder) { "install" } else { "import" }, &plugin.folder.display().to_string()], stop),
    }
}

/// Have the provider get the newest version of the plugin `id` that it has. Codex and Grok get one
/// again by the way that they got it.
/// FOUND with codex 0.180.0 and grok 1.0.116 (2026-12-26): `codex plugin add` puts the files of the
/// marketplace in the place of those it has (`upgrade` is only for one in a repository), and `grok plugin update` goes by a branch, not by a commit.
/// <https://code.claude.com/docs/en/plugins/cli-reference.md>
pub fn update(dir: &Path, provider: Provider, id: &str, stop: &Stop) -> Result<(), String> {
    match provider {
        Provider::Claude => {
            let market = id.rsplit_once('@').map_or(id, |(_, market)| market);
            run(dir, provider, &["marketplace", "update", market], stop)?;
            run(dir, provider, &["update", id, "--scope", "user"], stop)
        }
        Provider::Codex => {
            let market = id.rsplit_once('@').map_or(id, |(_, market)| market);
            let looked = run(dir, provider, &["marketplace", "upgrade", market], stop);
            run(dir, provider, &["add", id], stop)?;
            looked.or_else(|why| if why.contains(NOT_IN_GIT) { Ok(()) } else { Err(why) })
        }
        Provider::Grok => run(dir, provider, &["update", id], stop),
        Provider::Antigravity => Err("it has no way to update a plugin".into()),
    }
}

/// What Codex says of a marketplace in a folder, where there is nothing to get.
/// FOUND with codex 0.180.0 (2026-12-26).
const NOT_IN_GIT: &str = "is not configured as a Git marketplace";

/// Turn the plugin `id` of Claude Code or Grok on or off, for all projects.
pub fn turn(dir: &Path, provider: Provider, id: &str, on: bool, stop: &Stop) -> Result<(), String> {
    let word = if on { "enable" } else { "disable" };
    match provider {
        Provider::Claude => run(dir, provider, &[word, id, "--scope", "user"], stop),
        _ => run(dir, provider, &[word, id], stop),
    }
}

/// `keeps_data`: what the plugin saved stays, also from before.
pub fn uninstall(dir: &Path, provider: Provider, id: &str, keeps_data: bool, stop: &Stop) -> Result<(), String> {
    match provider {
        Provider::Claude if keeps_data => run(dir, provider, &["uninstall", id, "--scope", "user", KEEPS_DATA], stop),
        Provider::Claude => run(dir, provider, &["uninstall", id, "--scope", "user"], stop),
        Provider::Codex => run(dir, provider, &["remove", id], stop),
        Provider::Grok if keeps_data => run(dir, provider, &["uninstall", id, "--confirm", KEEPS_DATA], stop),
        Provider::Grok => run(dir, provider, &["uninstall", id, "--confirm"], stop),
        Provider::Antigravity => run(dir, provider, &["uninstall", id], stop),
    }
}
