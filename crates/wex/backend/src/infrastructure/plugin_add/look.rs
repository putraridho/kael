//! Reading one plugin before it is added: from a marketplace, or from a repository or a folder
//! that the person names.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::{json, Value};

use super::marketplaces::{called, files_of, first_files, has_a_list, in_folder, no_borrowed_name, of_repo, NOT_THERE};
use super::others::{that_come_along, BRINGS};
use super::{is_a_name, is_antigravitys, kaels, mark, own_command, Marketplace, Offer, Origin, Repo, Source, Stop, ToAdd, ADDS_TO, FROM_MARKETPLACES};

/// The parts that a marketplace can add to a plugin of Claude Code.
const LISTED: [&str; 6] = ["skills", "commands", "agents", "hooks", "mcpServers", "lspServers"];
use crate::infrastructure::mcp_list::{Place, Provider};
use crate::infrastructure::plugin_list::{has_packages, is_a_name_in_grok, Held, Hook, Listed, Parts, Sources, State, Unpacked};

/// What a place that the person named holds.
#[derive(Debug, Clone)]
pub enum Found {
    Marketplace(Marketplace),
    Plugin(Box<ToAdd>),
}

/// What Kael's own marketplace says of a plugin that says nothing of itself.
pub const ADDED: &str = "Added in Kael";

/// Which links Kael takes, for one that it doesn't.
pub const WHICH_LINKS: &str = "Kael can't take this link. It takes https links to a repository, and on GitHub also to a folder in one";

/// A place as the person writes it.
#[derive(Debug)]
pub(super) enum Named {
    Folder(PathBuf),
    /// A repository, and a folder in it.
    Repo(Repo, Option<String>),
}

/// The pages of a repository on GitHub that people copy the link of when they mean the repository.
const PAGES: [&str; 9] = ["actions", "branches", "commits", "discussions", "issues", "pulls", "releases", "tags", "wiki"];
const ON_GITHUB: [&str; 6] = ["https://github.com/", "http://github.com/", "github.com/", "https://www.github.com/", "http://www.github.com/", "www.github.com/"];

/// `text` without the quotes, or the `\ ` for a blank, that a terminal puts around a folder that is
/// dropped on it.
fn unquoted(text: &str) -> String {
    let is_a_folder = |text: &str| ["/", "~", "./", "../"].iter().any(|start| text.starts_with(start));
    let inner = ['\'', '"'].iter().find_map(|quote| text.strip_prefix(*quote)?.strip_suffix(*quote)).filter(|inner| is_a_folder(inner));
    match inner {
        Some(inner) => inner.into(),
        None if cfg!(unix) && is_a_folder(text) => text.replace("\\ ", " "),
        None => text.into(),
    }
}

pub(super) fn named(text: &str, home: Option<&Path>) -> Option<Named> {
    let plain = unquoted(text.trim());
    let text = plain.as_str();
    let folder = match text.strip_prefix("~/") {
        Some(rest) => home.map(|home| home.join(rest)),
        None if text == "~" => home.map(Path::to_path_buf),
        None => ["/", "./", "../"].iter().any(|start| text.starts_with(start)).then(|| PathBuf::from(text)).or_else(|| Some(PathBuf::from(text)).filter(|path| path.is_absolute() || matches!(text, "." | ".."))),
    };
    if let Some(folder) = folder {
        return Some(Named::Folder(folder));
    }
    let text = text.trim_end_matches('/');
    let is_at = |start: &&&str| text.get(..start.len()).is_some_and(|there| there.eq_ignore_ascii_case(start));
    let on_the_web = ON_GITHUB.iter().find(is_at).map(|start| &text[start.len()..]);
    if let Some(rest) = on_the_web {
        let rest = rest.split_once('?').map_or(rest, |(rest, _)| rest).trim_end_matches("#readme").trim_end_matches('/');
        let parts: Vec<&str> = rest.splitn(5, '/').collect();
        return match parts.as_slice() {
            [owner, repo] => Repo::read(&format!("{owner}/{}", repo.strip_suffix(".git").unwrap_or(repo))).map(|repo| Named::Repo(repo, None)),
            [owner, repo, "blob", at, file @ ..] => {
                let folder = file.first().and_then(|file| file.rsplit_once('/')).map(|(folder, _)| folder.to_string());
                Repo::read(&format!("{owner}/{repo}@{at}")).map(|repo| Named::Repo(repo, folder))
            }
            [owner, repo, "tree", at, folder @ ..] => Repo::read(&format!("{owner}/{repo}@{at}")).map(|repo| Named::Repo(repo, folder.first().map(|folder| folder.to_string()))),
            [owner, repo, page, ..] if PAGES.contains(page) => Repo::read(&format!("{owner}/{repo}")).map(|repo| Named::Repo(repo, None)),
            _ => None,
        };
    }
    Repo::read(text).map(|repo| Named::Repo(repo, None))
}

