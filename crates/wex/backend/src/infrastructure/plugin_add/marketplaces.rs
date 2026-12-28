//! The marketplaces to look for a plugin in: Claude's official one, whose plugins fit the most
//! AIs, and those that the person added to Claude Code or Codex.

use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::time::Duration;

use serde_json::Value;

use super::own_command::marketplaces_of_codex;
use super::{is_a_name, is_below, kaels, Download, Marketplace, Offer, Origin, Repo, Source, Stop};
use crate::infrastructure::codex::starts;
use crate::infrastructure::mcp_list::Provider;
use crate::infrastructure::mcp_project_servers::settings;
use crate::infrastructure::plugin_list::{is_claudes_own, market, Sources, Unpacked};

pub const OFFICIAL: &str = "anthropics/claude-plugins-official";
/// Whose marketplaces can have the names that Claude Code keeps for its own.
const ANTHROPICS: &str = "anthropics/";
/// The names of Codex's own.
const OPENAIS: [&str; 3] = [CURATED, FOR_ANYBODY, "openai-curated-remote"];
/// The one with OpenAI's plugins for who is signed in with ChatGPT, and the one for everybody else, which
/// has a list of its own in the same folder. Codex knows only one of them at a time.
/// FOUND with codex 0.180.0 (2026-12-26).
const CURATED: &str = "openai-curated";
const FOR_ANYBODY: &str = "openai-api-curated";
const LIST_FOR_ANYBODY: &str = ".agents/plugins/api_marketplace.json";
/// Codex's copy of both, in its own folder.
const OPENAIS_COPY: &str = ".tmp/plugins";
/// The time for the lists of one marketplace: the page waits for all of them.
const PATIENCE: Duration = Duration::from_secs(30);
/// The lists of a marketplace. Codex reads its own first.
/// FOUND with codex 0.180.0 (2026-12-25).
const CLAUDES: &str = ".claude-plugin/marketplace.json";
const CODEXS: &str = ".agents/plugins/marketplace.json";
/// Where a plugin says what it is: read with the lists, to tell a repository that is one plugin.
const FIRST: [&str; 3] = [".claude-plugin", ".agents/plugins", ".codex-plugin"];

/// What was found, and what of it couldn't be read, each in a sentence.
#[derive(Debug, Clone, Default)]
pub struct Marketplaces {
    pub found: Vec<Marketplace>,
    pub problems: Vec<String>,
    /// Why OpenAI's plugins aren't among them, for whoever finds nothing.
    pub without_openais: Option<&'static str>,
}

/// One that an AI knows: its name there, where it is, and the copy that the AI keeps.
struct Known {
    name: String,
    origin: Origin,
    copy: Option<PathBuf>,
    list: List,
}

/// A list that isn't in its usual place in the copy: that place, and where it is.
type List = Option<(&'static str, PathBuf)>;

/// The origin of a marketplace as Claude Code has it in its settings.
/// <https://code.claude.com/docs/en/plugins/marketplace-reference.md>
fn of_claude(source: &Value) -> Origin {
    let at = source["ref"].as_str();
    let repo = match source["source"].as_str() {
        Some("github") => source["repo"].as_str().map(Repo::on_github),
        Some("git") => source["url"].as_str().map(|url| Repo { url: url.into(), at: None }),
        Some("directory") => return source["path"].as_str().map_or(Origin::OnlyIn(Provider::Claude), |path| Origin::Folder(path.into())),
        _ => None,
    };
    let has_its_place = source["path"].is_null();
    repo.map(|repo| repo.at(at)).filter(|repo| repo.is_plain() && has_its_place).map_or(Origin::OnlyIn(Provider::Claude), Origin::Repo)
}

fn of_codex(source: &Value) -> Origin {
    let text = source["source"].as_str().unwrap_or_default();
    match source["source_type"].as_str() {
        Some("local") if !text.is_empty() => Origin::Folder(text.into()),
        Some("git") => Repo::read(text).map(|repo| repo.at(source["ref"].as_str())).filter(Repo::is_plain).map_or(Origin::OnlyIn(Provider::Codex), Origin::Repo),
        _ => Origin::OnlyIn(Provider::Codex),
    }
}

impl Origin {
    pub(super) fn is(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Repo(one), Self::Repo(other)) => one.is(other),
            (Self::Folder(one), Self::Folder(other)) => one == other || one.canonicalize().ok().zip(other.canonicalize().ok()).is_some_and(|(one, other)| one == other),
            (one, other) => one == other,
        }
    }

    pub(super) fn shown(&self) -> Option<String> {
        match self {
            Self::Repo(repo) => Some(repo.shown()),
            Self::Folder(folder) => Some(folder.display().to_string()),
            Self::OnlyIn(_) => None,
        }
    }
}

