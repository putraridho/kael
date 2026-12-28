//! The skills and commands of the plugins that are on, for Kael to run with any AI: it reads the
//! text and sends it itself, whichever AI the plugin is installed in.

use std::path::Path;

use kael_approval::application::extension_library::{can_be_called, Entry, Fills, Kind, Library, OfPlugins, Origin, Step};
use kael_approval::application::extensions::Places;
use kael_approval::domain::extension_frontmatter::{parse_of_plugin, Document, OfPlugin};
use kael_approval::domain::plugin_text::Folders;
use kael_approval::domain::visible_text::visible;

use super::parts::TextFile;
use super::{read, Files, Held, Listed, Sources, State, Why};
use crate::infrastructure::mcp_list::Provider;
use crate::infrastructure::mcp_project_servers::settings_text;

/// The person's own commands, skills and recipes, and what the plugins bring: `<plugin>:<name>`. Kael
/// sends those texts itself, so it doesn't matter whether Claude Code would use the plugin here.
pub fn library(dir: &Path, home: Option<&Path>, builtin: &[&str]) -> Library {
    let places = Places::from_env(dir);
    let sources = Sources { asks_for_none: true, trust_in_claude: Default::default(), ..Sources::of_the_person(dir, home) };
    Library::discover(&places, builtin).with_plugins(&places, texts(&read(&sources).plugins, &sources))
}

/// Whether what the plugin says may go to an AI: it is on for this one, and it doesn't wait for a
/// yes, but for one to Codex's hooks, which its text has nothing to do with.
fn is_on(held: &Held) -> bool {
    match &held.waits {
        Some(waits) => waits.why == Why::Hooks,
        None => matches!(held.state, State::On | State::Installed),
    }
}

/// Those of `plugins`, each from the first AI that has the plugin on with a text of that name: two
/// can have different copies.
pub(super) fn texts(plugins: &[Listed], sources: &Sources) -> OfPlugins {
    let mut found = OfPlugins::default();
    for listed in plugins {
        let is_claudes = listed.by(Provider::Claude).is_some();
        let counts = |held: &&Held| is_on(held) && !(is_claudes && held.through_claude);
        let copies: Vec<(&Held, &Files)> = listed.held.iter().filter(counts).filter_map(|held| Some((held, held.files.as_ref()?))).collect();
        if copies.is_empty() {
            found.asleep.extend(asleep(listed));
        }
        let mut known: Vec<String> = Vec::new();
        for (held, files) in copies {
            let texts = &files.parts.texts;
            let all = texts.iter().filter(|text| !text.is_skill).chain(texts.iter().filter(|text| text.is_skill)).map(|text| (called(&files.parts.prefix, &text.name), text));
            let new: Vec<(String, &TextFile)> = all.filter(|(name, _)| !known.contains(name)).collect();
            known.extend(new.iter().map(|(name, _)| name.clone()));
            for (name, text) in new {
                match entry(name.clone(), text, files, data(held, sources), &sources.dir) {
                    Ok(Some(entry)) => found.entries.push(entry),
                    Ok(None) => found.asleep.push((name.clone(), format!("/{name} is for the AI to use by itself, so you can't run it"))),
                    Err(why) => {
                        let path = files.folder.join(&text.file);
                        found.problems.push((name.clone(), format!("{}: {why}", path.display())));
                        let (kind, origin) = (kind(text), Origin::Plugin(files.parts.prefix.clone()));
                        found.broken.push((Entry { name, kind, origin, meta: Default::default(), steps: Vec::new(), path, fills: None }, why));
                    }
                }
            }
        }
    }
    found
}

/// The names in a plugin that no AI has on, with what to do about it.
fn asleep(listed: &Listed) -> Vec<(String, String)> {
    let Some(files) = listed.held.iter().find_map(|held| held.files.as_ref()) else { return Vec::new() };
    let plugin = visible(&listed.name);
    let why = if listed.held.iter().any(|held| held.waits.is_some()) {
        format!("the plugin {plugin} waits for your yes: /plugins")
    } else if listed.held.iter().any(|held| held.state == State::Off) {
        format!("the plugin {plugin} is off, as /plugins shows")
    } else {
        format!("no AI can use the plugin {plugin}. /plugins says why")
    };
    files.parts.texts.iter().map(|text| (called(&files.parts.prefix, &text.name), why.clone())).collect()
}