/// Whether the person typed a place rather than words to look for.
pub fn is_a_place(text: &str) -> bool {
    named(text, Some(Path::new("/"))).is_some()
}

/// Whether the person typed a link that is no place that Kael can look in.
pub fn is_another_link(text: &str) -> bool {
    let text = text.trim().to_ascii_lowercase();
    let is_a_link = text.contains("://") || ON_GITHUB.iter().any(|start| text.starts_with(start));
    is_a_link && !text.contains(char::is_whitespace) && !is_a_place(&text)
}

/// The folder that `text` names, when it is there.
pub fn folder_there(text: &str, home: Option<&Path>, dir: &Path) -> Option<PathBuf> {
    let Some(Named::Folder(folder)) = named(text, home) else { return None };
    Some(dir.join(folder)).filter(|folder| folder.is_dir())
}

/// What is in the place that the person names: a marketplace, or one plugin.
pub fn look_in(text: &str, home: Option<&Path>, dir: &Path, have: &[Listed], stop: &Stop) -> Result<Found, String> {
    match named(text, home).ok_or("that is no folder, no GitHub repository and no address of one")? {
        Named::Folder(folder) => {
            let folder = dir.join(folder);
            let folder = folder.canonicalize().map_err(|_| format!("{} is not there", folder.display()))?;
            if has_a_list(&folder) {
                return in_folder(&folder, &Origin::Folder(folder.clone())).and_then(no_borrowed_name).map(Found::Marketplace);
            }
            bare(Source::Folder(folder.clone()), &folder, have, stop)
        }
        Named::Repo(repo, folder) => {
            let look = |repo: &Repo, folder: Option<&str>| in_repo(repo, folder, text, have, stop);
            let why = match look(&repo, folder.as_deref()) {
                Err(why) if why.contains(NO_BRANCH) || why.contains(NO_SUCH_FOLDER) => why,
                found => return found,
            };
            let mut nearest = Some(&why).filter(|why| why.contains(NO_SUCH_FOLDER)).cloned();
            for (repo, folder) in with_longer_branches(&repo, folder.as_deref()) {
                match look(&repo, folder.as_deref()) {
                    Err(why) if why.contains(NO_BRANCH) || why.contains(NO_NAME) => {}
                    Err(why) if why.contains(NO_SUCH_FOLDER) => nearest = nearest.or(Some(why)),
                    found => return found,
                }
            }
            Err(nearest.unwrap_or(why) + &when_it_goes_on(&repo, folder.as_deref()))
        }
    }
}

/// What git says of a branch, a tag or a commit that isn't there.
const NO_BRANCH: &str = "remote ref";
/// What git says of a name that no branch can have, as one with a part that starts with a dot.
const NO_NAME: &str = "invalid refspec";

/// What Kael says of a folder that isn't in the repository that a link names.
const NO_SUCH_FOLDER: &str = "there is no folder ";
/// The most parts of a link after the first one that can be of its branch: git is asked for each.
const MOST: usize = 4;

/// What to do where the name of the branch in a link can be longer than Kael looks.
fn when_it_goes_on(repo: &Repo, folder: Option<&str>) -> String {
    let at = repo.github_name().zip(repo.at.as_ref()).filter(|_| folder.is_some_and(|folder| folder.split('/').count() > MOST));
    at.map(|(name, at)| format!(". If the branch has more than {MOST} slashes in its name, name it as {name}@{at}/…")).unwrap_or_default()
}

