//! Which files hold a secret, which run commands later or say what an AI may do, and what may be
//! deleted.

use std::path::{Component, Path, PathBuf};

use crate::domain::auto_skip::{Refusal, Why};
use crate::domain::grantable::{glob_matches, normalize_path, strip_home_prefix, Places, SENSITIVE_FOLDERS};

/// What a file is to auto mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    /// Holds a key, a password or a login: neither shown nor changed.
    Secret,
    /// Runs commands later, or says what an AI may do: read, but not changed.
    RunsLater,
}

/// Secrets in the home folder: the file, or everything in the folder.
const SECRET_AT_HOME: &[&str] = &[
    ".ssh", ".gnupg", ".aws", ".kube", ".azure", ".password-store", ".docker/config.json", ".netrc", "_netrc", ".git-credentials", ".npmrc", ".pypirc",
    ".kael.env", ".jev-router.env", ".claude.json", ".claude/.credentials.json", ".codex/auth.json", ".grok/auth.json", ".gemini/oauth_creds.json",
    ".gemini/antigravity-cli/oauth_creds.json", ".gemini/antigravity-cli/antigravity-oauth-token",
    ".local/state/kael/grok-key-home/auth.json", ".cargo/credentials", ".cargo/credentials.toml", ".gem/credentials", ".config/gh", ".config/gcloud",
    ".config/op", ".config/google-chrome", ".config/chromium", ".mozilla", ".local/share/keyrings", "library/keychains", "library/cookies",
    "library/application support/google/chrome", "library/application support/firefox",
];

/// Files in those folders that hold none.
const NO_SECRET: &[&str] = &[".ssh/config", ".ssh/known_hosts", ".ssh/authorized_keys", ".ssh/allowed_signers", ".aws/config", ".config/gh/config.yml"];

/// Files of a project that hold logins, wherever they are.
const SECRET_NAMES: &[&str] = &[".kael.env", ".jev-router.env", ".netrc", ".git-credentials", ".pypirc"];
const SECRET_FOLDERS: &[&str] = &[".ssh", ".gnupg", ".aws", ".password-store"];

/// In the home folder: what the shell, git, the desktop or an AI's CLI reads when it starts.
const RUNS_LATER_AT_HOME: &[&str] = &[
    ".bashrc", ".bash_profile", ".bash_login", ".bash_logout", ".bash_aliases", ".profile", ".zshrc", ".zshenv", ".zprofile", ".zlogin", ".zlogout",
    ".inputrc", ".envrc", ".gitconfig", ".config/git", ".config/fish", ".config/autostart", ".config/systemd", "library/launchagents", ".docker",
    ".claude", ".codex", ".grok", ".kael", ".agents", ".config/kael", ".local/state/kael", ".gemini/settings.json", ".gemini/gemini.md", ".gemini/config",
    ".gemini/policies", ".gemini/antigravity/mcp_config.json", ".gemini/antigravity-cli/settings.json", ".gemini/antigravity-cli/mcp_config.json",
    ".gemini/antigravity-cli/hooks.json",
];

/// What the AIs keep there for themselves while they work: plans, notes and to-do lists.
const THEIR_OWN: &[&str] = &[".claude/plans", ".claude/projects", ".claude/todos", ".claude/tasks", ".codex/memories"];

/// The same in a project, in any folder of it.
const RUNS_LATER_NAMES: &[&str] = &[".mcp.json", ".envrc", ".npmrc"];
const RUNS_LATER_PAIRS: &[(&str, &str)] = &[
    (".git", "hooks"), (".git", "config"), (".claude", "settings.json"), (".claude", "settings.local.json"), (".kael", "hooks.json"), (".kael", "team.json"),
    (".codex", "config.toml"), (".codex", "hooks.json"), (".codex", "rules"), (".grok", "config.toml"), (".grok", "hooks"), (".gemini", "settings.json"),
    (".agents", "hooks.json"), (".agents", "mcp_config.json"), (".agents", "plugins"),
];

