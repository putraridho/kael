//! Where a skill to add comes from: a folder holding `SKILL.md`, a `SKILL.md` file, or a git
//! repository (cloned shallow into a scratch folder). Reads the files so they can be shown
//! before anything is written, then installed with
//! [`install_skill_files_in`](crate::application::extension_library::install_skill_files_in).

use std::path::{Path, PathBuf};
use std::process::Command;

use crate::application::extension_library::valid_name;
use crate::domain::extension_frontmatter as frontmatter;

/// The most files a skill may bring.
const MAX_FILES: usize = 200;
/// The most bytes a skill may bring in all.
const MAX_BYTES: u64 = 4 * 1024 * 1024;

/// A skill read from its source, not yet installed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoundSkill {
    /// The name it would be installed (and called) under.
    pub name: String,
    /// The `description:` of its `SKILL.md`; empty when it has none.
    pub description: String,
    /// The body of its `SKILL.md`, whole.
    pub body: String,
    /// `(path relative to the skill folder, contents)`, `SKILL.md` among them.
    pub files: Vec<(String, String)>,
    /// Files left out: not text, or in `.git`.
    pub skipped: usize,
}

/// A name from a folder name: lowercase, anything but letters, digits, `-` and `_` turned into
/// `-`. `None` when nothing usable is left.
pub fn name_from(folder: &str) -> Option<String> {
    let name: String = folder
        .trim()
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '-' })
        .collect();
    let name = name.trim_matches('-').chars().take(40).collect::<String>();
    valid_name(&name).then_some(name)
}

/// A skill from files already read (a registry download, say): checks there is a `SKILL.md`
/// with instructions and reads its description.
pub fn from_files(name: String, files: Vec<(String, String)>, skipped: usize) -> Result<FoundSkill, String> {
    let skill_md = files.iter().find(|(rel, _)| rel == "SKILL.md").map(|(_, text)| text.as_str()).ok_or("there is no SKILL.md")?;
    let doc = frontmatter::parse(skill_md)?;
    if doc.body.trim().is_empty() {
        return Err("SKILL.md has no instructions after its header".into());
    }
    Ok(FoundSkill { name, description: doc.meta.description, body: doc.body, files, skipped })
}

/// Every text file under `dir` (`.git` left out), relative to it with `/` between names.
fn read_tree(dir: &Path) -> Result<(Vec<(String, String)>, usize), String> {
    let (mut files, mut skipped, mut bytes) = (Vec::new(), 0usize, 0u64);
    let mut stack = vec![dir.to_path_buf()];
    while let Some(folder) = stack.pop() {
        let entries = std::fs::read_dir(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(kind) = entry.file_type() else { continue };
            if entry.file_name() == ".git" || kind.is_symlink() {
                skipped += 1;
                continue;
            }
            if kind.is_dir() {
                stack.push(path);
                continue;
            }
            let rel: Vec<String> = path.strip_prefix(dir).unwrap_or(&path).components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
            bytes += entry.metadata().map(|m| m.len()).unwrap_or(0);
            if files.len() >= MAX_FILES || bytes > MAX_BYTES {
                return Err(format!("{} is too big for a skill (over {MAX_FILES} files or 4 MB)", dir.display()));
            }
            match kael_shared::application::file_of_anybody::read_to_string(&path) {
                Ok(text) => files.push((rel.join("/"), text)),
                Err(_) => skipped += 1,
            }
        }
    }
    files.sort();
    Ok((files, skipped))
}

/// A skill from a folder holding `SKILL.md` (its files come along), or from a `SKILL.md` file
/// alone (named after its folder).
pub fn read_path(path: &Path) -> Result<FoundSkill, String> {
    let meta = std::fs::metadata(path).map_err(|e| format!("{}: {e}", path.display()))?;
    if meta.is_dir() {
        let folder = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let name = name_from(&folder).ok_or_else(|| format!("`{folder}` does not make a skill name"))?;
        let (files, skipped) = read_tree(path)?;
        return from_files(name, files, skipped);
    }
    if path.file_name().is_none_or(|n| n != "SKILL.md") {
        return Err(format!("{} is not a SKILL.md or a folder holding one", path.display()));
    }
    let folder = path.parent().and_then(Path::file_name).map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let name = name_from(&folder).unwrap_or_else(|| "skill".into());
    let text = kael_shared::application::file_of_anybody::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    from_files(name, vec![("SKILL.md".into(), text)], 0)
}

/// Whether `url` can be handed to `git clone`: `https://`, `ssh://` or `git@host:path`, and
/// nothing git would read as an option.
pub fn valid_git_url(url: &str) -> bool {
    let url = url.trim();
    let shaped = url.starts_with("https://") || url.starts_with("ssh://") || (url.starts_with("git@") && url.contains(':'));
    shaped && !url.contains(char::is_whitespace) && !url.starts_with('-')
}