/// `<plugin>:<name>`, with a `-` for each space. A name in a header can have the plugin's already.
fn called(prefix: &str, last: &str) -> String {
    let last = last.strip_prefix(&format!("{prefix}:")).unwrap_or(last);
    format!("{prefix}:{last}").replace(char::is_whitespace, "-")
}

/// The folder for the plugin's own data: that of Codex where only it has the plugin, else that of
/// Claude Code.
/// <https://code.claude.com/docs/en/plugins/manifest-reference.md>
fn data(held: &Held, sources: &Sources) -> String {
    let id: String = held.id.chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '_' | '-') { c } else { '-' }).collect();
    let plugins = match held.provider {
        Provider::Codex => sources.codex.as_ref().map(|home| home.join("plugins")),
        _ => sources.claude_plugins.clone().or_else(|| Some(sources.claude.as_ref()?.join("plugins"))),
    };
    plugins.map(|plugins| plugins.join("data").join(id).display().to_string()).unwrap_or_default()
}

fn kind(text: &TextFile) -> Kind {
    if text.is_skill { Kind::Skill } else { Kind::Command }
}

/// `None` for one that only an AI is to use.
fn entry(name: String, text: &TextFile, files: &Files, data: String, project: &Path) -> Result<Option<Entry>, String> {
    let (mut doc, more) = said(text, &files.folder)?;
    if more.is_hidden {
        return Ok(None);
    }
    if doc.body.is_empty() {
        return Err("nothing to run, the file has no body".into());
    }
    if doc.meta.description.is_empty() {
        doc.meta.description = doc.body.lines().next().unwrap_or_default().trim_start_matches('#').trim().into();
    }
    (doc.meta.description, doc.meta.hint) = (visible(&doc.meta.description), visible(&doc.meta.hint));
    let prefix = &files.parts.prefix;
    let also = more.name.filter(|_| text.is_skill).map(|own| called(prefix, &own)).filter(|own| can_be_called(own) && *own != name);
    if !can_be_called(&name) {
        return Err("nobody can type its name".into());
    }
    let path = files.folder.join(&text.file);
    let folder = path.parent().filter(|_| text.is_skill);
    let shown = |path: &Path| path.display().to_string();
    let is_another = |entry: std::fs::DirEntry| entry.file_name() != "SKILL.md";
    Ok(Some(Entry {
        steps: vec![Step { title: name.clone(), body: doc.body }],
        name,
        kind: kind(text),
        origin: Origin::Plugin(prefix.clone()),
        meta: doc.meta,
        fills: Some(Fills {
            names: more.arguments,
            folders: Folders { plugin: shown(&files.folder), data, skill: folder.map(shown).unwrap_or_default(), project: shown(project) },
            has_files: folder.is_some_and(|folder| std::fs::read_dir(folder).into_iter().flatten().flatten().any(is_another)),
            also,
        }),
        path,
    }))
}

/// The text and its header. A file that leads out of the plugin is not the plugin's to send.
fn said(text: &TextFile, plugin: &Path) -> Result<(Document, OfPlugin), String> {
    if let Some(inline) = &text.inline {
        let says = |key: &str| inline[key].as_str().unwrap_or_default().trim().to_string();
        let mut doc = Document { body: says("content"), ..Document::default() };
        (doc.meta.description, doc.meta.hint) = (says("description"), says("argumentHint"));
        return Ok((doc, OfPlugin::default()));
    }
    let file = plugin.join(&text.file);
    let real = |path: &Path| path.canonicalize().map_err(|why| why.to_string());
    if !real(&file)?.starts_with(real(plugin)?) {
        return Err("the file is outside the plugin".into());
    }
    Ok(parse_of_plugin(&settings_text(&file, true)?.unwrap_or_default()))
}