/// Those that `provider` knows.
fn known(from: &Sources, provider: Provider) -> Vec<Known> {
    match provider {
        Provider::Claude => {
            let Some(home) = &from.claude else { return Vec::new() };
            let lists = ["known_marketplaces.json", "known_marketplaces_claudeai.json"].map(|file| settings(&home.join("plugins").join(file), true).ok().flatten().unwrap_or_default());
            let one = |(name, known): (&String, &Value)| {
                let (list, copy) = market::place(known).unzip();
                Known { name: name.clone(), origin: of_claude(&known["source"]), copy, list: list.map(|list| (CLAUDES, list)) }
            };
            lists.iter().filter_map(Value::as_object).flatten().map(one).collect()
        }
        Provider::Codex => {
            let Some(home) = &from.codex else { return Vec::new() };
            let config = settings(&home.join("config.toml"), true).ok().flatten().unwrap_or_default();
            let copy = |name: &str| home.join(".tmp/marketplaces").join(name);
            let one = |(name, known): (&String, &Value)| {
                let origin = of_codex(known);
                let copy = if let Origin::Folder(folder) = &origin { folder.clone() } else { copy(name) };
                Known { name: name.clone(), origin, copy: Some(copy), list: None }
            };
            let curated = curated(from, home.join(OPENAIS_COPY));
            config["marketplaces"].as_object().into_iter().flatten().map(one).chain(curated).collect()
        }
        _ => Vec::new(),
    }
}

/// The marketplace with OpenAI's plugins, whose copy is in `folder`, as Codex knows it now. One that is
/// too old to say it has only the first.
fn curated(from: &Sources, folder: PathBuf) -> Option<Known> {
    let lists = [(CURATED, CODEXS), (FOR_ANYBODY, LIST_FOR_ANYBODY)].map(|(name, list)| (name, folder.join(list)));
    if !lists.iter().any(|(_, list)| list.is_file()) {
        return None;
    }
    let names = marketplaces_of_codex(&from.dir).unwrap_or_else(|| vec![CURATED.into()]);
    let (name, list) = lists.into_iter().find(|(name, list)| names.iter().any(|known| known == name) && list.is_file())?;
    Some(Known { name: name.into(), origin: Origin::OnlyIn(Provider::Codex), copy: Some(folder), list: Some((CODEXS, list)) })
}

/// The person's own list in their home folder, which Codex has without a word in its settings.
/// FOUND with codex 0.180.0 (2026-12-26, `codex plugin list`).
fn personal(from: &Sources) -> Option<Known> {
    let home = from.home.as_ref().filter(|_| from.codex.is_some())?;
    let list = home.join(CODEXS);
    let name = settings(&list, true).ok().flatten().and_then(|list| list["name"].as_str().map(str::to_string));
    list.is_file().then(|| Known { name: name.unwrap_or_else(|| format!("~/{CODEXS}")), origin: Origin::Folder(home.clone()), copy: Some(home.clone()), list: None })
}

/// Those that Claude Code and Codex know.
fn of_both(from: &Sources) -> impl Iterator<Item = Known> + '_ {
    [Provider::Claude, Provider::Codex].into_iter().flat_map(|provider| known(from, provider)).chain(personal(from))
}

/// How `provider` has the marketplace called `name`.
pub(super) fn known_as(from: &Sources, provider: Provider, name: &str) -> Option<Origin> {
    known(from, provider).into_iter().find(|known| known.name == name).map(|known| known.origin)
}

