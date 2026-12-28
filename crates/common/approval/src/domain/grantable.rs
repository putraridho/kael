//! Which folders and files an "always" may grant, judged from the project, home and temp.

use std::fmt;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use crate::domain::refusal::Refusal;
use crate::domain::tool_input::ToolInput;

/// What a grant check has to know about the disk, asked of the caller (real:
/// `approval::infrastructure::path_facts::SystemPathFacts`).
pub trait PathFacts: Send + Sync {
    /// The entry itself is a symbolic link.
    fn is_symlink(&self, path: &Path) -> bool;
    /// Where `path` really is, links resolved; `None` when it does not exist.
    fn real_path(&self, path: &Path) -> Option<PathBuf>;
    fn is_dir(&self, path: &Path) -> bool;
}

/// The disk a [`Places`] is judged on.
#[derive(Clone)]
pub struct Disk(pub Arc<dyn PathFacts>);

impl fmt::Debug for Disk {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Disk")
    }
}

/// Where rules and folder grants are judged from: the project, the home folder and the
/// system's temp folder, and the disk they are on.
#[derive(Debug, Clone)]
pub struct Places {
    pub project: PathBuf,
    pub home: Option<PathBuf>,
    pub temp: PathBuf,
    pub disk: Disk,
}

/// Folder names (lower case) that hold secrets whatever their place, besides every hidden
/// folder (`.ssh`, `.gnupg`, `.aws`, `.config`, `.local/share`, `.password-store`, `.kube`,
/// `.docker`, `.mozilla`, `.claude`, `.git`: all start with a dot).
pub(super) const SENSITIVE_FOLDERS: &[&str] = &["keyrings", "keychains", "secrets", "credentials"];

/// Top-level folders of the system itself: neither the home nor the temp folder can be one
/// of them or inside one (`HOME=/etc/x`, `TMPDIR=/usr/bin`).
const SYSTEM_TOP: &[&str] = &[
    "bin", "boot", "dev", "etc", "lib", "lib32", "lib64", "libx32", "proc", "sbin", "sys", "usr", "System", "Library", "Applications",
    "Windows", "Program Files", "Program Files (x86)", "ProgramData",
];

/// Top-level folders that hold other people's or the system's things: fine to be inside
/// (`/home/u`, `/var/folders/x/T`), never the temp folder themselves (`TMPDIR=/home`).
/// `/tmp` itself is the usual temp folder and is allowed.
const SHARED_TOP: &[&str] = &["home", "Users", "var", "private", "opt", "srv", "mnt", "media", "run", "root", "Volumes"];

/// Absolute, and made of plain names only (no `.` or `..`) after its root (`/`, or a drive
/// and `\` on Windows).
fn is_plain_absolute(path: &Path) -> bool {
    let mut parts = path.components().skip_while(|c| matches!(c, Component::Prefix(_)));
    path.is_absolute() && matches!(parts.next(), Some(Component::RootDir)) && parts.all(|c| matches!(c, Component::Normal(_)))
}