/// Folders outside the project that only hold what a program can fetch or build again.
const CACHES: &[&str] = &[".cache", "library/caches", ".npm/_cacache", ".npm/_npx", ".cargo/registry", ".cargo/git", "library/developer/xcode/deriveddata"];

/// Files that git usually does not have, so that nothing brings them back.
const NOT_IN_GIT: &[&str] = &[".env", ".env.local", ".env.development", ".env.production", ".env.staging", ".env.test"];

/// The files a call names, against the project, the home folder and the disk.
pub(super) struct Ground<'a> {
    pub places: &'a Places,
    home: PathBuf,
}

/// The names of a path, in lower case.
fn names(path: &Path) -> Vec<String> {
    path.components().filter_map(|c| if let Component::Normal(n) = c { Some(n.to_string_lossy().to_lowercase()) } else { None }).collect()
}

/// Whether `part` of a path is `name`, or a wildcard that stands for it. A lone `*` stands for
/// every name that is not hidden.
fn is(part: &str, name: &str) -> bool {
    if !part.is_empty() && part.chars().all(|c| c == '*') { !name.starts_with('.') } else { glob_matches(part, name) }
}

/// Whether the path `parts` is `entry` or in it.
fn within(parts: &[String], entry: &str) -> bool {
    let entry: Vec<&str> = entry.split('/').collect();
    parts.len() >= entry.len() && entry.iter().zip(parts).all(|(name, part)| is(part, name))
}

fn within_any(parts: &[String], entries: &[&str]) -> bool {
    entries.iter().any(|entry| within(parts, entry))
}

/// One of [`NO_SECRET`] or a public key, by its full name: a wildcard takes the secrets along.
fn shown_freely(parts: &[String]) -> bool {
    let path = parts.join("/");
    NO_SECRET.contains(&path.as_str()) || (parts.len() == 2 && parts[0] == ".ssh" && parts[1].ends_with(".pub") && !parts[1].contains(['*', '?', '[']))
}

fn secret_at_home(parts: &[String]) -> bool {
    within_any(parts, SECRET_AT_HOME) && !shown_freely(parts)
}

/// The home folder `parts` is in, of whomever: what comes after it.
fn in_some_home(parts: &[String]) -> Option<&[String]> {
    match parts {
        [top, _, rest @ ..] if top == "home" || top == "users" => Some(rest),
        [top, rest @ ..] if top == "root" => Some(rest),
        _ => None,
    }
}

impl<'a> Ground<'a> {
    /// With no home folder known, `~/.ssh` still means one.
    pub fn new(places: &'a Places) -> Self {
        let home = places.home.clone().unwrap_or_else(|| PathBuf::from("/home/unknown"));
        Self { places, home }
    }

    pub fn home(&self) -> &Path {
        &self.home
    }

    /// The path `raw` names from `folder`; `None` for an empty one.
    pub fn resolve(&self, raw: &str, folder: &Path) -> Option<PathBuf> {
        let raw = raw.trim().trim_matches(['\'', '"']);
        if raw.is_empty() {
            return None;
        }
        if let Some(rest) = strip_home_prefix(raw) {
            let other = raw.strip_prefix('~').and_then(|r| r.split(['/', '\\']).next()).filter(|name| !name.is_empty() && !raw.starts_with('$'));
            let home = other.map_or_else(|| self.home.clone(), |name| Path::new("/home").join(name));
            return Some(normalize_path(&home.join(rest.replace('\\', "/"))));
        }
        let raw = raw.strip_prefix("$PWD/").or_else(|| raw.strip_prefix("${PWD}/")).unwrap_or(raw);
        let path = Path::new(raw);
        Some(normalize_path(&if path.is_absolute() { path.to_path_buf() } else { folder.join(path) }))
    }

