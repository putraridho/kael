//! The command rules a project brings for Codex. Codex reads them from every `.codex/rules` on
//! the way to the folder it works in, and a command that one allows runs outside its sandbox
//! without a question, in ask mode too. So each file waits for the person's yes, like a server.

use std::path::{Path, PathBuf};

use kael_shared::domain::sha256;

use super::approvals::Approvals;
use super::{files, key_of, Approval};

/// Where a folder has them.
const PLACE: &str = ".codex/rules";

/// One file of them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodexRules {
    /// The folder that holds the `.codex`: the project's, or one above it.
    pub folder: PathBuf,
    /// The file's path below `.codex/rules`.
    pub name: String,
    pub text: String,
    pub approval: Approval,
}

impl CodexRules {
    pub(super) fn hash(&self) -> String {
        sha256::hex(self.text.as_bytes())
    }

    /// What the approvals file knows it by when it is in `folder`.
    pub(super) fn key_in(&self, folder: &Path) -> Option<String> {
        key_of(folder, PLACE, &self.name)
    }

    pub fn path(&self) -> PathBuf {
        self.folder.join(PLACE).join(&self.name)
    }

    /// The file with what it says: another one once it changes.
    pub fn version(&self) -> String {
        format!("{}\t{}", self.path().display(), self.hash())
    }

    /// Whether it says anything: a file of comments sets no rule.
    fn sets_any(&self) -> bool {
        self.text.lines().map(str::trim_start).any(|line| !line.is_empty() && !line.starts_with('#'))
    }
}

/// The rules in `folder`'s own `.codex/rules`; `Err` when it cannot be told what they are.
pub(super) fn in_folder(folder: &Path, approvals: &Approvals) -> Result<Vec<CodexRules>, String> {
    let place = folder.join(PLACE);
    let mut found = Vec::new();
    for path in files::below(&place, ".rules")? {
        let Some(name) = path.strip_prefix(&place).ok().and_then(Path::to_str) else {
            return Err(format!("{} has a name that cannot be read", path.display()));
        };
        let text = files::text(&path)?.ok_or_else(|| format!("{} cannot be read", path.display()))?;
        let mut rules = CodexRules { folder: folder.to_path_buf(), name: name.to_string(), text, approval: Approval::Waiting };
        rules.approval = approvals.of_rules(&rules);
        found.push(rules);
    }
    found.retain(CodexRules::sets_any);
    found.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(found)
}

/// Why Codex may not read the project with `rules` as they are, if one has no yes.
pub(super) fn wait(rules: &[CodexRules]) -> Option<(String, &'static str)> {
    let waiting: Vec<&CodexRules> = rules.iter().filter(|r| r.approval != Approval::Approved).collect();
    let first = waiting.first()?;
    let more = if waiting.len() > 1 { format!(" and {} more", waiting.len() - 1) } else { String::new() };
    let changed = if waiting.iter().all(|r| r.approval == Approval::Changed) { " changed since your yes and" } else { "" };
    let why = format!("{}{more}{changed} can let commands run outside Codex's sandbox without asking you", first.path().display());
    Some((why, "In Kael, /hooks shows what is in there, and /hooks trust says yes to it, to this project's hooks and to its Claude settings"))
}
