//! The skills and commands of the plugins that are on, for Kael to run with any AI: it reads the
//! text and sends it itself, whichever AI the plugin is installed in.

use std::path::{Path, PathBuf};

use kael_approval::application::extension_library::{can_be_called, Entry, Fills, Kind, Library, Origin, Step};
use kael_approval::application::extensions::Places;
use kael_approval::domain::extension_frontmatter::{parse_of_plugin, Document, OfPlugin};
use kael_approval::domain::plugin_text::Folders;
use kael_approval::domain::visible_text::visible;

use super::parts::TextFile;
use super::{read, Files, Held, Listed, Sources, State, Why};
use crate::infrastructure::mcp_list::Provider;
use crate::infrastructure::mcp_project_servers::settings_text;

/// The person's own commands, skills and recipes, and what the plugins bring: `<plugin>:<name>`.
pub fn library(dir: &Path, home: Option<&Path>, builtin: &[&str]) -> Library {
    let places = Places::from_env(dir);
    let (entries, problems) = texts(&read(&Sources::of_the_person(dir, home)).plugins, dir);
    let mut library = Library::discover(&places, builtin).with_plugins(&places, entries);
    library.problems.extend(problems);
    library
}

/// Whether what the plugin says may go to an AI: it is on for this one, and it doesn't wait for a
/// yes, but for one to Codex's hooks, which its text has nothing to do with.
fn is_on(held: &Held) -> bool {
    match &held.waits {
        Some(waits) => waits.why == Why::Hooks,
        None => matches!(held.state, State::On | State::Installed),
    }
}

/// Those of `plugins`, each from the first AI that has the plugin on, and what is wrong with the
/// ones that can't be run.
pub(super) fn texts(plugins: &[Listed], dir: &Path) -> (Vec<Entry>, Vec<String>) {
    let (mut found, mut problems) = (Vec::new(), Vec::new());
    for listed in plugins {
        let is_on_in_claude = listed.by(Provider::Claude).is_none_or(is_on);
        let counts = |held: &&Held| is_on(held) && (is_on_in_claude || !held.through_claude);
        let Some(files) = listed.held.iter().filter(counts).find_map(|held| held.files.as_ref()) else { continue };
        for text in &files.parts.texts {
            match entry(text, files, dir) {
                Ok(entry) => found.extend(entry),
                Err(why) => problems.push(format!("{}: {why}", text.file.display())),
            }
        }
    }
    (found, problems)
}

/// `None` for one that only an AI is to use.
fn entry(text: &TextFile, files: &Files, dir: &Path) -> Result<Option<Entry>, String> {
    let (mut doc, more) = said(text, &files.folder)?;
    if more.is_hidden {
        return Ok(None);
    }
    if doc.body.is_empty() {
        return Err("nothing to run, the file has no body".into());
    }
    (doc.meta.description, doc.meta.hint) = (visible(&doc.meta.description), visible(&doc.meta.hint));
    let prefix = &files.parts.prefix;
    let called = |last: &str| format!("{prefix}:{}", last.strip_prefix(&format!("{prefix}:")).unwrap_or(last));
    let own = more.name.filter(|_| text.is_skill).map(|name| called(&name)).filter(|name| can_be_called(name));
    let name = own.unwrap_or_else(|| called(&text.name));
    if !can_be_called(&name) {
        return Err("nobody can type its name".into());
    }
    let folder = text.file.parent().unwrap_or(&files.folder);
    let shown = |path: &Path| path.display().to_string();
    let is_another = |entry: std::fs::DirEntry| entry.file_name() != "SKILL.md";
    Ok(Some(Entry {
        steps: vec![Step { title: name.clone(), body: doc.body }],
        name,
        kind: if text.is_skill { Kind::Skill } else { Kind::Command },
        origin: Origin::Plugin(prefix.clone()),
        meta: doc.meta,
        path: text.file.clone(),
        fills: Some(Fills {
            names: more.arguments,
            folders: Folders { plugin: shown(&files.folder), skill: shown(folder), project: shown(dir) },
            has_files: text.is_skill && std::fs::read_dir(folder).into_iter().flatten().flatten().any(is_another),
        }),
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
    let real = |path: &Path| -> Option<PathBuf> { path.canonicalize().ok() };
    if !real(&text.file).zip(real(plugin)).is_some_and(|(file, plugin)| file.starts_with(plugin)) {
        return Err("it is a link to a file outside the plugin".into());
    }
    parse_of_plugin(&settings_text(&text.file, true)?.unwrap_or_default())
}