/// The plain names of a path, as text.
fn names(path: &Path) -> Vec<String> {
    path.components()
        .filter_map(|c| match c {
            Component::Normal(n) => Some(n.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect()
}

/// Whether `home` (from `HOME`) is a home folder grants may be judged against: absolute, at
/// least two folders deep (`/home/u`; not `/`, `/home` or `/root`) and not a system folder.
/// Otherwise nothing is grantable through it.
fn safe_home(home: &Path) -> bool {
    let names = names(home);
    is_plain_absolute(home) && names.len() >= 2 && !SYSTEM_TOP.contains(&names[0].as_str())
}

/// Whether `temp` (from `TMPDIR`) is a temp folder grants may be judged against: absolute,
/// not the root, not a system folder or inside one, not a shared top folder itself
/// (`/home`, `/var`), and not the home folder or a folder above it (everything below the temp
/// folder is grantable, hidden folders included). Otherwise nothing is grantable through it.
fn safe_temp(temp: &Path, home: Option<&Path>) -> bool {
    let names = names(temp);
    let Some(top) = names.first().map(String::as_str) else { return false };
    is_plain_absolute(temp)
        && !SYSTEM_TOP.contains(&top)
        && (names.len() >= 2 || !SHARED_TOP.contains(&top))
        && !home.is_some_and(|h| h.starts_with(temp))
}

/// Whether `dir` is a folder a permanent grant may name, judged on the text of the path:
/// inside the temp folder (not the temp folder itself), or inside the home folder (not the
/// home folder itself) with no hidden or credentials folder on the way. Everything else
/// (the root, `/usr/bin`, `/etc/ssh`, another user's home, `/opt`, a parent of home) is not.
pub(super) fn grantable_in(dir: &Path, home: Option<&Path>, temp: &Path) -> bool {
    if !is_plain_absolute(dir) {
        return false;
    }
    let home = home.filter(|h| safe_home(h));
    if safe_temp(temp, home) && dir != temp && dir.starts_with(temp) {
        return true;
    }
    let Some(rest) = home.and_then(|h| dir.strip_prefix(h).ok()) else { return false };
    let mut folders = rest.components().peekable();
    folders.peek().is_some()
        && folders.all(|c| match c {
            Component::Normal(name) => {
                let name = name.to_string_lossy().to_ascii_lowercase();
                !name.starts_with('.') && !SENSITIVE_FOLDERS.contains(&name.as_str())
            }
            _ => false,
        })
}

/// The one guard on every permanent grant of a folder: the folder Bash may use
/// (`additionalDirectories`) and the folder a `Read(//dir/**)` rule covers. A symbolic link
/// cannot lead out: when the folder exists, its real path has to pass too.
pub(super) fn grantable_folder(dir: &Path, places: &Places) -> Result<(), Refusal> {
    let lexical = grantable_in(dir, places.home.as_deref(), &places.temp);
    let disk = &places.disk.0;
    let real = disk.real_path(dir).map(|real| {
        let home = places.home.as_deref().map(|h| disk.real_path(h).unwrap_or_else(|| h.to_path_buf()));
        grantable_in(&real, home.as_deref(), &disk.real_path(&places.temp).unwrap_or_else(|| places.temp.clone()))
    });
    if lexical && real.unwrap_or(true) {
        Ok(())
    } else {
        Err(Refusal::FolderTooBroad)
    }
}

/// Whether `name` (one path component) is hidden or names a secrets folder.
fn is_sensitive_name(name: &std::ffi::OsStr) -> bool {
    let name = name.to_string_lossy().to_ascii_lowercase();
    name.starts_with('.') || SENSITIVE_FOLDERS.contains(&name.as_str())
}

/// Whether `file` is inside `project` with no hidden or secrets component on the way, the
/// file's own name included (`.claude/settings.local.json`, `.git/hooks/pre-commit`,
/// `.envrc`): writing those for good could grant or run anything. `None` when `file` is
/// not inside `project`.
fn project_file_in(file: &Path, project: &Path) -> Option<Result<(), Refusal>> {
    let rest = file.strip_prefix(project).ok()?;
    let mut parts = rest.components().peekable();
    let plain = parts.peek().is_some() && parts.all(|c| matches!(c, Component::Normal(name) if !is_sensitive_name(name)));
    Some(if plain { Ok(()) } else { Err(Refusal::SensitiveFile) })
}

/// The one guard on a permanent rule for WRITING a file (absolute `file`): inside the
/// project with no hidden or secrets component, or in a folder [`grantable_folder`] accepts
/// and not hidden itself. A symbolic link cannot lead out: the file must not be one, and
/// the real path of its folder has to pass too.
pub(super) fn grantable_file(file: &Path, places: &Places) -> Result<(), Refusal> {
    if !is_plain_absolute(file) {
        return Err(Refusal::UnsafePath);
    }
    let (Some(dir), Some(name)) = (file.parent(), file.file_name()) else { return Err(Refusal::UnsafePath) };
    let judge = |file: &Path, project: &Path| match project_file_in(file, project) {
        Some(verdict) => verdict,
        None if is_sensitive_name(name) => Err(Refusal::SensitiveFile),
        None => file.parent().map_or(Err(Refusal::FolderTooBroad), |dir| grantable_folder(dir, places)),
    };
    judge(file, &places.project)?;
    let disk = &places.disk.0;
    if disk.is_symlink(file) {
        return Err(Refusal::UnsafePath);
    }
    match disk.real_path(dir) {
        Some(real_dir) => {
            let project = disk.real_path(&places.project).unwrap_or_else(|| places.project.clone());
            judge(&real_dir.join(name), &project)
        }
        None => Ok(()),
    }
}

const PROTECTED_HOME_DOT_NAMES: &[&str] = &[
    ".ssh", ".gnupg", ".aws", ".kube", ".docker", ".password-store", ".kael.env", ".jev-router.env", ".netrc", ".git-credentials", ".npmrc", ".pypirc",
    ".bashrc", ".zshrc", ".bash_profile", ".zprofile", ".profile", ".envrc", ".claude", ".kael", ".gitconfig", ".zshenv", ".bash_login", ".grok", ".codex",
];

const PROTECTED_NAMES: &[&str] = &[
    ".ssh", ".gnupg", ".aws", ".kube", ".docker", ".password-store", ".kael.env", ".jev-router.env", ".netrc", ".git-credentials", ".npmrc", ".pypirc",
];

const PROJECT_PROTECTED_FILES: &[&str] = &[".envrc", ".mcp.json"];

const CONTENT_KEYS: &[&str] = &[
    "content", "new_string", "old_string", "new_str", "old_str", "Replacement", "Target", "CodeContent", "ReplacementContent", "TargetContent",
    "text", "body", "message", "prompt", "description", "pattern", "regex", "query",
];

/// Normalizes `.` and `..` lexically without pushing `..` past an absolute root or dropping
/// leading `..` on relative paths.
pub fn normalize_path(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    let is_abs = path.is_absolute() || path.has_root();
    for part in path.components() {
        match part {
            Component::Prefix(p) => out.push(p.as_os_str()),
            Component::RootDir => out.push(std::path::MAIN_SEPARATOR_STR),
            Component::CurDir => {}
            Component::ParentDir => {
                if matches!(out.components().next_back(), Some(Component::Normal(_))) {
                    out.pop();
                } else if !is_abs {
                    out.push("..");
                }
            }
            Component::Normal(n) => out.push(n),
        }
    }
    out
}

#[derive(Debug, Clone)]
enum GlobToken {
    Star,
    Any,
    Literal(char),
    Class { neg: bool, body: Vec<char> },
}

fn class_matches(chars: &[char], neg: bool, tc: char) -> bool {
    let mut i = 0;
    let mut hit = false;
    while i < chars.len() {
        if i + 2 < chars.len() && chars[i + 1] == '-' {
            if (chars[i]..=chars[i + 2]).contains(&tc) {
                hit = true;
            }
            i += 3;
        } else {
            if chars[i] == tc {
                hit = true;
            }
            i += 1;
        }
    }
    hit ^ neg
}

/// Simple case-insensitive POSIX-style glob matcher (`*`, `?`, `[a-z]`) using O(m·n) DP that never
/// matches a leading `.` unless the pattern starts with `.`, and rejects bare `*` wildcards.
pub(super) fn glob_matches(pattern: &str, text: &str) -> bool {
    if !pattern.contains(['*', '?', '[']) {
        return pattern.eq_ignore_ascii_case(text);
    }
    if pattern.chars().all(|c| c == '*') {
        return false;
    }
    if text.starts_with('.') && !pattern.starts_with('.') {
        return false;
    }
    let p: Vec<char> = pattern.to_ascii_lowercase().chars().collect();
    let t: Vec<char> = text.to_ascii_lowercase().chars().collect();
    let mut tokens = Vec::with_capacity(p.len());
    let mut i = 0;
    while i < p.len() {
        match p[i] {
            '*' => {
                if !matches!(tokens.last(), Some(GlobToken::Star)) {
                    tokens.push(GlobToken::Star);
                }
                i += 1;
            }
            '?' => {
                tokens.push(GlobToken::Any);
                i += 1;
            }
            '[' => {
                let Some(rel_end) = p[i + 1..].iter().position(|&c| c == ']') else { return false };
                let raw_class = &p[i + 1..i + 1 + rel_end];
                let (neg, body) = raw_class
                    .strip_prefix(&['!'])
                    .or_else(|| raw_class.strip_prefix(&['^']))
                    .map_or((false, raw_class.to_vec()), |rest| (true, rest.to_vec()));
                tokens.push(GlobToken::Class { neg, body });
                i += rel_end + 2;
            }
            c => {
                tokens.push(GlobToken::Literal(c));
                i += 1;
            }
        }
    }
    let mut dp = vec![false; t.len() + 1];
    dp[0] = true;
    for tok in &tokens {
        match tok {
            GlobToken::Star => {
                for j in 1..=t.len() {
                    dp[j] = dp[j] || dp[j - 1];
                }
            }
            GlobToken::Any => {
                let mut next = vec![false; t.len() + 1];
                for j in 0..t.len() {
                    if dp[j] {
                        next[j + 1] = true;
                    }
                }
                dp = next;
            }
            GlobToken::Literal(pc) => {
                let mut next = vec![false; t.len() + 1];
                for j in 0..t.len() {
                    if dp[j] && t[j] == *pc {
                        next[j + 1] = true;
                    }
                }
                dp = next;
            }
            GlobToken::Class { neg, body } => {
                let mut next = vec![false; t.len() + 1];
                for j in 0..t.len() {
                    if dp[j] && class_matches(body, *neg, t[j]) {
                        next[j + 1] = true;
                    }
                }
                dp = next;
            }
        }
    }
    dp[t.len()]
}

fn name_matches_any(part: &str, list: &[&str]) -> bool {
    list.iter().any(|target| glob_matches(part, target))
}

fn is_claude_plans_rest(rest_parts: &[String]) -> bool {
    rest_parts.len() >= 2 && rest_parts[0] == ".claude" && rest_parts[1] == "plans"
}

fn path_has_protected_parts(path: &Path, places: &Places) -> bool {
    let parts: Vec<String> = path
        .components()
        .filter_map(|c| match c {
            Component::Normal(n) => Some(n.to_string_lossy().to_ascii_lowercase()),
            _ => None,
        })
        .collect();
    let in_project = path.starts_with(&places.project)
        || places.disk.0.real_path(&places.project).is_some_and(|rp| path.starts_with(&rp));
    if parts.iter().any(|p| name_matches_any(p, PROTECTED_NAMES) || name_matches_any(p, PROJECT_PROTECTED_FILES)) {
        return true;
    }
    if !in_project && parts.iter().any(|p| name_matches_any(p, SENSITIVE_FOLDERS)) {
        return true;
    }
    if parts.windows(2).any(|w| {
        (glob_matches(&w[0], ".git") && (glob_matches(&w[1], "hooks") || glob_matches(&w[1], "config")))
            || (glob_matches(&w[0], ".claude") && (glob_matches(&w[1], "settings.json") || glob_matches(&w[1], "settings.local.json")))
            || (glob_matches(&w[0], ".kael") && glob_matches(&w[1], "hooks.json"))
    }) {
        return true;
    }
    let etc_slice = if parts.first().map(String::as_str) == Some("private") { &parts[1..] } else { &parts[..] };
    if etc_slice.len() >= 2
        && glob_matches(&etc_slice[0], "etc")
        && ["shadow", "gshadow", "sudoers", "sudoers.d"].iter().any(|t| glob_matches(&etc_slice[1], t))
    {
        return true;
    }
    let check_home = |home: &Path| {
        path.strip_prefix(home).ok().is_some_and(|rest| {
            let rparts: Vec<String> = rest
                .components()
                .filter_map(|c| match c {
                    Component::Normal(n) => Some(n.to_string_lossy().to_ascii_lowercase()),
                    _ => None,
                })
                .collect();
            if rparts.is_empty() || is_claude_plans_rest(&rparts) {
                return false;
            }
            if rparts.len() >= 2 && glob_matches(&rparts[0], ".config") && glob_matches(&rparts[1], "gh") {
                return true;
            }
            name_matches_any(&rparts[0], PROTECTED_HOME_DOT_NAMES)
        })
    };
    if let Some(home) = places.home.as_deref() {
        if check_home(home) {
            return true;
        }
        if let Some(real_home) = places.disk.0.real_path(home) {
            if check_home(&real_home) {
                return true;
            }
        }
    }
    false
}

/// Strips a leading home-directory prefix (`~/`, `~\`, `$HOME/`, `${HOME}/`, `${HOME:-...}/`,
/// `~user/`), returning the remaining relative path.
pub fn strip_home_prefix(trimmed: &str) -> Option<&str> {
    if matches!(trimmed, "~" | "$HOME" | "${HOME}") {
        return Some("");
    }
    if let Some(rest) = trimmed
        .strip_prefix("~/")
        .or_else(|| trimmed.strip_prefix("~\\"))
        .or_else(|| trimmed.strip_prefix("$HOME/"))
        .or_else(|| trimmed.strip_prefix("$HOME\\"))
        .or_else(|| trimmed.strip_prefix("${HOME}/"))
        .or_else(|| trimmed.strip_prefix("${HOME}\\"))
        .or_else(|| trimmed.strip_prefix("$HOME\"/"))
        .or_else(|| trimmed.strip_prefix("${HOME}\"/"))
    {
        return Some(rest.trim_start_matches(['/', '\\']));
    }
    if let Some(after_var) = trimmed.strip_prefix("${HOME") {
        if let Some(close) = after_var.find('}') {
            let tail = &after_var[close + 1..];
            if tail.is_empty() {
                return Some("");
            }
            if let Some(rest) = tail.strip_prefix(['/', '\\']) {
                return Some(rest.trim_start_matches(['/', '\\']));
            }
        }
    }
    if let Some(after_tilde) = trimmed.strip_prefix('~') {
        if let Some(at) = after_tilde.find(['/', '\\']) {
            if at > 0 && after_tilde[..at].chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.')) {
                return Some(after_tilde[at + 1..].trim_start_matches(['/', '\\']));
            }
        }
    }
    None
}

fn check_resolved_path(anchored: &Path, places: &Places) -> bool {
    let normalized = normalize_path(anchored);
    if path_has_protected_parts(&normalized, places) {
        return true;
    }
    let disk = &places.disk.0;
    if let Some(real) = disk.real_path(&normalized).or_else(|| disk.real_path(anchored)) {
        if path_has_protected_parts(&real, places) {
            return true;
        }
    }
    normalized.ancestors().skip(1).any(|ancestor| {
        if !disk.is_symlink(ancestor) {
            return false;
        }
        disk.real_path(ancestor).is_some_and(|real| {
            let suffix = normalized.strip_prefix(ancestor).unwrap_or(Path::new(""));
            let resolved = normalize_path(&real.join(suffix));
            let eff_places;
            let places_ref = if let Ok(proj_suffix) = places.project.strip_prefix(ancestor) {
                eff_places = Places { project: normalize_path(&real.join(proj_suffix)), ..places.clone() };
                &eff_places
            } else {
                places
            };
            path_has_protected_parts(&resolved, places_ref)
        })
    })
}

/// Whether `raw` names or resolves to a protected path anchored at `base_dir`.
pub fn is_protected_path_in(raw: &str, base_dir: &Path, places: &Places) -> bool {
    let trimmed = raw.trim().trim_matches(['\'', '"']);
    if trimmed.is_empty() {
        return false;
    }
    if let Some(rest) = strip_home_prefix(trimmed) {
        let mut orig_parts: Vec<&str> = Vec::new();
        let mut rparts: Vec<String> = Vec::new();
        for seg in rest.split(['/', '\\']) {
            let clean = seg.trim_matches(['\'', '"']);
            if clean.is_empty() || clean == "." {
                continue;
            }
            if clean == ".." {
                if orig_parts.pop().is_none() {
                    return true;
                }
                rparts.pop();
            } else {
                orig_parts.push(clean);
                rparts.push(clean.to_ascii_lowercase());
            }
        }
        if !rparts.is_empty()
            && !is_claude_plans_rest(&rparts)
            && (name_matches_any(&rparts[0], PROTECTED_HOME_DOT_NAMES)
                || (rparts.len() >= 2 && glob_matches(&rparts[0], ".config") && glob_matches(&rparts[1], "gh"))
                || rparts.iter().any(|p| name_matches_any(p, PROTECTED_NAMES) || name_matches_any(p, SENSITIVE_FOLDERS)))
        {
            return true;
        }
        if let Some(home) = places.home.as_deref() {
            let mut expanded = home.to_path_buf();
            for p in &orig_parts {
                expanded.push(p);
            }
            if check_resolved_path(&expanded, places) {
                return true;
            }
        }
        return false;
    }
    let given = Path::new(trimmed);
    let anchored = if given.is_absolute() { given.to_path_buf() } else { base_dir.join(given) };
    check_resolved_path(&anchored, places)
}

/// Whether `raw` names or resolves to a protected path (`~/.ssh`, `~/.kael.env`, `~/.aws`,
/// `.git/hooks`, `.claude/settings.local.json`, etc.).
pub fn is_protected_path(raw: &str, places: &Places) -> bool {
    is_protected_path_in(raw, &places.project, places)
}

/// One shell word as parsed for security scanning, with both raw and de-obfuscated forms.
#[derive(Debug, Clone)]
pub struct ShellToken {
    pub raw: String,
    pub unescaped: String,
    pub quoted: bool,
}

fn consume_cmd_subst(chars: &mut std::iter::Peekable<std::str::Chars<'_>>, raw: &mut String, unesc: &mut String) {
    let mut stack: Vec<(usize, bool, bool)> = vec![(1, false, false)];
    while let Some(sc) = chars.next() {
        raw.push(sc);
        unesc.push(sc);
        let Some((depth, sub_single, sub_double)) = stack.last_mut() else { break };
        if *sub_single {
            if sc == '\'' {
                *sub_single = false;
            }
        } else if *sub_double {
            if sc == '\\' {
                if let Some(next) = chars.next() {
                    raw.push(next);
                    unesc.push(next);
                }
            } else if sc == '$' && chars.peek() == Some(&'(') {
                if let Some(open_p) = chars.next() {
                    raw.push(open_p);
                    unesc.push(open_p);
                }
                stack.push((1, false, false));
            } else if sc == '"' {
                *sub_double = false;
            }
        } else {
            match sc {
                '\\' => {
                    if let Some(next) = chars.next() {
                        raw.push(next);
                        unesc.push(next);
                    }
                }
                '\'' => *sub_single = true,
                '"' => *sub_double = true,
                '(' => *depth += 1,
                ')' => {
                    *depth -= 1;
                    if *depth == 0 {
                        stack.pop();
                        if stack.is_empty() {
                            break;
                        }
                    }
                }
                _ => {}
            }
        }
    }
}

/// Splits a shell script into command segments (`;`, `&&`, `||`, `|`, `&`, `\n`, `(`, `)`) and
/// words, joining inline quotes (`~/.s""sh`) and tracking backslash escapes (`~/.s\sh`) without
/// failing on redirections or variable expansions.
pub fn scan_shell_segments(command: &str) -> Vec<Vec<ShellToken>> {
    let mut segments: Vec<Vec<ShellToken>> = Vec::new();
    let mut cur_seg: Vec<ShellToken> = Vec::new();
    let mut raw = String::new();
    let mut unesc = String::new();
    let mut has_word = false;
    let mut quoted = false;
    let mut in_single = false;
    let mut in_double = false;
    let mut chars = command.chars().peekable();
    let flush_word = |cur_seg: &mut Vec<ShellToken>, raw: &mut String, unesc: &mut String, has_word: &mut bool, quoted: &mut bool| {
        if *has_word {
            cur_seg.push(ShellToken { raw: std::mem::take(raw), unescaped: std::mem::take(unesc), quoted: *quoted });
            *has_word = false;
            *quoted = false;
        }
    };
    let flush_seg = |segments: &mut Vec<Vec<ShellToken>>, cur_seg: &mut Vec<ShellToken>| {
        if !cur_seg.is_empty() {
            segments.push(std::mem::take(cur_seg));
        }
    };
    while let Some(c) = chars.next() {
        if in_single {
            if c == '\'' {
                in_single = false;
            } else {
                raw.push(c);
                unesc.push(c);
            }
            continue;
        }
        if in_double {
            if c == '"' {
                in_double = false;
            } else if c == '\\' {
                raw.push(c);
                if let Some(next) = chars.next() {
                    raw.push(next);
                    unesc.push(next);
                }
            } else if c == '$' && chars.peek() == Some(&'(') {
                raw.push(c);
                unesc.push(c);
                if let Some(open_p) = chars.next() {
                    raw.push(open_p);
                    unesc.push(open_p);
                }
                consume_cmd_subst(&mut chars, &mut raw, &mut unesc);
            } else {
                raw.push(c);
                unesc.push(c);
            }
            continue;
        }
        match c {
            '\'' => {
                in_single = true;
                has_word = true;
                quoted = true;
            }
            '"' => {
                in_double = true;
                has_word = true;
                quoted = true;
            }
            '\\' => {
                has_word = true;
                raw.push(c);
                if let Some(next) = chars.next() {
                    raw.push(next);
                    unesc.push(next);
                }
            }
            ';' | '\n' | '(' | ')' | '`' => {
                flush_word(&mut cur_seg, &mut raw, &mut unesc, &mut has_word, &mut quoted);
                flush_seg(&mut segments, &mut cur_seg);
            }
            '|' | '&' => {
                if chars.peek() == Some(&c) {
                    let _ = chars.next();
                }
                flush_word(&mut cur_seg, &mut raw, &mut unesc, &mut has_word, &mut quoted);
                flush_seg(&mut segments, &mut cur_seg);
            }
            '<' | '>' => {
                flush_word(&mut cur_seg, &mut raw, &mut unesc, &mut has_word, &mut quoted);
                let mut op = String::from(c);
                if chars.peek() == Some(&c) {
                    op.push(chars.next().unwrap_or(c));
                }
                cur_seg.push(ShellToken { raw: op.clone(), unescaped: op, quoted: false });
            }
            c if c.is_whitespace() => {
                flush_word(&mut cur_seg, &mut raw, &mut unesc, &mut has_word, &mut quoted);
            }
            _ => {
                has_word = true;
                raw.push(c);
                unesc.push(c);
            }
        }
    }
    flush_word(&mut cur_seg, &mut raw, &mut unesc, &mut has_word, &mut quoted);
    flush_seg(&mut segments, &mut cur_seg);
    segments
}

/// Expands `{a,b}` brace groups (including nested groups, skipping `${VAR}` parameter expansions)
/// into candidate strings, returning `(candidates, overflowed)` so security checks can fail closed
/// on combinatorial brace bombs.
pub fn expand_braces_checked(word: &str) -> (Vec<String>, bool) {
    const MAX_EXPANSIONS: usize = 256;
    let mut work = vec![word.to_string()];
    let mut out = Vec::new();
    let mut overflowed = false;
    while let Some(cur) = work.pop() {
        let bytes = cur.as_bytes();
        let mut stack: Vec<Option<usize>> = Vec::new();
        let mut found = None;
        for (idx, &b) in bytes.iter().enumerate() {
            if b == b'{' {
                if idx > 0 && bytes[idx - 1] == b'$' {
                    stack.push(None);
                } else {
                    stack.push(Some(idx));
                }
            } else if b == b'}' {
                if let Some(Some(start)) = stack.pop() {
                    if cur[start + 1..idx].contains(',') {
                        found = Some((start, idx));
                        break;
                    }
                }
            }
        }
        if let Some((open, close)) = found {
            let (prefix, inner, suffix) = (&cur[..open], &cur[open + 1..close], &cur[close + 1..]);
            for item in inner.split(',') {
                if work.len() + out.len() >= MAX_EXPANSIONS {
                    overflowed = true;
                    break;
                }
                work.push(format!("{prefix}{item}{suffix}"));
            }
            if overflowed {
                break;
            }
        } else {
            out.push(cur);
        }
    }
    (out, overflowed)
}

/// Expands `{a,b}` brace groups (skipping `${VAR}` parameter expansions) into candidate strings.
pub fn expand_braces(word: &str) -> Vec<String> {
    expand_braces_checked(word).0
}

enum EnvShort<'a> {
    FlagsOnly,
    Attached,
    TakesNext,
    SplitAttached(&'a str),
    SplitNext,
}

fn parse_env_short_cluster(arg: &str) -> EnvShort<'_> {
    let Some(rest) = arg.strip_prefix('-').filter(|r| !r.starts_with('-')) else {
        return EnvShort::FlagsOnly;
    };
    for (offset, ch) in rest.char_indices() {
        let tail = &rest[offset + ch.len_utf8()..];
        if ch == 'S' {
            return if tail.is_empty() { EnvShort::SplitNext } else { EnvShort::SplitAttached(tail) };
        }
        if matches!(ch, 'u' | 'C') {
            return if tail.is_empty() { EnvShort::TakesNext } else { EnvShort::Attached };
        }
    }
    EnvShort::FlagsOnly
}

/// Skips leading shell command wrappers (`env`, `command`, `builtin`, `sudo`, `timeout`, `nice`,
/// `nohup`, `exec`, `time`, `noglob`, `VAR=val`, and their options) to reach the wrapped command.
pub fn skip_command_wrappers(segment: &[ShellToken]) -> &[ShellToken] {
    let mut idx = 0;
    while idx < segment.len() {
        let w = segment[idx].unescaped.as_str();
        if w.contains('=') && !w.starts_with('-') {
            idx += 1;
            continue;
        }
        let base = w.rsplit('/').next().unwrap_or(w);
        match base {
            "builtin" | "noglob" | "nohup" => {
                idx += 1;
                if segment.get(idx).is_some_and(|t| t.unescaped == "--") {
                    idx += 1;
                }
            }
            "time" => {
                idx += 1;
                while let Some(arg) = segment.get(idx).map(|t| t.unescaped.as_str()) {
                    if arg == "--" {
                        idx += 1;
                        break;
                    }
                    if arg.starts_with('-') {
                        idx += 1;
                    } else {
                        break;
                    }
                }
            }
            "command" => {
                idx += 1;
                while let Some(arg) = segment.get(idx).map(|t| t.unescaped.as_str()) {
                    if arg == "--" {
                        idx += 1;
                        break;
                    }
                    if matches!(arg, "-p" | "-v" | "-V") {
                        idx += 1;
                    } else {
                        break;
                    }
                }
            }
            "exec" => {
                idx += 1;
                while let Some(arg) = segment.get(idx).map(|t| t.unescaped.as_str()) {
                    if arg == "--" {
                        idx += 1;
                        break;
                    }
                    if arg == "-a" {
                        idx += 2;
                    } else if arg.starts_with('-') {
                        idx += 1;
                    } else {
                        break;
                    }
                }
            }
            "env" => {
                idx += 1;
                while let Some(arg) = segment.get(idx).map(|t| t.unescaped.as_str()) {
                    if arg == "--" {
                        idx += 1;
                        break;
                    }
                    if matches!(arg, "--unset" | "--chdir" | "--split-string") {
                        idx += 2;
                    } else if arg.starts_with("--") || arg.contains('=') && !arg.starts_with('-') {
                        idx += 1;
                    } else if arg.starts_with('-') {
                        match parse_env_short_cluster(arg) {
                            EnvShort::TakesNext | EnvShort::SplitNext => idx += 2,
                            EnvShort::FlagsOnly | EnvShort::Attached | EnvShort::SplitAttached(_) => idx += 1,
                        }
                    } else {
                        break;
                    }
                }
            }
            "sudo" => {
                idx += 1;
                while let Some(arg) = segment.get(idx).map(|t| t.unescaped.as_str()) {
                    if arg == "--" {
                        idx += 1;
                        break;
                    }
                    if matches!(arg, "-u" | "-g" | "-C" | "-D" | "-h" | "-p" | "-r" | "-t" | "-T" | "-U") {
                        idx += 2;
                    } else if arg.starts_with('-') || (arg.contains('=') && !arg.starts_with('/')) {
                        idx += 1;
                    } else {
                        break;
                    }
                }
            }
            "nice" => {
                idx += 1;
                while let Some(arg) = segment.get(idx).map(|t| t.unescaped.as_str()) {
                    if arg == "--" {
                        idx += 1;
                        break;
                    }
                    if arg == "-n" || arg == "--adjustment" {
                        idx += 2;
                    } else if arg.starts_with('-') {
                        idx += 1;
                    } else {
                        break;
                    }
                }
            }
            "timeout" => {
                idx += 1;
                while let Some(arg) = segment.get(idx).map(|t| t.unescaped.as_str()) {
                    if arg == "--" {
                        idx += 1;
                        break;
                    }
                    if matches!(arg, "-k" | "-s" | "--kill-after" | "--signal") {
                        idx += 2;
                    } else if arg.starts_with('-') {
                        idx += 1;
                    } else {
                        break;
                    }
                }
                if idx < segment.len() {
                    idx += 1;
                }
            }
            _ => break,
        }
    }
    &segment[idx.min(segment.len())..]
}

fn extract_substitutions(text: &str, out: &mut Vec<String>) {
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'$' && bytes.get(i + 1) == Some(&b'(') {
            let start = i + 2;
            let mut j = start;
            let mut stack: Vec<(usize, bool, bool)> = vec![(1, false, false)];
            while j < bytes.len() {
                let Some((depth, in_single, in_double)) = stack.last_mut() else { break };
                let b = bytes[j];
                if *in_single {
                    if b == b'\'' {
                        *in_single = false;
                    }
                    j += 1;
                } else if *in_double {
                    if b == b'\\' {
                        j += 2;
                    } else if b == b'$' && bytes.get(j + 1) == Some(&b'(') {
                        stack.push((1, false, false));
                        j += 2;
                    } else if b == b'"' {
                        *in_double = false;
                        j += 1;
                    } else {
                        j += 1;
                    }
                } else if b == b'\\' {
                    j += 2;
                } else if b == b'\'' {
                    *in_single = true;
                    j += 1;
                } else if b == b'"' {
                    *in_double = true;
                    j += 1;
                } else if b == b'(' {
                    *depth += 1;
                    j += 1;
                } else if b == b')' {
                    *depth -= 1;
                    j += 1;
                    if *depth == 0 {
                        stack.pop();
                        if stack.is_empty() {
                            let inner = text[start..j - 1].trim();
                            if !inner.is_empty() {
                                out.push(inner.to_string());
                            }
                            break;
                        }
                    }
                } else {
                    j += 1;
                }
            }
            i = j;
            continue;
        }
        if bytes[i] == b'`' {
            let start = i + 1;
            let mut j = start;
            while j < bytes.len() {
                if bytes[j] == b'\\' {
                    j += 2;
                    continue;
                }
                if bytes[j] == b'`' {
                    let inner = text[start..j].trim();
                    if !inner.is_empty() {
                        out.push(inner.to_string());
                    }
                    break;
                }
                j += 1;
            }
            i = j + 1;
            continue;
        }
        i += 1;
    }
}