/// Every marketplace, the official one first. Those in a repository are read as they are now, and
/// one that can't be reached as the AI has it. An AI can have one marketplace of a name, so another
/// one of that name is only for the AIs without it.
pub fn all(from: &Sources, stop: &Stop) -> Marketplaces {
    let mut all = vec![Known { name: "claude-plugins-official".into(), origin: Origin::Repo(Repo::on_github(OFFICIAL)), copy: None, list: None }];
    let is_kaels = |known: &Known| matches!(&known.origin, Origin::Folder(folder) if from.kael.as_ref().is_some_and(|user| kaels::folder(user) == *folder));
    for known in of_both(from).filter(|known| !is_kaels(known)) {
        match all.iter_mut().find(|other| other.name == known.name && other.origin.is(&known.origin)) {
            Some(other) => other.copy = other.copy.take().or(known.copy),
            None => all.push(known),
        }
    }
    let answers: Vec<_> = std::thread::scope(|scope| {
        let asked: Vec<_> = all.iter().map(|known| scope.spawn(|| now_or_before(known, stop))).collect();
        asked.into_iter().map(|answer| answer.join().unwrap_or_else(|_| Err("something went wrong".into()))).collect()
    });
    let mut found = Marketplaces::default();
    for (known, answer) in all.iter().zip(answers) {
        match answer {
            Ok((marketplace, old)) => {
                found.found.push(marketplace);
                found.problems.extend(old.map(|why| format!("{}: {why}", known.name)));
            }
            Err(why) => found.problems.push(format!("{}: {why}", known.name)),
        }
    }
    for provider in [Provider::Claude, Provider::Codex] {
        for own in known(from, provider) {
            let others = found.found.iter_mut().filter(|other| other.name == own.name && !other.origin.is(&own.origin));
            others.flat_map(|other| &mut other.offers).for_each(|offer| offer.takers.retain(|taker| *taker != provider));
        }
    }
    found.found.iter_mut().for_each(|marketplace| marketplace.offers.retain(|offer| !offer.takers.is_empty()));
    found.without_openais = without_openais(from);
    found
}

pub(super) fn without_openais(from: &Sources) -> Option<&'static str> {
    let home = from.codex.as_ref().filter(|home| home.is_dir())?;
    let has_them = [CODEXS, LIST_FOR_ANYBODY].iter().any(|list| home.join(OPENAIS_COPY).join(list).is_file());
    match has_them {
        true => None,
        false if starts::has_an_account() => Some("OpenAI's own plugins belong to your ChatGPT account: add those in Codex."),
        false => Some("Codex hasn't got OpenAI's own plugins yet: start codex once, then search again."),
    }
}

/// The marketplace that an AI knows by this name, `first` before the others, and why it is only as it
/// was before, if it is.
pub(super) fn called(from: &Sources, name: &str, first: Option<Provider>, stop: &Stop) -> Result<(Marketplace, Option<String>), String> {
    let known = first.into_iter().flat_map(|provider| known(from, provider)).chain(of_both(from)).find(|known| known.name == name);
    now_or_before(&known.ok_or_else(|| format!("no AI knows the marketplace {name}"))?, stop)
}

/// `marketplace`, unless it goes by a name that is another one's, also in other letters: the person reads
/// them as one.
pub(super) fn no_borrowed_name(marketplace: Marketplace) -> Result<Marketplace, String> {
    let (name, origin) = (&marketplace.name, &marketplace.origin);
    let plain = name.to_ascii_lowercase();
    let is_anthropics = matches!(origin, Origin::OnlyIn(Provider::Claude)) || matches!(origin, Origin::Repo(repo) if repo.github_name().is_some_and(|name| name.to_lowercase().starts_with(ANTHROPICS)));
    let whose = match () {
        () if is_claudes_own(&plain) && !is_anthropics => "Anthropic's",
        () if OPENAIS.contains(&plain.as_str()) && *origin != Origin::OnlyIn(Provider::Codex) => "OpenAI's",
        () if plain == kaels::NAME => "Kael's",
        () => return Ok(marketplace),
    };
    Err(format!("it calls itself {name}, which is {whose} own name, so Kael adds nothing from it"))
}

/// The marketplace that an AI knows as `known`, when it still calls itself so.
fn under_its_name(known: &Known, marketplace: Marketplace) -> Result<Marketplace, String> {
    match () {
        () if marketplace.name != known.name => Err(format!("it calls itself {} now. Add it to your AI anew if you trust it", marketplace.name)),
        () if known.name == kaels::NAME => Ok(marketplace),
        () => no_borrowed_name(marketplace),
    }
}

/// The marketplace as it is now, or else as the AI has it, with why.
fn now_or_before(known: &Known, stop: &Stop) -> Result<(Marketplace, Option<String>), String> {
    let copy = || known.copy.as_deref().map(|copy| in_copy(copy, &known.list, &known.origin).and_then(|marketplace| under_its_name(known, marketplace)));
    let Origin::Repo(repo) = &known.origin else { return copy().ok_or("it is not there")?.map(|before| (before, None)) };
    let at = known.copy.as_deref().and_then(got_just_now).map_or_else(|| repo.clone(), |commit| Repo { at: Some(commit), ..repo.clone() });
    let now = first_files(&at, stop).and_then(|(files, commit)| of_repo(repo, &files, &commit));
    match (now, copy) {
        (Err(why), _) if stop.load(Ordering::Relaxed) => Err(why),
        (Ok(now), _) => under_its_name(known, now).map(|now| (now, None)),
        (Err(why), copy) => match copy() {
            Some(Ok(before)) => Ok((before, Some(format!("{why}{AS_BEFORE}")))),
            _ => Err(why),
        },
    }
}

