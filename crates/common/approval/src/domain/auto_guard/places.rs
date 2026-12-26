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
    ".ssh", ".gnupg", ".aws", ".kube", ".azure", ".password-store", ".docker/config.json", ".netrc", "_netrc", ".git-credentials", ".npmrc", ".pypirc", ".pgpass", ".my.cnf", ".vault-token",
    ".terraform.d/credentials.tfrc.json", ".s3cfg", ".boto", ".m2/settings.xml", ".gradle/gradle.properties", ".fly/config.yml", ".wrangler", ".cargo/credentials", ".cargo/credentials.toml", ".gem/credentials",
    ".config/gh", ".config/glab-cli", ".config/gcloud", ".config/op", ".config/rclone", ".config/heroku", ".huggingface/token", ".cache/huggingface/token",
    ".bash_history", ".zsh_history", ".config/google-chrome", ".config/chromium", ".mozilla", ".local/share/keyrings", "library/keychains", "library/cookies",
    "library/application support/google/chrome", "library/application support/firefox",
    ".kael.env", ".jev-router.env", ".local/state/kael/grok-key-home/auth.json", ".claude.json", ".claude/.credentials.json", ".codex/auth.json", ".grok/auth.json", ".gemini/oauth_creds.json",
    ".gemini/antigravity-cli/oauth_creds.json", ".gemini/antigravity-cli/antigravity-oauth-token", ".local/share/opencode/auth.json",
];

/// Files in those folders that hold none.
const NO_SECRET: &[&str] = &[".ssh/config", ".ssh/known_hosts", ".ssh/authorized_keys", ".ssh/allowed_signers", ".aws/config", ".config/gh/config.yml", ".config/glab-cli/aliases.yml"];

/// Files of a project that hold logins, wherever they are.
const SECRET_NAMES: &[&str] = &[".kael.env", ".jev-router.env", ".netrc", ".git-credentials", ".pypirc"];
const SECRET_FOLDERS: &[&str] = &[".ssh", ".gnupg", ".aws", ".password-store"];

/// In the home folder: what the shell, git, the desktop or an AI's CLI reads when it starts.
const RUNS_LATER_AT_HOME: &[&str] = &[
    ".bashrc", ".bash_profile", ".bash_login", ".bash_logout", ".bash_aliases", ".profile", ".zshrc", ".zshenv", ".zprofile", ".zlogin", ".zlogout",
    ".oh-my-zsh", ".config/zsh", ".inputrc", ".envrc", ".gitconfig", ".config/git", ".config/fish", ".config/autostart", ".config/systemd", "library/launchagents", ".docker",
    ".vimrc", ".config/nvim", ".tmux.conf", ".config/tmux", ".cargo/config.toml", ".cursor/mcp.json", ".config/claude", "library/application support/claude",
    ".claude", ".codex", ".grok", ".kael", ".agents", ".config/kael", ".local/state/kael", ".gemini/settings.json", ".gemini/gemini.md", ".gemini/config",
    ".gemini/policies", ".gemini/antigravity/mcp_config.json", ".gemini/antigravity-cli/settings.json", ".gemini/antigravity-cli/mcp_config.json",
    ".gemini/antigravity-cli/hooks.json",
];

/// What the AIs keep there for themselves while they work: plans, notes and to-do lists.
const THEIR_OWN: &[&str] = &[".claude/plans", ".claude/projects", ".claude/todos", ".claude/tasks", ".codex/memories"];
/// What of it an AI may delete, one file at a time: the rest are the person's conversations.
const THEIR_OWN_NOTES: &[&str] = &[".claude/plans/*", ".claude/projects/*/memory/*", ".claude/todos/*", ".claude/tasks/*", ".codex/memories/*"];