/// Extracts nested shell scripts from command substitutions (`$(...)`, `` `...` ``) and
/// subshell invocations (`sh -c`, `bash -lc`, `eval`, `env -S`, etc.).
pub fn nested_shell_scripts(segment: &[ShellToken]) -> Vec<String> {
    let mut out = Vec::new();
    for tok in segment {
        if tok.unescaped.contains("$(") || tok.unescaped.contains('`') {
            extract_substitutions(&tok.unescaped, &mut out);
        }
    }
    let mut i = 0;
    while i < segment.len() {
        let w = segment[i].unescaped.as_str();
        let base = w.rsplit('/').next().unwrap_or(w);
        if base == "env" {
            let mut j = i + 1;
            while j < segment.len() {
                let arg = segment[j].unescaped.as_str();
                if arg == "--" {
                    break;
                }
                if arg == "--split-string" {
                    if let Some(script) = segment.get(j + 1) {
                        out.push(script.unescaped.clone());
                    }
                    j += 2;
                } else if let Some(script) = arg.strip_prefix("--split-string=") {
                    out.push(script.to_string());
                    j += 1;
                } else if matches!(arg, "--unset" | "--chdir") {
                    j += 2;
                } else if arg.starts_with("--") || (arg.contains('=') && !arg.starts_with('-')) {
                    j += 1;
                } else if arg.starts_with('-') {
                    match parse_env_short_cluster(arg) {
                        EnvShort::SplitNext => {
                            if let Some(script) = segment.get(j + 1) {
                                out.push(script.unescaped.clone());
                            }
                            j += 2;
                        }
                        EnvShort::SplitAttached(script) => {
                            out.push(script.to_string());
                            j += 1;
                        }
                        EnvShort::TakesNext => j += 2,
                        EnvShort::FlagsOnly | EnvShort::Attached => j += 1,
                    }
                } else {
                    break;
                }
            }
        }
        i += 1;
    }
    let rest = skip_command_wrappers(segment);
    if let Some(head) = rest.first() {
        let cmd = head.unescaped.as_str();
        let base = cmd.rsplit('/').next().unwrap_or(cmd);
        if matches!(base, "sh" | "bash" | "zsh" | "dash" | "ksh" | "ash" | "mksh" | "fish") {
            let mut j = 1;
            let mut saw_c = false;
            while j < rest.len() {
                let arg = rest[j].unescaped.as_str();
                if arg == "--" {
                    j += 1;
                    break;
                }
                if arg.starts_with(['-', '+']) && !arg.starts_with("--") && arg.ends_with('o') && !arg.contains('c') {
                    j += 2;
                    continue;
                }
                if arg == "-c" || (arg.starts_with('-') && !arg.starts_with("--") && arg[1..].contains('c')) {
                    saw_c = true;
                    j += if arg.ends_with('o') { 2 } else { 1 };
                    continue;
                }
                if !arg.starts_with('-') && !arg.starts_with('+') {
                    break;
                }
                j += 1;
            }
            if saw_c {
                if let Some(script) = rest.get(j) {
                    out.push(script.unescaped.clone());
                }
            }
        } else if base == "eval" && rest.len() > 1 {
            let args = if rest.get(1).is_some_and(|t| t.unescaped == "--") { &rest[2..] } else { &rest[1..] };
            let joined = args.iter().map(|t| t.unescaped.as_str()).collect::<Vec<_>>().join(" ");
            if !joined.trim().is_empty() {
                out.push(joined);
            }
        }
    }
    out
}

