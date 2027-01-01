//! The chats that were started in a provider's own app (Claude Code, Codex, Antigravity, Grok),
//! read from its history files into the turns a Kael session holds. The files are only read: Kael
//! goes on in a copy that the provider's CLI makes ([`crate::domain::own_chat::OwnChat`]). Typed
//! readers for exactly the fields used; a line that does not fit is skipped, so a format change
//! loses detail, never the chat.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

mod antigravity;
mod calls;
mod claude;
mod codex;
mod grok;
mod lines;
mod printed;
#[cfg(test)]
mod tests;
mod turns;

use kael_backend::ProviderId;
use lines::Part;
use turns::plain;

use crate::domain::own_chat::{app_name, ChatNow, OwnChat};
use crate::domain::turn_record::TurnRecord;
use crate::infrastructure::session_file;

/// The app a chat was started in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    ClaudeCode,
    Codex,
    Antigravity,
    Grok,
}

impl Source {
    pub const ALL: [Self; 4] = [Self::ClaudeCode, Self::Codex, Self::Antigravity, Self::Grok];

    pub fn label(self) -> &'static str {
        app_name(self.provider())
    }

    pub fn provider(self) -> ProviderId {
        match self {
            Self::ClaudeCode => ProviderId::Claude,
            Self::Codex => ProviderId::Codex,
            Self::Antigravity => ProviderId::Gemini,
            Self::Grok => ProviderId::Grok,
        }
    }

    /// The app whose chats `provider` goes on with.
    pub fn of(provider: ProviderId) -> Option<Self> {
        Self::ALL.into_iter().find(|s| s.provider() == provider)
    }
}

/// The folder each app keeps its files in.
#[derive(Debug, Clone)]
pub struct Homes {
    pub claude: PathBuf,
    pub codex: PathBuf,
    pub antigravity: PathBuf,
    pub grok: PathBuf,
}

impl Homes {
    /// The apps' folders under the person's `home`, or where the variable of an app says.
    pub fn of(home: &Path, env: &dyn Fn(&str) -> Option<String>) -> Self {
        let at = |name: &str, usual: &str| env(name).filter(|v| !v.is_empty()).map_or_else(|| home.join(usual), PathBuf::from);
        Self { claude: at("CLAUDE_CONFIG_DIR", ".claude"), codex: at("CODEX_HOME", ".codex"), antigravity: home.join(".gemini/antigravity-cli"), grok: at("GROK_HOME", ".grok") }
    }
}

/// What a list says of a chat.
struct About {
    id: String,
    /// The first message.
    first: String,
    /// What it is called in its app.
    name: Option<String>,
}

/// One chat of the project in an app's own history.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub source: Source,
    /// What the app calls it.
    pub id: String,
    /// The file or folder it is kept in.
    pub path: PathBuf,
    pub modified_ms: u64,
    /// Its name in the app, else its first message, on one line.
    pub title: String,
    /// The title is the name it has in the app.
    pub named: bool,
}

/// Most chats listed of one app.
pub const MAX_FOUND: usize = 1000;
/// Most Codex files looked into (their folder is shared by every project).
const MAX_CODEX_SCANNED: usize = 2000;
/// Most characters of a title.
const TITLE_CHARS: usize = 200;
/// How Kael's own notes after a message begin, by its name and the one it had before: it sends
/// them with every message, and nobody else does.
const KAELS_NOTES: [&str; 2] = ["\n\n(kael: ", "\n\n(jev-code: "];

fn has_kaels_note(prompt: &str) -> bool {
    KAELS_NOTES.iter().any(|note| prompt.contains(note))
}

/// What an app may call a chat: a plain name, which stays in its folder, and which no CLI takes for
/// one of its options.
fn is_an_id(id: &str) -> bool {
    !id.starts_with('-') && !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
}

fn modified_ms(path: &Path) -> u64 {
    std::fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_millis() as u64)
}

/// The file whose time says when the chat was last used.
fn conversation(source: Source, path: &Path) -> PathBuf {
    match source {
        Source::ClaudeCode | Source::Codex => path.to_path_buf(),
        Source::Antigravity => antigravity::conversation(path),
        Source::Grok => path.join(grok::CONVERSATION),
    }
}