    /// `path` as it is written, and where the disk says it really is: a link on the way leads
    /// somewhere else, also to what isn't there yet.
    fn really(&self, path: &Path) -> Vec<PathBuf> {
        let disk = &self.places.disk.0;
        let mut all = vec![path.to_path_buf()];
        let real = disk.real_path(path).or_else(|| {
            path.ancestors().skip(1).find_map(|up| Some(normalize_path(&disk.real_path(up)?.join(path.strip_prefix(up).ok()?))))
        });
        all.extend(real.filter(|real| real != path));
        all.extend(path.ancestors().skip(1).filter(|up| disk.is_symlink(up)).filter_map(|up| Some(normalize_path(&disk.real_path(up)?.join(path.strip_prefix(up).ok()?)))));
        all.dedup();
        all
    }

    fn is_in(&self, path: &Path, folder: &Path) -> bool {
        path.starts_with(folder) || self.places.disk.0.real_path(folder).is_some_and(|real| path.starts_with(real))
    }

    pub fn in_project(&self, path: &Path) -> bool {
        self.is_in(path, &self.places.project)
    }

    /// In a temporary folder, and not that folder itself.
    fn in_temp(&self, path: &Path) -> bool {
        let shared = ["/tmp", "/private/tmp", "/var/tmp", "/dev/shm"].map(Path::new);
        std::iter::once(self.places.temp.as_path()).chain(shared).any(|temp| temp.components().count() > 1 && self.is_in(path, temp) && path != temp)
    }