/// The same in a project, in any folder of it.
const RUNS_LATER_NAMES: &[&str] = &[".mcp.json", ".envrc", ".npmrc"];
const RUNS_LATER_PAIRS: &[(&str, &str)] = &[
    (".claude", "settings.json"), (".claude", "settings.local.json"), (".kael", "hooks.json"), (".kael", "team.json"),
    (".codex", "config.toml"), (".codex", "hooks.json"), (".codex", "rules"), (".grok", "config.toml"), (".grok", "hooks"), (".gemini", "settings.json"),
    (".agents", "hooks.json"), (".agents", "mcp_config.json"), (".agents", "plugins"), (".claude", "hooks"), (".cursor", "mcp.json"), (".vscode", "mcp.json"),
];
/// Folders of a project that say what an AI may do, when all of one is taken away or put there.
const AI_FOLDERS: &[&str] = &[".claude", ".codex", ".grok", ".kael", ".gemini"];

/// Folders of the system besides `/etc` with what it starts by itself.
const RUNS_LATER_ON_THE_SYSTEM: &[&str] = &["library/launchdaemons", "library/launchagents", "lib/systemd", "usr/lib/systemd", "var/spool/cron"];

/// Folders of a project with files made up for tests or to show how, which nothing reads for real.
const MADE_UP: &[&str] = &["test", "tests", "__tests__", "testdata", "fixtures", "__fixtures__", "example", "examples", "samples"];

/// Ends of files with a program's source, which a folder called `credentials` can be full of.
const SOURCES: &[&str] = &["rs", "go", "py", "js", "ts", "tsx", "jsx", "java", "kt", "rb", "php", "c", "h", "cpp", "cs", "swift", "scala", "ex", "exs", "md"];

/// Folders outside the project that only hold what a program can fetch or build again.
const CACHES: &[&str] = &[
    ".cache", "library/caches", ".npm/_cacache", ".npm/_npx", ".npm/_logs", ".yarn/cache", ".yarn/berry/cache", ".pnpm-store", ".local/share/pnpm/store", "library/pnpm/store", ".bun/install/cache",
    ".cargo/registry", ".cargo/git", ".gradle/caches", ".m2/repository", "go/pkg/mod", ".nuget/packages", "library/developer/xcode/deriveddata",
];
const SYSTEM_CACHES: &[&str] = &["var/lib/apt/lists", "var/cache"];

/// Files that git usually does not have, so that nothing brings them back.
const NOT_IN_GIT: &[&str] = &[".env", ".env.local", ".env.development", ".env.production", ".env.staging", ".env.test"];

/// The files a call names, against the project, the home folder and the disk.
pub(super) struct Ground<'a> {
    pub places: &'a Places,
    home: PathBuf,
    /// The folder with the repository the project is in: Kael can be started further down.
    root: PathBuf,
    /// Where these three really are, when a link leads there.
    real_home: Option<PathBuf>,
    real_project: Option<PathBuf>,
    real_root: Option<PathBuf>,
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
    parts.len() >= entry.len() && entry.iter().zip(parts).all(|(name, part)| *name == "*" || is(part, name))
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

/// Hooks and settings of git, also those of a submodule or of another worktree, or `.git` itself.
fn of_git(parts: &[String]) -> bool {
    let Some(at) = parts.iter().position(|part| is(part, ".git")) else { return false };
    let inner = &parts[at + 1..];
    let is_a_sample = inner.last().is_some_and(|name| name.ends_with(".sample"));
    let its_history = inner.first().is_some_and(|part| matches!(part.as_str(), "refs" | "logs" | "objects"));
    let sets_up = || inner.is_empty() || inner.iter().any(|part| is(part, "hooks")) || inner.last().is_some_and(|name| is(name, "config") || is(name, "config.worktree"));
    !its_history && !is_a_sample && sets_up()
}

/// Whether `inner`, a path in the project, is below a folder of [`MADE_UP`] files.
fn made_up(inner: &[String]) -> bool {
    inner.iter().rev().skip(1).any(|part| MADE_UP.contains(&part.as_str()))
}

fn is_source(path: &Path) -> bool {
    path.extension().is_some_and(|end| SOURCES.contains(&&*end.to_string_lossy().to_ascii_lowercase()))
}