/// Claude Code keeps a project's histories in `~/.claude/projects/<path with every
/// non-alphanumeric character turned into "-">/`.
pub fn claude_project_dir(claude_home: &Path, project: &Path) -> PathBuf {
    claude_home.join("projects").join(claude_name(&session_file::project_key(project)))
}

/// A path as Claude Code names the folder of its chats. It counts characters as JavaScript does,
/// where an emoji is two, and does not write Windows paths in their long form (`\\?\C:\`).
fn claude_name(path: &str) -> String {
    let path = path.strip_prefix(r"\\?\").unwrap_or(path);
    path.encode_utf16().map(|unit| u8::try_from(unit).map(char::from).ok().filter(char::is_ascii_alphanumeric).unwrap_or('-')).collect()
}

/// A longer name is cut here, and something that Claude Code works out from the whole follows.
const CLAUDE_NAME: usize = 200;

/// The folders that can have the chats of `project`.
fn claude_dirs(claude_home: &Path, project: &Path) -> Vec<PathBuf> {
    let dir = claude_project_dir(claude_home, project);
    let name = dir.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let Some(start) = name.get(..CLAUDE_NAME).filter(|_| name.len() > CLAUDE_NAME) else { return vec![dir] };
    let start = format!("{start}-");
    std::fs::read_dir(claude_home.join("projects")).into_iter().flatten().flatten().filter(|e| e.file_name().to_string_lossy().starts_with(&start)).map(|e| e.path()).collect()
}

fn claude_files(dir: &Path) -> Vec<PathBuf> {
    let is_chat = |p: &PathBuf| p.extension().is_some_and(|x| x == "jsonl") && !p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("agent-"));
    std::fs::read_dir(dir).into_iter().flatten().filter_map(|e| e.ok().map(|e| e.path())).filter(is_chat).collect()
}

/// The chats of `project` that were started in `apps`, newest first, without those Kael had
/// itself: `kaels` are the ids it knows of.
pub fn discover(homes: &Homes, project: &Path, apps: &[Source], kaels: &HashSet<String>) -> Vec<Found> {
    let key = session_file::project_key(project);
    let is_project = |folder: &Path| session_file::project_key(folder) == key;
    let is_elsewhere = |folder: &Path| folder.is_dir() && !Path::new(&session_file::project_key(folder)).starts_with(&key);
    let mut files: Vec<(Source, PathBuf, Option<codex::Meta>)> = Vec::new();
    let codex_files = std::cell::OnceCell::new();
    for source in apps {
        match source {
            Source::ClaudeCode => files.extend(claude_dirs(&homes.claude, project).iter().flat_map(|dir| claude_files(dir)).map(|p| (*source, p, None))),
            Source::Codex => {
                let mut rollouts: Vec<_> = codex_files.get_or_init(|| codex::Rollouts::of(&homes.codex)).now().iter().map(|p| (modified_ms(p), p)).collect();
                rollouts.sort_unstable_by(|a, b| b.cmp(a));
                let newest = rollouts.into_iter().take(MAX_CODEX_SCANNED).map(|(_, p)| p.clone());
                files.extend(codex::codex_threads(newest, is_project).into_iter().map(|(p, meta)| (*source, p, Some(meta))));
            }
            Source::Antigravity => files.extend(antigravity::antigravity_chats(&homes.antigravity, &is_project, kaels).into_iter().map(|p| (*source, p, None))),
            Source::Grok => files.extend(grok::grok_chats(&homes.grok.join("sessions"), &is_project).into_iter().map(|p| (*source, p, None))),
        }
    }
    let mut files: Vec<_> = files.into_iter().map(|(source, path, meta)| (modified_ms(&conversation(source, &path)), source, path, meta)).collect();
    files.sort_by(|(a, _, one, _), (b, _, other, _)| b.cmp(a).then_with(|| one.cmp(other)));
    let names = if apps.contains(&Source::Codex) { codex::codex_names(&homes.codex) } else { Default::default() };
    let mut left: Vec<(Source, usize)> = apps.iter().map(|app| (*app, MAX_FOUND)).collect();
    files
        .into_iter()
        .filter_map(|(modified_ms, source, path, meta)| {
            let left = left.iter_mut().find(|(app, left)| *app == source && *left > 0).map(|(_, left)| left)?;
            let about = match source {
                Source::ClaudeCode => claude::claude_about(&path, &is_elsewhere),
                Source::Codex => codex::codex_about(&path, meta?, &names, &codex_files),
                Source::Antigravity => antigravity::antigravity_about(&path),
                Source::Grok => grok::grok_about(&path),
            }?;
            if kaels.contains(&about.id) || !is_an_id(&about.id) || has_kaels_note(&about.first) {
                return None;
            }
            *left -= 1;
            let name = about.name.filter(|n| !n.trim().is_empty());
            let named = name.is_some();
            let title = name.unwrap_or(about.first);
            let title = plain(&title).split_whitespace().collect::<Vec<_>>().join(" ").chars().take(TITLE_CHARS).collect();
            Some(Found { source, id: about.id, path, modified_ms, title, named })
        })
        .collect()
}