/// The other ways to read a link to a `folder` in `repo`: a branch can have slashes in its name, and the
/// link doesn't say where that ends.
fn with_longer_branches(repo: &Repo, folder: Option<&str>) -> impl Iterator<Item = (Repo, Option<String>)> {
    let parts: Vec<String> = folder.into_iter().flat_map(|folder| folder.split('/')).map(str::to_string).collect();
    let (repo, at) = (repo.clone(), repo.at.clone().unwrap_or_default());
    (1..=parts.len().min(MOST)).map(move |end| {
        let rest = parts[end..].join("/");
        (Repo { at: Some(format!("{at}/{}", parts[..end].join("/"))), ..repo.clone() }, Some(rest).filter(|rest| !rest.is_empty()))
    }).filter(|(repo, _)| repo.is_plain())
}

/// What is in `repo`, or in one `folder` of it. `text`: how the person named it.
fn in_repo(repo: &Repo, folder: Option<&str>, text: &str, have: &[Listed], stop: &Stop) -> Result<Found, String> {
    if let Some(folder) = folder {
        let found = bare(Source::Repo { repo: repo.clone(), folder: Some(folder.into()) }, Path::new(folder), have, stop);
        return found.map_err(|why| if why == NOT_THERE { format!("{NO_SUCH_FOLDER}{folder} in {}", repo.shown()) } else { why });
    }
    let hint = repo.at.as_ref().filter(|_| text.contains('#')).map(|at| format!(". Kael takes what is after the # for a branch: leave #{at} out for the usual one")).unwrap_or_default();
    let (files, commit) = first_files(repo, stop).map_err(|why| if why.contains(NO_BRANCH) { why + &hint } else { why })?;
    if has_a_list(files.path()) {
        return of_repo(repo, &files, &commit).and_then(no_borrowed_name).map(Found::Marketplace);
    }
    let name = repo.url.trim_end_matches('/').trim_end_matches(".git").rsplit(['/', ':']).next().unwrap_or_default().to_string();
    bare(Source::Repo { repo: repo.clone(), folder: None }, Path::new(&name), have, stop)
}

/// A plugin that is in no marketplace, called as it calls itself, or else as its folder is.
pub(super) fn bare(source: Source, called: &Path, have: &[Listed], stop: &Stop) -> Result<Found, String> {
    let mut files = Vec::new();
    let folder = files_of(&source, &mut files, stop).map_err(|why| if matches!(source, Source::Folder(_)) { "it is not a folder".into() } else { why })?;
    if !Unpacked::is_in(&folder) {
        let is_groks = folder.join(".grok-plugin/marketplace.json").is_file();
        return Err(if is_groks { "it is a marketplace for Grok only, which Kael can't read. To add it in Grok, run: grok plugin marketplace add, with the same place after it" } else { "there is no plugin and no marketplace in it" }.into());
    }
    let own = FROM_MARKETPLACES.into_iter().find_map(|provider| Unpacked::read(&folder, &json!({}), provider).own_name);
    let name = own.or_else(|| Some(called.file_name()?.to_string_lossy().into_owned())).filter(|name| is_a_name(name)).ok_or("its name is not one that an AI takes: letters, digits, dots, - and _")?;
    let entry = json!({ "name": name, "source": kaels::source(&source, &name), "description": ADDED });
    let offer = Offer {
        description: String::new(),
        marketplace: kaels::NAME.into(),
        origin: Origin::Folder(PathBuf::new()),
        entry,
        source,
        takers: ADDS_TO.to_vec(),
        name,
    };
    Ok(Found::Plugin(Box::new(to_add(offer, folder, files, true, have))))
}

/// The names of the plugins of Claude Code's that need `plugin`: they stop working without it.
pub fn needed_by(plugin: &Listed, have: &[Listed]) -> Vec<String> {
    let Some(id) = plugin.by(Provider::Claude).map(|held| &held.id) else { return Vec::new() };
    let needs = |held: &Held| ids_needed_by(held).contains(id);
    have.iter().filter(|other| other.by(Provider::Claude).is_some_and(|held| held.id != *id && !matches!(held.state, State::Off) && needs(held))).map(|other| other.name.clone()).collect()
}

/// The ids of what `held` of Claude Code's needs. One without a marketplace is from its own.
pub(super) fn ids_needed_by(held: &Held) -> Vec<String> {
    let market = held.id.rsplit_once('@').map(|(_, market)| market).unwrap_or_default();
    let needed = held.files.as_ref().map(|files| Unpacked::needs_of(&files.folder)).unwrap_or_default();
    needed.into_iter().map(|needed| if needed.contains('@') { needed } else { format!("{needed}@{market}") }).collect()
}