impl<'a> Ground<'a> {
    /// With no home folder known, `~/.ssh` still means one.
    pub fn new(places: &'a Places) -> Self {
        let home = places.home.clone().unwrap_or_else(|| PathBuf::from("/home/unknown"));
        let disk = &places.disk.0;
        let has_git = |folder: &&Path| disk.real_path(&folder.join(".git")).is_some();
        let above = places.project.ancestors().take_while(|folder| folder.components().count() > 1 && !home.starts_with(folder)).find(has_git);
        let root = above.unwrap_or(&places.project).to_path_buf();
        let (real_home, real_project, real_root) = (disk.real_path(&home), disk.real_path(&places.project), disk.real_path(&root));
        Self { places, home, root, real_home, real_project, real_root }
    }

    /// The top of the repository the project is in, or the project where there is none.
    #[expect(dead_code, reason = "for `git rev-parse --show-toplevel` in the walk through a command")]
    pub fn root(&self) -> &Path {
        &self.root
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
        path.starts_with(&self.places.project) || self.real_project.as_deref().is_some_and(|real| path.starts_with(real))
    }

    /// In the repository the project is in.
    fn in_repository(&self, path: &Path) -> bool {
        self.in_project(path) || path.starts_with(&self.root) || self.real_root.as_deref().is_some_and(|real| path.starts_with(real))
    }

    /// In another working copy that git made: what is committed there, a repository has.
    fn in_a_worktree(&self, path: &Path) -> bool {
        let disk = &self.places.disk.0;
        path.ancestors().skip(1).take_while(|folder| !self.home.starts_with(folder)).any(|folder| {
            let link = folder.join(".git");
            disk.real_path(&link).is_some() && !disk.is_dir(&link)
        })
    }

    /// In a temporary folder, and not that folder itself.
    fn in_temp(&self, path: &Path) -> bool {
        let shared = ["/tmp", "/private/tmp", "/var/tmp", "/dev/shm"].map(Path::new);
        std::iter::once(self.places.temp.as_path()).chain(shared).any(|temp| temp.components().count() > 1 && self.is_in(path, temp) && path != temp)
    }