fn read(source: Source, path: &Path, project: &Path, part: Part) -> std::io::Result<ChatNow> {
    match source {
        Source::ClaudeCode => claude::claude_turns(path, project, part),
        Source::Codex => codex::codex_turns(path, project, part),
        Source::Antigravity => antigravity::antigravity_turns(path, project, part),
        Source::Grok => grok::grok_turns(path, project, part),
    }
}

/// The whole conversation of a chat about `project`.
pub fn load(source: Source, path: &Path, project: &Path) -> Result<Vec<TurnRecord>, String> {
    load_all(source, path, project).map(|chat| chat.turns)
}

fn load_all(source: Source, path: &Path, project: &Path) -> Result<ChatNow, String> {
    let mut chat = read(source, path, project, Part::Whole).map_err(|e| e.to_string())?;
    if chat.turns.is_empty() {
        return Err("no conversation found in that history".to_string());
    }
    let mut links = Links { project: std::fs::canonicalize(project).unwrap_or_else(|_| project.to_path_buf()), known: HashMap::new() };
    chat.turns.iter_mut().map(|turn| &mut turn.shown.files).chain([&mut chat.files]).for_each(|files| files.follow_links(|path| links.end_of(path)));
    Ok(chat)
}

/// Where the links in a project lead: a rule goes by the name of a file, and a link has another.
struct Links {
    project: PathBuf,
    known: HashMap<String, Option<String>>,
}

/// A longer text is no path.
const LONGEST_PATH: usize = 1024;

impl Links {
    /// The path of the file at `path`, when it is another one.
    fn end_of(&mut self, path: &str) -> Option<String> {
        if path.len() > LONGEST_PATH || path.starts_with(['-', '~']) {
            return None;
        }
        let project = &self.project;
        let read = |path: &str| {
            let written = project.join(path.trim_end_matches([',', ';', ':', ')', '.']));
            let real = std::fs::canonicalize(&written).ok().filter(|real| *real != written)?;
            let real = real.strip_prefix(project).unwrap_or(&real).to_string_lossy().into_owned();
            (!real.is_empty()).then_some(real)
        };
        self.known.entry(path.to_string()).or_insert_with(|| read(path)).clone()
    }
}

/// How much of the end of a conversation a preview reads.
const PREVIEW: u64 = 1024 * 1024;
/// The same where the last turn alone is longer.
const LONG_PREVIEW: u64 = 32 * 1024 * 1024;

/// The last turns of a chat, quickly.
pub fn last_turns(source: Source, path: &Path) -> Vec<TurnRecord> {
    let end = |bytes| read(source, path, Path::new(""), Part::End(bytes)).map(|chat| chat.turns).unwrap_or_default();
    let turns = end(PREVIEW);
    if turns.is_empty() { end(LONG_PREVIEW) } else { turns }
}

/// What `chat` holds now; `None` when it can't be read any more.
pub fn chat_now(chat: &OwnChat, project: &Path) -> Option<ChatNow> {
    let path = match chat.provider {
        ProviderId::Codex => codex::newest(&chat.path, &chat.thread),
        _ => chat.path.clone(),
    };
    let now = load_all(Source::of(chat.provider)?, &path, project).ok()?;
    let started_in = (chat.provider == ProviderId::Grok).then(|| grok::started_in(&path)).flatten();
    Some(ChatNow { started_in, ..now })
}