fn token_candidates(word: &str) -> Vec<&str> {
    let mut out = vec![word];
    if let Some((_, rhs)) = word.split_once('=') {
        if !rhs.is_empty() {
            out.push(rhs);
            for part in rhs.split(':') {
                if !part.is_empty() {
                    out.push(part);
                }
            }
        }
    }
    if let Some(rest) = word.strip_prefix('-').filter(|w| !w.starts_with('-')) {
        if let Some(at) = rest.find(['/', '~', '.', '$']) {
            out.push(&rest[at..]);
        }
    }
    if word.contains(['\'', '"', '(', ')', '`']) {
        for sub in word.split(['\'', '"', '(', ')', ',', ';', '`']) {
            let s = sub.trim();
            if !s.is_empty() && s != word {
                out.push(s);
            }
        }
    }
    out
}

fn is_mutating_git_config(segment: &[ShellToken]) -> bool {
    let mut words = skip_command_wrappers(segment).iter().map(|t| t.unescaped.as_str());
    let Some(cmd) = words.next() else { return false };
    if !(cmd == "git" || cmd.ends_with("/git")) {
        return false;
    }
    let mut sub: Option<&str> = None;
    let mut skip_next = false;
    let mut rest_args: Vec<&str> = Vec::new();
    for arg in words {
        if skip_next {
            skip_next = false;
            continue;
        }
        if sub.is_none() {
            if matches!(arg, "-C" | "-c" | "--git-dir" | "--work-tree" | "--namespace" | "--config-env") {
                skip_next = true;
                continue;
            }
            if arg.starts_with('-') {
                continue;
            }
            sub = Some(arg);
        } else {
            rest_args.push(arg);
        }
    }
    if sub != Some("config") {
        return false;
    }
    !rest_args.iter().any(|a| matches!(*a, "--get" | "--get-all" | "--get-regexp" | "--list" | "-l" | "--show-origin" | "--show-scope"))
}