/// The plugin of an offer, downloaded and read.
pub fn read_offer(offer: &Offer, have: &[Listed], stop: &Stop) -> Result<ToAdd, String> {
    let mut files = Vec::new();
    let folder = files_of(&offer.source, &mut files, stop)?;
    Ok(to_add(offer.clone(), folder, files, false, have))
}

/// The plugin that an AI calls `id`, from the marketplace that it came from.
pub fn read_again(from: &Sources, id: &str, have: &[Listed], stop: &Stop) -> Result<ToAdd, String> {
    let (name, marketplace) = id.rsplit_once('@').ok_or("it came from no marketplace")?;
    let has_it = have.iter().flat_map(|listed| &listed.held).find(|held| held.id == id && !held.through_claude).map(|held| held.provider);
    read_there(called(from, marketplace, has_it, stop)?.0, name, have, stop)
}

/// The plugin `name` as `marketplace` has it.
pub(super) fn read_there(marketplace: Marketplace, name: &str, have: &[Listed], stop: &Stop) -> Result<ToAdd, String> {
    let offer = marketplace.offers.iter().find(|offer| offer.name == name).ok_or_else(|| format!("{} doesn't have it any more", marketplace.name))?;
    read_offer(offer, have, stop)
}

pub(super) fn to_add(mut offer: Offer, folder: PathBuf, downloads: Vec<super::Download>, is_bare: bool, have: &[Listed]) -> ToAdd {
    let (id, mark) = (offer.id(), mark(&folder));
    let groks = Unpacked::read(&folder, &Value::Null, Provider::Grok);
    let only_listed = LISTED.into_iter().filter(|part| !offer.entry[*part].is_null()).collect::<Vec<_>>().join(", ");
    let mut of: Vec<(Provider, Result<Unpacked, String>)> = ADDS_TO.into_iter().map(|provider| {
        let mut plugin = match provider {
            Provider::Claude | Provider::Codex => Unpacked::read(&folder, &offer.entry, provider),
            Provider::Antigravity if !is_antigravitys(&folder) => Unpacked::made_into_antigravitys(&folder),
            _ => Unpacked::read(&folder, &Value::Null, provider),
        };
        if provider == Provider::Grok {
            let missing = fewer(&plugin.files.parts, &Unpacked::read(&folder, &Value::Null, Provider::Claude).files.parts);
            let new: Vec<String> = missing.into_iter().filter(|part| !plugin.without.contains(part)).collect();
            plugin.without.extend(new);
        }
        if !FROM_MARKETPLACES.contains(&provider) && !only_listed.is_empty() {
            plugin.without.push(format!("what its marketplace adds to it ({only_listed})"));
        }
        let why = why_not(&offer, &id, provider, &plugin, &folder, have);
        (provider, why.map_or(Ok(plugin), Err))
    }).collect();
    let claudes = of.iter_mut().find(|(provider, _)| *provider == Provider::Claude).map(|(_, of)| of);
    let groks = claudes.and_then(|claudes| {
        let has = claudes.as_ref().ok()?;
        if groks.refused.is_some() || !starts_more(&groks.files.parts, &has.files.parts) {
            return None;
        }
        if !groks.files.parts.unread.is_empty() {
            *claudes = Err(format!("Grok would use it too, and Kael can't read all that it runs there: {}", groks.files.parts.unread.join(", ")));
            return None;
        }
        Some(groks)
    });
    let first = of.iter().find_map(|(_, of)| of.as_ref().ok());
    if let Some(first) = first.filter(|_| offer.description.is_empty()) {
        offer.description = Some(&first.description).filter(|text| *text != ADDED).cloned().unwrap_or_default();
    }
    let mut notes = Vec::new();
    let along = that_come_along(&offer, have);
    if !along.is_empty() && of.iter().any(|(provider, of)| *provider == Provider::Codex && of.is_ok()) {
        notes.push((Some(Provider::Codex), format!("{BRINGS} {} to the newest version with it, so {} too. Kael keeps off what changes in those until you say yes to it, but Codex itself can use it.", offer.marketplace, along.join(", "))));
    }
    if let Some((_, Ok(plugin))) = of.iter().find(|(provider, _)| *provider == Provider::Claude) {
        if !plugin.asks_for.is_empty() {
            notes.push((Some(Provider::Claude), format!("It asks for settings ({}). Once it is added, give them in Claude Code: /plugin", plugin.asks_for.join(", "))));
        }
        if plugin.starts_off {
            notes.push((Some(Provider::Claude), "In Claude Code it starts turned off, so nothing of it runs until you turn it on there.".into()));
        }
        if have.iter().any(|listed| listed.place == Place::Project && listed.by(Provider::Claude).is_some_and(|held| held.id == id && held.files.is_some())) {
            notes.push((Some(Provider::Claude), "Claude Code has a copy of it for this project already, and goes on using that one here.".into()));
        }
        if has_packages(&folder) {
            notes.push((Some(Provider::Claude), "Claude Code also downloads the npm packages that it lists, and runs none of their install scripts.".into()));
        }
    }
    if of.iter().any(|(provider, of)| *provider == Provider::Antigravity && of.as_ref().is_ok_and(|plugin| waits_for_values(&plugin.files.parts))) {
        notes.push((Some(Provider::Antigravity), "In Antigravity it does nothing until you give it the values or the permissions there that it asks for.".into()));
    }
    ToAdd { offer, of, groks, notes, folder, mark, is_bare, _files: Arc::new(downloads) }
}

