//! Finding the person's panels: `<config>/panels/<name>/panel.json`, each naming the command
//! that draws it.
//!
//! ```json
//! { "command": ["python3", "panel.py"], "about": "Workers first, then plans" }
//! ```
//!
//! Only the person's own config folder is read. A project cannot bring a panel, and an
//! extension cannot install one: a panel runs a program, so like a hook it is written (or
//! copied in) by the person themselves.

use std::path::{Path, PathBuf};

use serde::Deserialize;

/// The folder under the config folder that holds one folder per panel.
pub const PANELS_DIR: &str = "panels";
/// The file in a panel's folder that says how to run it.
pub const MANIFEST: &str = "panel.json";
/// The names `/panel` takes for the built-in panel, so no panel may have them.
pub const BUILT_IN: [&str; 2] = ["default", "off"];
/// The longest `panel.json` read.
const MANIFEST_MOST: u64 = 16 * 1024;
/// The longest panel name.
const NAME_MOST: usize = 32;

/// A panel the person has: its name (its folder's), its folder, and the program to run there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PanelDef {
    pub name: String,
    pub dir: PathBuf,
    /// The program and its arguments, run as given (no shell); a program named by a relative
    /// path (`./panel.sh`) is taken from the panel's folder.
    pub command: Vec<String>,
    /// One line on what it shows, for `/panel`.
    pub about: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    command: Vec<String>,
    #[serde(default)]
    about: String,
}

/// The panels found, in name order, and a line for each folder that is not a usable panel.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Found {
    pub panels: Vec<PanelDef>,
    pub problems: Vec<String>,
}

/// Whether `name` can name a panel: lower-case letters, digits, `-` and `_`, starting with a
/// letter or digit, at most [`NAME_MOST`] long, and not a built-in word.
pub fn valid_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars.next().is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_')
        && name.len() <= NAME_MOST
        && !BUILT_IN.contains(&name)
}

/// Every panel under `<config>/panels`.
pub fn find(config: &Path) -> Found {
    let mut found = Found::default();
    let Ok(read) = std::fs::read_dir(config.join(PANELS_DIR)) else { return found };
    let mut dirs: Vec<PathBuf> = read.filter_map(Result::ok).map(|e| e.path()).filter(|p| p.is_dir()).collect();
    dirs.sort();
    for dir in dirs {
        let name = dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if name.starts_with('.') {
            continue;
        }
        match read_one(&dir, &name) {
            Ok(def) => found.panels.push(def),
            Err(problem) => found.problems.push(format!("{name}: {problem}")),
        }
    }
    found
}

/// The panel called `name`, or why there is none.
pub fn find_one(config: &Path, name: &str) -> Result<PanelDef, String> {
    if !valid_name(name) {
        return Err(format!("`{name}` is not a panel name"));
    }
    let dir = config.join(PANELS_DIR).join(name);
    if !dir.is_dir() {
        return Err(format!("no panel named `{name}` in {}", config.join(PANELS_DIR).display()));
    }
    read_one(&dir, name)
}

fn read_one(dir: &Path, name: &str) -> Result<PanelDef, String> {
    if !valid_name(name) {
        return Err("a panel's folder name may have only a-z, 0-9, - and _ (and not be default or off)".into());
    }
    let path = dir.join(MANIFEST);
    let size = std::fs::metadata(&path).map_err(|_| format!("no {MANIFEST}"))?.len();
    if size > MANIFEST_MOST {
        return Err(format!("{MANIFEST} is over {} KiB", MANIFEST_MOST / 1024));
    }
    let text = std::fs::read_to_string(&path).map_err(|e| format!("cannot read {MANIFEST}: {e}"))?;
    let manifest: Manifest = serde_json::from_str(&text).map_err(|e| format!("{MANIFEST}: {e}"))?;
    if manifest.command.first().is_none_or(|p| p.trim().is_empty()) {
        return Err(format!("{MANIFEST}: `command` needs a program, as in [\"python3\", \"panel.py\"]"));
    }
    if manifest.command.iter().any(|a| a.contains('\0')) {
        return Err(format!("{MANIFEST}: `command` has a NUL character"));
    }
    let about = manifest.about.lines().next().unwrap_or("").trim().chars().take(80).collect();
    Ok(PanelDef { name: name.to_string(), dir: dir.to_path_buf(), command: manifest.command, about })
}

/// The program to start: a relative path that names a folder (`./panel.sh`, `bin/panel`) is
/// taken from the panel's folder, so the panel runs the same from wherever Kael started;
/// a bare name (`python3`) is looked up on `PATH`.
pub fn program(def: &PanelDef) -> PathBuf {
    let first = Path::new(&def.command[0]);
    let has_folder = first.components().count() > 1 || def.command[0].starts_with('.');
    if first.is_relative() && has_folder {
        def.dir.join(first)
    } else {
        first.to_path_buf()
    }
}