fn resolve_cd_target(cur_dir: &Path, arg: Option<&str>, places: &Places) -> Option<PathBuf> {
    let Some(target) = arg else {
        return places.home.clone();
    };
    if let Some(rest) = strip_home_prefix(target) {
        let base = places.home.as_deref()?;
        return Some(normalize_path(&base.join(rest)));
    }
    let p = Path::new(target);
    let next = if p.is_absolute() { p.to_path_buf() } else { cur_dir.join(p) };
    let norm = normalize_path(&next);
    Some(places.disk.0.real_path(&norm).unwrap_or(norm))
}

fn scan_command_protected_in(command: &str, base_dir: &Path, places: &Places) -> bool {
    scan_command_protected_in_depth(command, base_dir, places, 0)
}

fn scan_command_protected_in_depth(command: &str, base_dir: &Path, places: &Places, depth: usize) -> bool {
    if depth > 4 {
        return true;
    }
    let mut cur_dir = base_dir.to_path_buf();
    let mut in_unknown_home = false;
    for segment in scan_shell_segments(command) {
        if is_mutating_git_config(&segment) {
            return true;
        }
        for sub in nested_shell_scripts(&segment) {
            if scan_command_protected_in_depth(&sub, &cur_dir, places, depth + 1) {
                return true;
            }
        }
        let unwrapped = skip_command_wrappers(&segment);
        let is_cd = unwrapped.first().is_some_and(|t| matches!(t.unescaped.as_str(), "cd" | "pushd"));
        let cd_arg = if is_cd {
            unwrapped.iter().skip(1).find(|t| !t.unescaped.starts_with('-')).map(|t| t.unescaped.as_str())
        } else {
            None
        };
        let mut prev_is_redir = false;
        for tok in &segment {
            let word = tok.unescaped.as_str();
            if matches!(word, ">" | ">>" | "<") {
                prev_is_redir = true;
                continue;
            }
            if prev_is_redir {
                prev_is_redir = false;
                let trimmed = word.trim_end_matches(['/', '\\']);
                if trimmed.eq_ignore_ascii_case(".git") {
                    return true;
                }
            }
            let forms = if tok.raw == tok.unescaped { vec![tok.unescaped.as_str()] } else { vec![tok.unescaped.as_str(), tok.raw.as_str()] };
            for form in forms {
                let (expanded_list, overflowed) = expand_braces_checked(form);
                if overflowed {
                    return true;
                }
                for expanded in expanded_list {
                    for cand in token_candidates(&expanded) {
                        let resolved_cand = cand
                            .strip_prefix("$PWD/")
                            .or_else(|| cand.strip_prefix("${PWD}/"))
                            .map(|rest| rest.trim_start_matches(['/', '\\']))
                            .unwrap_or(cand);
                        if in_unknown_home && !(Path::new(resolved_cand).is_absolute() || Path::new(resolved_cand).has_root()) && strip_home_prefix(resolved_cand).is_none() {
                            let first = resolved_cand.split(['/', '\\']).find(|s| !s.is_empty() && *s != ".").unwrap_or("");
                            if name_matches_any(first, PROTECTED_HOME_DOT_NAMES) {
                                return true;
                            }
                        }
                        if is_protected_path_in(resolved_cand, &cur_dir, places) {
                            return true;
                        }
                    }
                }
            }
        }
        if is_cd {
            match resolve_cd_target(&cur_dir, cd_arg, places) {
                Some(next) => {
                    cur_dir = next;
                    in_unknown_home = false;
                }
                None if cd_arg.is_none() || cd_arg.is_some_and(|a| strip_home_prefix(a).is_some()) => {
                    in_unknown_home = true;
                }
                None => {}
            }
        }
    }
    false
}