/// Whether Antigravity asks for something before it starts the plugin.
/// <https://antigravity.google/docs/build-plugins.md> and `sidecars.md` beside it
fn waits_for_values(parts: &Parts) -> bool {
    let has = |entry: &Value, keys: &[&str]| keys.iter().any(|key| match &entry[*key] {
        Value::Array(all) => !all.is_empty(),
        Value::Object(all) => !all.is_empty(),
        _ => false,
    });
    parts.servers.iter().any(|server| has(&server.entry, &["variables"])) || parts.programs.iter().any(|program| program.kind == "sidecars" && has(&program.entry, &["agent_permissions", "arguments"]))
}

/// How many of the parts in `others` aren't in `these`, each in a few words.
fn fewer(these: &Parts, others: &Parts) -> Vec<String> {
    let count = |parts: &Parts| [(parts.servers.len(), "MCP server"), (parts.skills.len(), "skill"), (parts.commands.len(), "command"), (parts.agents.len(), "agent")];
    let missing = count(these).into_iter().zip(count(others)).map(|((has, kind), (all, _))| (all.saturating_sub(has), kind));
    missing.filter(|(missing, _)| *missing > 0).map(|(missing, kind)| format!("{missing} {kind}{}", if missing == 1 { "" } else { "s" })).collect()
}

/// The empty folders in a download. Git keeps none, so each is where another repository goes, which
/// Claude Code gets too.
fn empty_folders(root: &Path) -> Vec<String> {
    let (mut left, mut found) = (vec![root.to_path_buf()], Vec::new());
    while let Some(at) = left.pop() {
        let all: Vec<PathBuf> = std::fs::read_dir(&at).into_iter().flatten().flatten().map(|entry| entry.path()).collect();
        if all.is_empty() {
            found.push(at.strip_prefix(root).unwrap_or(&at).display().to_string());
        }
        left.extend(all.into_iter().filter(|one| one.is_dir() && !one.is_symlink() && !one.ends_with(".git")));
    }
    found.sort();
    found
}

/// Whether something is started or unread in `these` that isn't in `others`.
fn starts_more(these: &Parts, others: &Parts) -> bool {
    let is_the_same = |one: &Hook, other: &Hook| (&one.event, &one.matcher, &one.entry) == (&other.event, &other.matcher, &other.entry);
    these.servers.iter().any(|server| !others.servers.iter().any(|other| (&server.name, &server.entry) == (&other.name, &other.entry)))
        || these.hooks.iter().any(|hook| !others.hooks.iter().any(|other| is_the_same(hook, other)))
        || these.programs.iter().any(|program| !others.programs.contains(program))
        || !these.unread.is_empty()
}