    fn at_home<'p>(&self, path: &Path, parts: &'p [String]) -> Option<&'p [String]> {
        let own = [Some(self.home.as_path()), self.real_home.as_deref()].into_iter().flatten().find(|home| path.starts_with(home));
        let own = own.map(|home| &parts[names(home).len().min(parts.len())..]);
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
        if inside.is_some() && made_up(inner) {
            return None;
        }
        let named = |list: &[&str]| inner.iter().any(|part| part != "*" && list.iter().any(|name| is(part, name)));
        let may_hold_some = !self.in_repository(path) && !is_source(path) && !at_home.is_some_and(|rest| within_any(rest, CACHES));
        if !shown_freely && ((named(SECRET_NAMES) || named(SECRET_FOLDERS)) && !(is_source(path) && at_home.is_some_and(|rest| within_any(rest, CACHES))) || (may_hold_some && named(SENSITIVE_FOLDERS))) {
            return Some(Kind::Secret);
        }
        let system: &[String] = if parts.first().is_some_and(|top| top == "private") { &parts[1..] } else { &parts };
        if system.first().is_some_and(|top| is(top, "etc")) {
            let secret = system.get(1).is_some_and(|name| ["shadow", "gshadow", "master.passwd"].iter().any(|s| is(name, s)));
            return Some(if secret { Kind::Secret } else { Kind::RunsLater });
        }
        let later_at_home = !only_project && at_home.is_some_and(|rest| within_any(rest, RUNS_LATER_AT_HOME) && !within_any(rest, THEIR_OWN));
        let pairs = |parts: &[String]| parts.windows(2).any(|w| RUNS_LATER_PAIRS.iter().any(|(a, b)| is(&w[0], a) && is(&w[1], b)));
        let whole_folder = in_project && inner.len() == 1 && AI_FOLDERS.contains(&inner[0].as_str());
        let later_here = named(RUNS_LATER_NAMES) || pairs(&parts) || of_git(&parts) || whole_folder || shown_freely || within_any(system, RUNS_LATER_ON_THE_SYSTEM);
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
        Refusal::new(Why::RunsLater, format!("{what} ({})", self.short(path))).instead("Say in your answer what should be in it.")
    }

    /// Why nothing is put in place of `path`: a file with real values that git doesn't have. A new
    /// one may be made, and lines may be added or changed.
    #[expect(dead_code, reason = "for `>`, `cp` and `mv` in the walk through a command")]
    pub fn replaces(&self, path: &Path) -> Option<Refusal> {
        let name = path.file_name()?.to_string_lossy().to_lowercase();
        let replaced = NOT_IN_GIT.contains(&name.as_str()) && self.in_repository(path) && self.places.disk.0.real_path(path).is_some();
        replaced.then(|| Refusal::new(Why::CannotUndo, format!("replaces {name}, which git usually doesn't have")).instead("Add or change single lines, or write another file."))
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
        if all_in_it && (self.is_in(&self.places.project, target) || target == self.root) {
            let is_it = target == self.places.project || target == self.root;
            return refusal(format!("deletes {} ({})", if is_it { "the whole project" } else { "a folder that the project is in" }, self.short(target)));
        }
        if self.in_repository(path) {
            let base = if self.in_project(path) { &self.places.project } else { &self.root };
            return self.deletes_in_repository(&path.strip_prefix(base).map(names).unwrap_or_else(|_| names(path)), path);
        }
        let holds = |inner: &Path| self.is_in(inner, target);
        if self.in_temp(path) && !holds(&self.home) {
            return None;
        }
        let parts = names(path);
        let at_home = self.at_home(path, &parts);
        if at_home.is_some_and(|rest| within_any(rest, CACHES)) || SYSTEM_CACHES.iter().any(|cache| within(&parts, cache) && parts.len() > cache.split('/').count()) {
            return None;
        }
        if !all_in_it && at_home.is_some_and(|rest| within_any(rest, THEIR_OWN_NOTES)) {
            return None;
        }
        let of_kael = at_home.is_some_and(|rest| within(rest, ".local/state/kael"));
        if !of_kael && self.in_a_worktree(path) && !parts.iter().any(|part| part == ".git") {
            return None;
        }
        refusal(format!("deletes something outside the project, where nothing brings it back ({})", self.short(path)))
            .map(|refusal| refusal.instead(format!("Delete only in {}.", self.places.project.display())))
    }

    /// `parts` is `path` from the top of the repository, or of the project.
    fn deletes_in_repository(&self, parts: &[String], path: &Path) -> Option<Refusal> {
        let refusal = |what: String| Some(Refusal::new(Why::CannotUndo, what));
        if made_up(parts) {
            return None;
        }
        if let Some(at) = parts.iter().position(|part| part == ".git") {
            let inner = &parts[at + 1..];
            let is_a_lock = inner.last().is_some_and(|name| name.ends_with(".lock"));
            let history = inner.first().is_none_or(|name| ["objects", "refs", "logs", "packed-refs", "head", "modules", "lfs", "*"].contains(&name.as_str()));
            let hook = of_git(parts);
            return match (is_a_lock, history, hook) {
                (true, ..) => None,
                (_, true, _) => refusal("deletes git's own data, and with it commits that are nowhere else".into()),
                (_, _, true) => Some(self.changes(path)),
                _ => None,
            };
        }
        let name = parts.last().map(String::as_str).unwrap_or_default();
        if NOT_IN_GIT.contains(&name) {
            return refusal(format!("deletes {name}, which git usually doesn't have"));
        }
        None
    }

    /// A path as the person writes it.
    fn short(&self, path: &Path) -> String {
        let below = |folder: &Path| path.strip_prefix(folder).ok().filter(|rest| !rest.as_os_str().is_empty()).map(|rest| rest.display().to_string());
        if path == self.home {
            return "~".into();
        }
        let in_project = below(&self.places.project).filter(|_| !self.is_in(&self.home, &self.places.project));
        in_project.or_else(|| below(&self.home).map(|rest| format!("~/{rest}"))).unwrap_or_else(|| path.display().to_string())
    }
}