/// Extracts string literals from a compact JSON object/array representation (used by `InputValue::Other`).
pub fn json_strings(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut in_str = false;
    let mut esc = false;
    for c in text.chars() {
        if !in_str {
            if c == '"' {
                in_str = true;
                cur.clear();
            }
            continue;
        }
        if esc {
            cur.push(c);
            esc = false;
        } else if c == '\\' {
            esc = true;
        } else if c == '"' {
            in_str = false;
            if !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
            }
        } else {
            cur.push(c);
        }
    }
    out
}

fn input_value_touches_protected(value: &crate::domain::tool_input::InputValue, base_dir: &Path, places: &Places) -> bool {
    match value {
        crate::domain::tool_input::InputValue::Text(s) => is_protected_path_in(s, base_dir, places),
        crate::domain::tool_input::InputValue::Flag(_) => false,
        crate::domain::tool_input::InputValue::List { items, .. } => items.iter().any(|item| {
            let raw = item.raw().trim().trim_matches('"');
            (!raw.is_empty() && is_protected_path_in(raw, base_dir, places))
                || item.fields().any(|(k, v)| !CONTENT_KEYS.contains(&k) && input_value_touches_protected(v, base_dir, places))
        }),
        crate::domain::tool_input::InputValue::Other(raw) => {
            json_strings(raw).iter().any(|s| is_protected_path_in(s, base_dir, places))
        }
    }
}