/// Whether a command, its words or its environment name a file above the plugin's folder with `..`.
fn leads_out(value: &Value) -> bool {
    let ends = |c: char| c.is_whitespace() || ";&|(),:=<>`".contains(c);
    let climbs = |word: &str| word.split(['/', '\\']).try_fold(0_usize, |depth, part| match part {
        ".." => depth.checked_sub(1),
        "" | "." => Some(depth),
        root if root.contains('$') => Some(0),
        _ => Some(depth + 1),
    }).is_none();
    match value {
        Value::String(text) => text.replace(['"', '\''], "").split(ends).any(climbs),
        Value::Array(all) => all.iter().any(leads_out),
        Value::Object(all) => all.values().any(leads_out),
        _ => false,
    }
}

/// <https://antigravity.google/docs/build-plugins.md>
fn is_a_name_in_antigravity(name: &str) -> bool {
    name.split('-').all(|part| !part.is_empty() && part.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit()))
}

/// Why Grok can't have one of its own called `name` beside a plugin of Claude Code's that it has off:
/// it takes the one in Claude Code's marketplace first, and one that Claude Code only keeps a copy
/// of last.
pub(super) fn goes_before(have: &[Listed], name: &str) -> Option<String> {
    have.iter().filter(|listed| listed.place == Place::Everywhere).find_map(|listed| {
        let claudes = listed.by(Provider::Claude);
        let is_a_copy = |held: &Held| held.folder().is_some_and(|folder| folder.components().any(|part| part.as_os_str() == "cache") && claudes.and_then(Held::folder) == Some(folder));
        let held = listed.by(Provider::Grok).filter(|held| held.through_claude && held.state == State::Off && held.id.split('@').next() == Some(name) && !is_a_copy(held))?;
        Some(if claudes.is_some_and(|claudes| claudes.state == State::Off) {
            format!("Claude Code has {} turned off, and Grok takes that one before one of its own. Turn it on in Claude Code, and Grok has it too", held.id)
        } else {
            format!("it takes {} of Claude Code's before one of its own, and its settings have that one off", held.id)
        })
    })
}