/// The commit of a marketplace that Claude Code got a moment ago from where Anthropic keeps a copy of it,
/// which can be older than the repository. What the person adds comes from there, so they read it as it
/// is there.
/// FOUND with claude 2.1.358 (2026-12-26).
pub(super) fn got_just_now(copy: &Path) -> Option<String> {
    const A_WHILE: Duration = Duration::from_secs(60 * 60);
    let note = copy.join(".gcs-sha");
    let age = note.symlink_metadata().ok().filter(std::fs::Metadata::is_file)?.modified().ok()?.elapsed().unwrap_or_default();
    let commit = std::fs::read_to_string(note).ok().filter(|_| age < A_WHILE)?.trim().to_string();
    (commit.len() == 40 && commit.bytes().all(|b| b.is_ascii_hexdigit())).then_some(commit)
}

pub(super) fn first_files(repo: &Repo, stop: &Stop) -> Result<(Download, String), String> {
    repo.download_in(PATIENCE, &FIRST, stop)
}

/// The marketplace whose lists are in `files`. Its plugins are read at that `commit`.
pub(super) fn of_repo(repo: &Repo, files: &Download, commit: &str) -> Result<Marketplace, String> {
    let whole = Repo { url: repo.url.clone(), at: Some(commit.into()) };
    listed(files.path(), &None, &Origin::Repo(repo.clone()), |path| Source::Repo { repo: whole.clone(), folder: path.filter(|path| *path != Path::new(".")).map(with_slashes) })
}

