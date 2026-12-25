//! The files of a plugin that its commands name, such as the script of a hook: a yes covers them as
//! they are.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use kael_shared::domain::sha256;
use serde_json::Value;

use super::parts::within;
use super::Files;

/// What an AI calls the plugin's folder in a command.
const ROOTS: [&str; 6] = ["${CLAUDE_PLUGIN_ROOT}", "$CLAUDE_PLUGIN_ROOT", "${CODEX_PLUGIN_ROOT}", "${GROK_PLUGIN_ROOT}", "${PLUGIN_ROOT}", "$PLUGIN_ROOT"];
/// What a script can leave out of its name.
const ENDS: [&str; 5] = ["", ".js", ".mjs", ".cjs", ".ts"];
/// The most files, and bytes of them, that are looked at.
const MOST_FILES: usize = 500;
const MOST_BYTES: u64 = 64 * 1024 * 1024;

impl Files {
    /// A mark of all that the plugin runs by itself, with the plugin's own files that a command
    /// names: another one once any of it changes. What such a file starts in its turn is not in it.
    pub(super) fn mark(&self) -> String {
        let parts = &self.parts;
        let entries = parts.servers.iter().map(|server| &server.entry).chain(parts.hooks.iter().map(|hook| &hook.entry)).chain(parts.programs.iter().map(|program| &program.entry));
        let mut words = Vec::new();
        entries.for_each(|entry| words_in(entry, &mut words));
        let mut found = BTreeMap::new();
        for word in &words {
            if let Some(at) = ENDS.iter().find_map(|end| within(&self.folder, &format!("{word}{end}"))) {
                add(&at, &self.folder, &mut found);
            }
        }
        let mut left = MOST_BYTES;
        let lines: Vec<String> = found.iter().map(|(file, size)| {
            let text = if *size <= left { std::fs::read(file).ok() } else { None };
            left = left.saturating_sub(*size);
            format!("{file:?} {size} {}", text.map(|text| sha256::hex(&text)).unwrap_or_default())
        }).collect();
        if lines.is_empty() { parts.mark() } else { sha256::hex([vec![parts.mark()], lines].concat().join("\n").as_bytes()) }
    }
}

/// The words of every text in `value` that could be a path, with the plugin's folder as `.`.
fn words_in(value: &Value, words: &mut Vec<String>) {
    match value {
        Value::String(text) => {
            let text = ROOTS.iter().fold(text.clone(), |text, root| text.replace(root, "."));
            let is_between = |c: char| c.is_whitespace() || "\"'`;|&()<>=,".contains(c);
            words.extend(text.split(is_between).map(|word| word.trim_end_matches(['/', ':'])).filter(|word| !word.is_empty()).map(str::to_string));
            words.push(text);
        }
        Value::Array(all) => all.iter().for_each(|one| words_in(one, words)),
        Value::Object(all) => all.values().for_each(|one| words_in(one, words)),
        _ => {}
    }
}

/// The file `at` with its size, or those in that folder: of the plugin's own folder only the ones
/// right in it.
fn add(at: &Path, root: &Path, found: &mut BTreeMap<PathBuf, u64>) {
    let is_root = root.canonicalize().is_ok_and(|root| root == at);
    let (mut left, mut seen) = (vec![at.to_path_buf()], BTreeSet::new());
    while let Some(at) = left.pop().filter(|_| found.len() < MOST_FILES) {
        let Ok((at, about)) = at.canonicalize().and_then(|at| Ok((at.clone(), at.metadata()?))) else { continue };
        if about.is_file() {
            found.insert(at, about.len());
        } else if about.is_dir() && seen.insert(at.clone()) {
            let mut inside: Vec<PathBuf> = std::fs::read_dir(&at).into_iter().flatten().flatten().map(|entry| entry.path()).filter(|path| !path.ends_with(".git") && (!is_root || path.is_file())).collect();
            inside.sort();
            left.extend(inside);
        }
    }
}