/// Why `provider` can't have the plugin.
fn why_not(offer: &Offer, id: &str, provider: Provider, plugin: &Unpacked, folder: &Path, have: &[Listed]) -> Option<String> {
    let rows = || have.iter().filter(|listed| listed.place == Place::Everywhere);
    let copies = |provider: Provider| rows().filter_map(move |listed| listed.by(provider)).filter(|held| !held.through_claude);
    let is_in_a_market = FROM_MARKETPLACES.contains(&provider);
    if let Some(held) = copies(provider).find(|held| held.id == id && is_in_a_market) {
        if held.files.is_none() && provider == Provider::Claude {
            return Some(format!("it has this one, but its files are gone. To get them again, run: claude plugin install {id}"));
        }
        let this = if offer.marketplace == kaels::NAME { "one of this name that you added in Kael" } else { "this one already" };
        let off = match () {
            () if held.is_off_elsewhere() => format!(", but off in your other projects. To turn it on there: /plugins on {}", offer.name),
            () if held.state == State::Off => ", turned off".into(),
            () => String::new(),
        };
        return Some(format!("it has {this}{off}. To get the newest: /plugins update {}", offer.name));
    }
    let its_name = plugin.own_name.as_ref().filter(|_| !is_in_a_market).unwrap_or(&offer.name);
    if copies(provider).any(|held| held.id.split('@').next() == Some(its_name)) {
        return Some(if is_in_a_market { format!("it has another plugin called {its_name}") } else { format!("it has a plugin called {its_name} already") });
    }
    let through_claude = || rows().filter(|_| provider == Provider::Grok).filter_map(|listed| listed.by(provider)).filter(|held| held.through_claude && held.state != State::Off);
    if through_claude().any(|held| held.id == id) {
        return Some("it uses Claude Code's already".into());
    }
    if let Some(other) = through_claude().find(|held| held.id.split('@').next() == Some(its_name)) {
        return Some(format!("it uses {} of Claude Code's, and this one would take its place", other.id));
    }
    if let Some(why) = goes_before(have, its_name).filter(|_| provider == Provider::Grok) {
        return Some(why);
    }
    if !offer.takers.contains(&provider) {
        return Some(match provider {
            Provider::Codex => "it can't get it from where it is".into(),
            _ => "it was made for Codex only".into(),
        });
    }
    let has = |file: &str| folder.join(file).is_file();
    let made_for_codex = has(".codex-plugin/plugin.json") && !has(".claude-plugin/plugin.json");
    if made_for_codex && (provider == Provider::Claude || provider == Provider::Antigravity && !is_antigravitys(folder) || provider == Provider::Grok && !has("plugin.json") && !has(".grok-plugin/plugin.json")) {
        return Some("it was made for Codex only".into());
    }
    if let Some(own) = plugin.own_name.as_ref().filter(|own| provider == Provider::Codex && **own != offer.name) {
        return Some(format!("it takes a plugin only under its own name, which is {own}"));
    }
    if !is_in_a_market && !plugin.own_name.as_deref().is_some_and(|own| is_a_name(own) && if provider == Provider::Grok { is_a_name_in_grok(own) } else { is_a_name_in_antigravity(own) }) {
        return Some("it needs a plugin that has a name of small letters, digits and - in its plugin.json".into());
    }
    if provider == Provider::Antigravity && !is_antigravitys(folder) && ["mcp_config.json", "hooks.json", "mcp.json", "sidecars", "auth.json"].into_iter().any(|part| folder.join(part).exists())
        && starts_more(&Unpacked::read(folder, &Value::Null, provider).files.parts, &plugin.files.parts)
    {
        return Some("it was made for Claude Code, but has other servers, hooks or programs of its own for Antigravity".into());
    }
    let parts = &plugin.files.parts;
    let entries = parts.servers.iter().map(|server| &server.entry).chain(parts.hooks.iter().map(|hook| &hook.entry)).chain(parts.programs.iter().map(|program| &program.entry));
    if provider == Provider::Grok && entries.flat_map(|entry| [&entry["command"], &entry["args"], &entry["env"], &entry["cwd"], &entry["headersHelper"], &entry["headers_helper"]]).any(leads_out) {
        return Some("it starts something outside its own folder, which your yes wouldn't cover".into());
    }
    if let Some(why) = own_command::for_grok(offer, folder).err().filter(|_| provider == Provider::Grok) {
        return Some(why);
    }
    if let Some(why) = plugin.refused {
        return Some(why.into());
    }
    let of_others = empty_folders(folder);
    if provider == Provider::Claude && matches!(offer.source, Source::Repo { .. }) && !of_others.is_empty() {
        return Some(format!("a part of it is in another repository, which Kael can't show you: {}", of_others.join(", ")));
    }
    if plugin.is_nothing || parts.are_nothing_to(provider) && !plugin.without.is_empty() {
        return Some(format!("it would get nothing of it, because it leaves out all that is in it ({})", plugin.without.join(", ")));
    }
    if !plugin.files.parts.unread.is_empty() {
        return Some(format!("Kael can't read all that it runs: {}", plugin.files.parts.unread.join(", ")));
    }
    let is_on = |needed: &String| copies(Provider::Claude).any(|held| held.state == State::On && (held.id == *needed || held.id == format!("{needed}@{}", offer.marketplace)));
    let is_it = |held: &&Held, needed: &str| held.id == needed || held.id == format!("{needed}@{}", offer.marketplace);
    let not_on = plugin.needs.iter().filter(|needed| provider == Provider::Claude && !is_on(needed)).map(|needed| (needed.as_str(), copies(Provider::Claude).find(|held| is_it(held, needed))));
    let (there, missing): (Vec<_>, Vec<_>) = not_on.partition(|(_, held)| held.is_some());
    if !missing.is_empty() {
        return Some(format!("it needs other plugins, which Claude Code would add without showing you what they run. Add them first: {}", missing.iter().map(|(needed, _)| *needed).collect::<Vec<_>>().join(", ")));
    }
    let (waits, off): (Vec<_>, Vec<_>) = there.into_iter().partition(|(_, held)| held.is_some_and(Held::is_held_back));
    let named = |all: &[(&str, Option<&Held>)]| all.iter().map(|(needed, _)| *needed).collect::<Vec<_>>().join(", ");
    match () {
        () if !waits.is_empty() => Some(format!("it needs other plugins, which wait for your yes. Say yes to them first: {}", named(&waits))),
        () if !off.is_empty() => Some(format!("it needs other plugins, which don't work there now. Turn them on first: {}", named(&off))),
        () => None,
    }
}