/// `path` as git writes it, on Windows too.
fn with_slashes(path: &Path) -> String {
    path.components().map(|part| part.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/")
}

/// The marketplace in a folder of this computer.
pub(super) fn in_folder(root: &Path, origin: &Origin) -> Result<Marketplace, String> {
    in_copy(root, &None, origin)
}

fn in_copy(root: &Path, list: &List, origin: &Origin) -> Result<Marketplace, String> {
    listed(root, list, origin, |path| Source::Folder(path.map_or_else(|| root.to_path_buf(), |path| root.join(path))))
}

pub(super) fn has_a_list(root: &Path) -> bool {
    [CLAUDES, CODEXS].iter().any(|list| root.join(list).is_file())
}

/// Of a plugin that is in both lists
/// only Claude Code's is read and shown, so Codex can have it where its own is the same.
fn listed(root: &Path, list: &List, origin: &Origin, below: impl Fn(Option<&Path>) -> Source) -> Result<Marketplace, String> {
    let read = |file: &str| settings(&list.iter().find(|(usual, _)| *usual == file).map_or_else(|| root.join(file), |(_, list)| list.clone()), true).map_err(|why| why.to_string().replacen(&format!("{}/", root.display()), "", 1));
    let (claudes, codexs) = (read(CLAUDES)?, read(CODEXS)?);
    let first = claudes.as_ref().or(codexs.as_ref()).ok_or("it has no list of plugins")?;
    let name = first["name"].as_str().filter(|name| is_a_name(name)).ok_or("its list has no name that an AI takes")?.to_string();
    let mut offers: Vec<Offer> = Vec::new();
    let has_codexs = codexs.is_some();
    for (list, of) in [(&claudes, Provider::Claude), (&codexs, Provider::Codex)] {
        let Some(list) = list else { continue };
        let is_the_same = list["name"] == name.as_str();
        for entry in list["plugins"].as_array().into_iter().flatten() {
            let Some(plugin) = entry["name"].as_str().filter(|name| is_a_name(name)) else { continue };
            let (source, codex_can) = source(entry, list["metadata"]["pluginRoot"].as_str(), &below);
            let mut takers = match of {
                Provider::Claude if codex_can && !has_codexs => vec![Provider::Claude, Provider::Codex],
                Provider::Codex if !is_the_same => Vec::new(),
                of => vec![of],
            };
            if let Origin::OnlyIn(provider) = origin {
                takers.retain(|taker| taker == provider);
            }
            if takers.contains(&Provider::Claude) {
                takers.extend([Provider::Antigravity, Provider::Grok]);
            }
            match offers.iter_mut().find(|offer| offer.name == plugin) {
                Some(offer) => offer.takers.extend(takers.into_iter().filter(|_| of == Provider::Codex && offer.source == source)),
                None if takers.is_empty() => {}
                None => offers.push(Offer {
                    name: plugin.into(),
                    description: described(entry, &source, of),
                    marketplace: name.clone(),
                    origin: origin.clone(),
                    entry: entry.clone(),
                    source,
                    takers,
                }),
            }
        }
    }
    Ok(Marketplace { name, origin: origin.clone(), offers })
}

/// The end of a sentence on why a marketplace couldn't be read anew.
pub(super) const AS_BEFORE: &str = ". This is how it was before";
pub(super) const UNSEEN: &str = "Kael can't read a plugin from npm or a zip file before it is added. Add it in Claude Code";

/// What a marketplace says of a plugin, or else what the plugin says of itself where it is at hand: the
/// list with OpenAI's says nothing.
fn described(entry: &Value, source: &Source, of: Provider) -> String {
    let said = entry["description"].as_str().unwrap_or_default().trim();
    match source {
        Source::Folder(folder) if said.is_empty() => Unpacked::description_in(folder, of).trim().into(),
        _ => said.into(),
    }
}

/// Where the plugin of an `entry` is, and whether Codex can get it from there.
/// FOUND with codex 0.180.0 (2026-12-25): it leaves out those with a `github`, `archive` or
/// `command` source.
fn source(entry: &Value, plugins: Option<&str>, below: &impl Fn(Option<&Path>) -> Source) -> (Source, bool) {
    let source = &entry["source"];
    let kind = source["source"].as_str().unwrap_or_default();
    let unseen = |why: &str| (Source::Unseen(why.into()), false);
    let path = source.as_str().or_else(|| source["path"].as_str().filter(|_| kind == "local"));
    if let Some(path) = path {
        let path = plugins.filter(|_| !path.contains('/') && path != ".").map_or_else(|| PathBuf::from(path), |plugins| Path::new(plugins).join(path));
        let path: PathBuf = path.components().filter(|part| *part != std::path::Component::CurDir).collect();
        return match () {
            () if !is_below(&path) => unseen("its marketplace says that it is outside the marketplace"),
            () if path.as_os_str().is_empty() => (below(None), true),
            () => (below(Some(&path)), true),
        };
    }
    let text = |key: &str| source[key].as_str();
    let repo = match kind {
        "github" => text("repo").and_then(Repo::read),
        "url" | "git-subdir" => text("url").and_then(Repo::read),
        "command" => return unseen("a command on your computer puts it together, so Kael can't show you what it runs. Add it in Claude Code"),
        "npm" | "archive" => return unseen(UNSEEN),
        _ => return unseen("Kael doesn't know the kind of place it is in"),
    };
    let folder = text("path").filter(|_| kind == "git-subdir").map(|path| path.trim_start_matches("./").trim_end_matches('/').to_string()).filter(|path| !matches!(path.as_str(), "" | "."));
    let repo = repo.map(|repo| repo.at(text("sha").or(text("ref")))).filter(Repo::is_plain);
    match repo {
        Some(repo) if kind != "git-subdir" || source["path"].is_string() => (Source::Repo { repo, folder }, kind != "github"),
        _ => unseen("Kael can't read the address that its marketplace gives"),
    }
}

/// What [`files_of`] says of a folder that isn't in its repository.
pub(super) const NOT_THERE: &str = "its files are not where its marketplace says";

/// The files of a source, kept in `files` where they had to be downloaded.
pub(super) fn files_of(source: &Source, files: &mut Vec<Download>, stop: &Stop) -> Result<PathBuf, String> {
    let folder = match source {
        Source::Folder(folder) => folder.clone(),
        Source::Unseen(why) => return Err(why.clone()),
        Source::Repo { repo, folder } => {
            let (download, _) = repo.download(&folder.iter().map(String::as_str).collect::<Vec<_>>(), stop)?;
            let at = folder.as_ref().map_or_else(|| download.path().to_path_buf(), |folder| download.path().join(folder));
            let is_in_it = at.canonicalize().ok().zip(download.path().canonicalize().ok()).is_none_or(|(at, root)| at.starts_with(root));
            files.push(download);
            if !is_in_it {
                return Err("its folder is a link to somewhere else".into());
            }
            at
        }
    };
    if folder.is_dir() { Ok(folder) } else { Err(NOT_THERE.into()) }
}