/// The skill folder in a cloned repository: its root when that holds `SKILL.md`, else the one
/// folder (directly or under `skills/`) that does, or the one named `want`.
pub fn find_in_repo(root: &Path, want: Option<&str>) -> Result<PathBuf, String> {
    if root.join("SKILL.md").is_file() && want.is_none() {
        return Ok(root.to_path_buf());
    }
    let mut found: Vec<PathBuf> = Vec::new();
    for base in [root.to_path_buf(), root.join("skills")] {
        let Ok(entries) = std::fs::read_dir(&base) else { continue };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.join("SKILL.md").is_file() {
                found.push(path);
            }
        }
    }
    found.sort();
    let name = |p: &PathBuf| p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    if let Some(want) = want {
        return found.into_iter().find(|p| name(p) == want).ok_or_else(|| format!("the repository has no skill named `{want}`"));
    }
    match found.len() {
        0 => Err("the repository has no SKILL.md".into()),
        1 => Ok(found.remove(0)),
        _ => Err(format!("the repository holds several skills ({}): name the one to add", found.iter().map(name).collect::<Vec<_>>().join(", "))),
    }
}

/// A skill from a git repository: cloned shallow (no hooks run, no prompt for a password) into
/// `scratch`, which the caller removes afterwards.
pub fn read_git(url: &str, want: Option<&str>, scratch: &Path) -> Result<FoundSkill, String> {
    if !valid_git_url(url) {
        return Err(format!("`{url}` is not a git URL (https://…, ssh://… or git@host:path)"));
    }
    let into = scratch.join("repo");
    let status = Command::new("git")
        .args(["-c", "core.hooksPath=/dev/null", "clone", "--depth", "1", "--quiet", "--", url.trim()])
        .arg(&into)
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|e| format!("failed to run git: {e}"))?;
    if !status.status.success() {
        let said = String::from_utf8_lossy(&status.stderr).lines().last().unwrap_or_default().trim().to_string();
        return Err(if said.is_empty() { "git clone failed".into() } else { format!("git clone failed: {said}") });
    }
    let folder = find_in_repo(&into, want)?;
    let mut skill = read_path(&folder)?;
    if folder == into {
        let repo = url.trim().trim_end_matches('/').trim_end_matches(".git").rsplit(['/', ':']).next().unwrap_or_default();
        skill.name = name_from(repo).unwrap_or(skill.name);
    }
    Ok(skill)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("jev-skill-src-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_folder_brings_its_text_files_and_a_file_comes_alone() {
        let root = temp("folder");
        let skill = root.join("Strict Review");
        std::fs::create_dir_all(skill.join("ref")).unwrap();
        std::fs::write(skill.join("SKILL.md"), "---\ndescription: Review hard\n---\nRead every file.").unwrap();
        std::fs::write(skill.join("ref/a.md"), "notes").unwrap();
        std::fs::write(skill.join("logo.bin"), [0xff_u8, 0xfe, 0x00]).unwrap();
        let found = read_path(&skill).unwrap();
        assert_eq!(found.name, "strict-review");
        assert_eq!(found.description, "Review hard");
        assert_eq!(found.body, "Read every file.");
        let rels: Vec<&str> = found.files.iter().map(|(r, _)| r.as_str()).collect();
        assert_eq!(rels, ["SKILL.md", "ref/a.md"]);
        assert_eq!(found.skipped, 1);
        let alone = read_path(&skill.join("SKILL.md")).unwrap();
        assert_eq!(alone.files.len(), 1);
        assert!(read_path(&skill.join("ref/a.md")).is_err());
        std::fs::write(skill.join("SKILL.md"), "---\ndescription: x\n---\n").unwrap();
        assert!(read_path(&skill).unwrap_err().contains("no instructions"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn git_urls_are_checked_and_a_repo_names_its_skill() {
        assert!(valid_git_url("https://github.com/a/b.git"));
        assert!(valid_git_url("git@github.com:a/b"));
        for bad in ["--upload-pack=x", "file:///etc", "https://a b", "/tmp/repo", "git@host"] {
            assert!(!valid_git_url(bad), "{bad}");
        }
        let root = temp("repo");
        for name in ["one", "two"] {
            std::fs::create_dir_all(root.join("skills").join(name)).unwrap();
            std::fs::write(root.join("skills").join(name).join("SKILL.md"), "x").unwrap();
        }
        assert!(find_in_repo(&root, None).unwrap_err().contains("one, two"));
        assert_eq!(find_in_repo(&root, Some("two")).unwrap(), root.join("skills/two"));
        std::fs::write(root.join("SKILL.md"), "x").unwrap();
        assert_eq!(find_in_repo(&root, None).unwrap(), root);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn names_come_from_folders() {
        assert_eq!(name_from("Strict Review").as_deref(), Some("strict-review"));
        assert_eq!(name_from("***"), None);
    }
}