    fn at_home<'p>(&self, path: &Path, parts: &'p [String]) -> Option<&'p [String]> {
        let own = [Some(self.home.clone()), self.places.disk.0.real_path(&self.home)];
        let own = own.into_iter().flatten().find(|home| path.starts_with(home)).map(|home| &parts[names(&home).len().min(parts.len())..]);
        own.or_else(|| in_some_home(parts).filter(|_| !self.in_temp(path)))
    }

    pub fn kind(&self, path: &Path) -> Option<Kind> {
        let kinds: Vec<Kind> = self.really(path).iter().filter_map(|path| self.kind_of(path)).collect();
        kinds.iter().copied().find(|kind| *kind == Kind::Secret).or_else(|| kinds.first().copied())
    }

    /// The home folder itself can be the project: its settings then stay what they are. A file named
    /// `.git` says where the hooks and the settings of a worktree are.
    fn kind_of(&self, path: &Path) -> Option<Kind> {
        let parts = names(path);
        let (at_home, in_project) = (self.at_home(path, &parts), self.in_project(path));
        let only_project = in_project && !self.is_in(&self.home, &self.places.project);
        if at_home.is_some_and(secret_at_home) {
            return Some(Kind::Secret);
        }
        if at_home.is_none() && !in_project && self.in_temp(path) {
            return None;
        }
        let inside = path.strip_prefix(&self.places.project).ok().filter(|_| in_project).map(names);
        let inner = inside.as_deref().unwrap_or(&parts);
        let shown_freely = at_home.is_some_and(shown_freely);
        let named = |list: &[&str]| inner.iter().any(|part| part != "*" && list.iter().any(|name| is(part, name)));
        if !shown_freely && (named(SECRET_NAMES) || named(SECRET_FOLDERS) || (!in_project && named(SENSITIVE_FOLDERS))) {
            return Some(Kind::Secret);
        }
        let system: &[String] = if parts.first().is_some_and(|top| top == "private") { &parts[1..] } else { &parts };
        if system.first().is_some_and(|top| is(top, "etc")) {
            let secret = system.get(1).is_some_and(|name| ["shadow", "gshadow", "master.passwd"].iter().any(|s| is(name, s)));
            return Some(if secret { Kind::Secret } else { Kind::RunsLater });
        }
        let later_at_home = !only_project && at_home.is_some_and(|rest| within_any(rest, RUNS_LATER_AT_HOME) && !within_any(rest, THEIR_OWN));
        let pairs = |parts: &[String]| parts.windows(2).any(|w| RUNS_LATER_PAIRS.iter().any(|(a, b)| is(&w[0], a) && is(&w[1], b)));
        let later_here = named(RUNS_LATER_NAMES) || pairs(&parts) || shown_freely || parts.last().is_some_and(|name| name == ".git");
        (later_at_home || later_here).then_some(Kind::RunsLater)
    }

    /// Whether `folder` has one of the known secrets somewhere in it, so that a copy of all of it
    /// takes that along.
    pub fn holds_a_secret(&self, folder: &Path) -> bool {
        let parts = names(folder);
        let Some(rest) = self.at_home(folder, &parts).filter(|_| !self.in_project(folder)) else { return false };
        SECRET_AT_HOME.iter().any(|entry| {
            let entry: Vec<&str> = entry.split('/').collect();
            entry.len() > rest.len() && entry.iter().zip(rest).all(|(name, part)| is(part, name))
        })
    }

    pub fn shows(&self, path: &Path) -> Refusal {
        Refusal::new(Why::Secret, format!("would read a key, a password or a login ({})", self.short(path)))
    }

    pub fn changes(&self, path: &Path) -> Refusal {
        let what = match self.kind(path) {
            Some(Kind::Secret) => "changes a file with keys or logins",
            _ => "changes a file that can run commands later or says what an AI may do",
        };
        Refusal::new(Why::RunsLater, format!("{what} ({})", self.short(path)))
    }

    /// Why `path` is not deleted; `None` when it may be: in the project, where git or `/undo` has
    /// it, in a temporary folder, or a cache.
    pub fn deletes(&self, path: &Path, all_in_it: bool) -> Option<Refusal> {
        self.really(path).iter().find_map(|path| self.deletes_really(path, all_in_it))
    }

    /// `x/*` takes what is in `x`.
    fn deletes_really(&self, path: &Path, all_in_it: bool) -> Option<Refusal> {
        let refusal = |what: String| Some(Refusal::new(Why::CannotUndo, what));
        let everything = path.file_name().is_some_and(|name| matches!(&*name.to_string_lossy(), "*" | ".*" | "{*,.*}"));
        let target = if everything { path.parent().unwrap_or(path) } else { path };
        if all_in_it && self.is_in(&self.places.project, target) {
            return refusal(format!("deletes the whole project ({})", self.short(target)));
        }
        if self.in_project(path) {
            let parts = path.strip_prefix(&self.places.project).map(names).unwrap_or_else(|_| names(path));
            if let Some(at) = parts.iter().position(|part| part == ".git") {
                let left_over = parts.get(at + 1).is_some_and(|name| name.ends_with(".lock") || ["worktrees", "rebase-merge", "rebase-apply", "merge_head"].contains(&name.as_str()))
                    || parts.last().is_some_and(|name| name.ends_with(".lock"));
                return if left_over { None } else { refusal("deletes git's own data, and with it commits that are nowhere else".into()) };
            }
            let name = parts.last().map(String::as_str).unwrap_or_default();
            if NOT_IN_GIT.contains(&name) {
                return refusal(format!("deletes {name}, which git usually doesn't have"));
            }
            return None;
        }
        let holds = |inner: &Path| self.is_in(inner, target);
        if self.in_temp(path) && !holds(&self.home) {
            return None;
        }
        let parts = names(path);
        if self.at_home(path, &parts).is_some_and(|rest| CACHES.iter().any(|cache| within(rest, cache))) {
            return None;
        }
        refusal(format!("deletes something outside the project, where nothing brings it back ({})", self.short(path)))
            .map(|refusal| refusal.instead(format!("Delete only in {}.", self.places.project.display())))
    }

    /// A path as the person writes it.
    fn short(&self, path: &Path) -> String {
        match path.strip_prefix(&self.home) {
            Ok(rest) if !rest.as_os_str().is_empty() => format!("~/{}", rest.display()),
            _ => path.strip_prefix(&self.places.project).ok().filter(|rest| !rest.as_os_str().is_empty()).unwrap_or(path).display().to_string(),
        }
    }
}