/// Whether a tool call targets a protected path (directly, via `blocked_path`, via command
/// operands, via tool `cwd`/`folder`, via nested permissions/MCP inputs, or via symlinks).
pub fn touches_protected_path(tool: &str, input: &ToolInput, blocked_path: Option<&str>, places: &Places) -> bool {
    let base_dir = ["folder", "cwd", "Cwd", "workdir"]
        .into_iter()
        .find_map(|k| input.str_field(k))
        .map(|d| {
            let trimmed = d.trim().trim_matches(['\'', '"']);
            if let Some(rest) = strip_home_prefix(trimmed) {
                if let Some(home) = places.home.as_deref() {
                    return normalize_path(&home.join(rest));
                }
            }
            let p = Path::new(trimmed);
            if p.is_absolute() { normalize_path(p) } else { normalize_path(&places.project.join(p)) }
        })
        .unwrap_or_else(|| places.project.clone());
    if blocked_path.is_some_and(|p| is_protected_path_in(p, &base_dir, places)) {
        return true;
    }
    for key in ["command", "CommandLine"] {
        if input.str_field(key).is_some_and(|cmd| scan_command_protected_in(cmd, &base_dir, places)) {
            return true;
        }
    }
    let _ = tool;
    for (key, value) in input.fields() {
        if matches!(key, "command" | "CommandLine") || CONTENT_KEYS.contains(&key) {
            continue;
        }
        if input_value_touches_protected(value, &base_dir, places) {
            return true;
        }
    }
    false
}
