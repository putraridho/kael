//! Secrets lookup shared by every module that needs a key. An installed binary runs
//! from any directory without sourcing anything, so a key may live in the process
//! environment or in a `KEY=VALUE` file (`$KAEL_ENV` or `$JEV_ROUTER_ENV`, else `~/.kael.env`;
//! an older `~/.jev-router.env` is still read, and moved to the new name at start-up, see
//! [`move_key_file_to_kael`]). Parsing is pure ([`parse_any`]) and separate from the file IO.
//!
//! The product is being renamed from jev to Kael. Every `JEV_` setting also answers to its
//! `KAEL_` name ([`kael_twin`]) and the other way round, so code may read either name, and the
//! Kael name wins when both are set. `JEV_API_KEY` is the exception: it is TypeSafe's Jev key,
//! not a setting of this product, so it keeps its name.

use std::path::{Path, PathBuf};

/// The settings prefix before the rename.
const JEV_PREFIX: &str = "JEV_";
/// The settings prefix after the rename.
const KAEL_PREFIX: &str = "KAEL_";
/// The key file override, which is shorter under the new name.
const JEV_ENV_OVERRIDE: &str = "JEV_ROUTER_ENV";
const KAEL_ENV_OVERRIDE: &str = "KAEL_ENV";
/// Settings whose Kael name is not just the prefix swapped: the old names said "router" or
/// "code" where the product name now says it all.
const RENAMED: [(&str, &str); 7] = [
    (JEV_ENV_OVERRIDE, KAEL_ENV_OVERRIDE),
    ("JEV_CODE_CONFIG_DIR", "KAEL_CONFIG_DIR"),
    ("CODE_ALLOWED_TOOLS", "KAEL_ALLOWED_TOOLS"),
    ("CODE_CLAUDE_TOOLS", "KAEL_CLAUDE_TOOLS"),
    ("CODE_IDLE_TIMEOUT_SECS", "KAEL_IDLE_TIMEOUT_SECS"),
    ("CODE_PERMISSION_MODE", "KAEL_PERMISSION_MODE"),
    ("CODE_STRONG_THRESHOLD", "KAEL_STRONG_THRESHOLD"),
];
/// TypeSafe's own key: it names the Jev models' provider, not this product, so no Kael twin.
const TYPESAFE_KEY: &str = "JEV_API_KEY";
/// The mark every turn's CLI and what it starts carry, new for each turn. It is no setting, so it
/// has no twin: a process that sheds it would get it back from the twin, and what compares
/// settings (the workers' background process) would see new ones at every turn.
pub const TURN_MARK: &str = "KAEL_TURN";

/// The Kael name for a `JEV_` setting: `JEV_THEME` is `KAEL_THEME`, `JEV_ROUTER_ENV` is
/// `KAEL_ENV`. `None` for `JEV_API_KEY` and for names outside the `JEV_` family.
pub fn kael_twin(jev_name: &str) -> Option<String> {
    if jev_name == TYPESAFE_KEY {
        return None;
    }
    if let Some((_, kael)) = RENAMED.iter().find(|(jev, _)| *jev == jev_name) {
        return Some((*kael).to_string());
    }
    let rest = jev_name.strip_prefix(JEV_PREFIX).filter(|r| !r.is_empty())?;
    Some(format!("{KAEL_PREFIX}{rest}"))
}

/// The `JEV_` setting a `KAEL_` name stands for: the inverse of [`kael_twin`]. `None` for
/// `KAEL_API_KEY` (which would otherwise replace TypeSafe's key) and for other names.
pub fn jev_twin(kael_name: &str) -> Option<String> {
    if let Some((jev, _)) = RENAMED.iter().find(|(_, kael)| *kael == kael_name) {
        return Some((*jev).to_string());
    }
    let rest = kael_name.strip_prefix(KAEL_PREFIX).filter(|r| !r.is_empty() && kael_name != TURN_MARK)?;
    let jev = format!("{JEV_PREFIX}{rest}");
    (jev != TYPESAFE_KEY && !RENAMED.iter().any(|(old, _)| *old == jev)).then_some(jev)
}

/// The settings to set from `vars` (a process environment) so both names of each setting hold
/// the same value: each non-empty `KAEL_` variable copied onto its [`jev_twin`] (the Kael name
/// wins), and each non-empty `JEV_` variable whose Kael name is unset copied onto its
/// [`kael_twin`]. Pure so it is testable without touching the real environment.
pub fn kael_aliases(vars: impl IntoIterator<Item = (String, String)>) -> Vec<(String, String)> {
    let set: std::collections::BTreeMap<String, String> = vars.into_iter().filter(|(_, v)| !v.is_empty()).collect();
    let mut out: Vec<(String, String)> = set
        .iter()
        .filter_map(|(name, value)| match (jev_twin(name), kael_twin(name)) {
            (Some(jev), _) => Some((jev, value.clone())),
            (None, Some(kael)) if !set.contains_key(&kael) => Some((kael, value.clone())),
            _ => None,
        })
        .collect();
    out.sort();
    out
}

/// Get out of another service's turn that started this program ([`super::service_turn`]), and give
/// every setting in the environment both its names ([`kael_aliases`]), so code that reads
/// either name honours the other too, then move an old key file to its new name
/// ([`move_key_file_to_kael`]). Call once at the start of a program, next to
/// [`super::platform::ensure_home`], before any thread reads the environment.
pub fn apply_kael_names() {
    super::service_turn::leave();
    for (name, value) in kael_aliases(std::env::vars()) {
        std::env::set_var(name, value);
    }
    if std::env::var(JEV_ENV_OVERRIDE).is_err() {
        if let Ok(home) = std::env::var("HOME") {
            let _ = move_key_file_to_kael(Path::new(&home));
        }
    }
}

/// The key file's name before the rename, in the home folder.
const JEV_KEY_FILE: &str = ".jev-router.env";
/// The key file's name after the rename, in the home folder.
const KAEL_KEY_FILE: &str = ".kael.env";

/// Whether `home` holds a key file under the old name only, so it should move: the old name
/// is a real file (or someone's own link, say into a dotfiles folder) and the new name is free.
/// A link at the old name that points at the new name is one this move left behind.
pub fn key_file_should_move(home: &Path, exists: &dyn Fn(&Path) -> bool, link_target: &dyn Fn(&Path) -> Option<PathBuf>) -> bool {
    let (old, new) = (home.join(JEV_KEY_FILE), home.join(KAEL_KEY_FILE));
    let left_behind = link_target(&old).is_some_and(|t| t == Path::new(KAEL_KEY_FILE) || t == new);
    exists(&old) && !left_behind && !exists(&new)
}

/// Rename `~/.jev-router.env` to `~/.kael.env` and leave a link at the old name, so an older
/// jev-code, or a script that reads the old path, still finds the keys. Unix only: making a link
/// on Windows needs rights most people do not have, and the old name is still read there.
/// Returns whether the file moved.
pub fn move_key_file_to_kael(home: &Path) -> std::io::Result<bool> {
    if cfg!(not(unix)) {
        return Ok(false);
    }
    let exists = |p: &Path| std::fs::symlink_metadata(p).is_ok();
    let link_target = |p: &Path| std::fs::read_link(p).ok();
    if !key_file_should_move(home, &exists, &link_target) {
        return Ok(false);
    }
    let (old, new) = (home.join(JEV_KEY_FILE), home.join(KAEL_KEY_FILE));
    std::fs::rename(&old, &new)?;
    #[cfg(unix)]
    std::os::unix::fs::symlink(KAEL_KEY_FILE, &old)?;
    Ok(true)
}

/// The first non-empty value for any of `names`, reading `text` as `KEY=VALUE`
/// lines. Accepts a leading `export `, trims whitespace and one layer of quotes,
/// and skips lines whose value is empty. File order decides between several names.
pub fn parse_any(text: &str, names: &[&str]) -> Option<String> {
    text.lines().find_map(|line| {
        let line = line.trim().trim_start_matches("export ").trim();
        let (key, value) = line.split_once('=')?;
        names
            .contains(&key.trim())
            .then(|| value.trim().trim_matches(|c| c == '"' || c == '\'').to_string())
            .filter(|v| !v.is_empty())
    })
}

/// The name a `NAME=value` line sets (`export ` allowed), or `None` for a comment, a blank
/// line or anything else.
fn setting_name(line: &str) -> Option<&str> {
    let line = line.trim();
    let line = line.strip_prefix("export ").map(str::trim_start).unwrap_or(line);
    let (name, _) = line.split_once('=')?;
    let name = name.trim();
    (!name.is_empty() && !name.starts_with('#')).then_some(name)
}

/// `lines` joined back with the line ending `text` used (`\r\n` when it had one), ending in one.
fn join_like(text: &str, lines: &[String]) -> String {
    if lines.is_empty() {
        return String::new();
    }
    let end = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut out = lines.join(end);
    out.push_str(end);
    out
}

/// `text` with `name` set to `value`. The first line that sets `name` is replaced in place
/// (keeping an `export ` in front), else the first commented-out `# name=` line with nothing after
/// it (one with a value may be a key the person put aside), else a line is added at the end. Any later line that sets `name` again is dropped, so the file holds one
/// value for it. Every other line, comments included, is kept as it was.
pub fn set_line(text: &str, name: &str, value: &str) -> String {
    let commented = |line: &str| {
        let line = line.trim_start().strip_prefix('#').filter(|line| setting_name(line) == Some(name));
        line.and_then(|line| line.split_once('=')).is_some_and(|(_, value)| value.trim().is_empty())
    };
    let mut lines: Vec<String> = text.lines().map(str::to_string).collect();
    let set_at = lines.iter().position(|l| setting_name(l) == Some(name));
    let exported = set_at.is_some_and(|i| lines[i].trim_start().starts_with("export "));
    let new_line = format!("{}{name}={value}", if exported { "export " } else { "" });
    let at = set_at.or_else(|| lines.iter().position(|l| commented(l)));
    match at {
        Some(i) => lines[i] = new_line,
        None => lines.push(new_line),
    }
    let at = at.unwrap_or(lines.len() - 1);
    let kept: Vec<String> = lines.into_iter().enumerate().filter(|(i, l)| *i == at || setting_name(l) != Some(name)).map(|(_, l)| l).collect();
    join_like(text, &kept)
}

/// `text` without the lines that set any of `names`; comments and other settings stay.
pub fn remove_settings(text: &str, names: &[&str]) -> String {
    let kept: Vec<String> = text.lines().filter(|l| !setting_name(l).is_some_and(|n| names.contains(&n))).map(str::to_string).collect();
    join_like(text, &kept)
}

/// The file a write to `path` lands in: `path` itself, or the file it points to when it is a
/// symlink (a key file kept in a dotfiles folder), so the link stays a link.
pub(super) fn link_target(path: &Path) -> PathBuf {
    let mut at = path.to_path_buf();
    for _ in 0..8 {
        match std::fs::read_link(&at) {
            Ok(to) => at = at.parent().map(|dir| dir.join(&to)).unwrap_or(to),
            Err(_) => break,
        }
    }
    at
}

/// How long a save waits for another program saving the same file. It is longer than
/// [`STALE_LOCK`], so a lock left by a crash is always cleared within one wait.
const SAVE_WAIT: std::time::Duration = std::time::Duration::from_secs(6);
/// A lock file older than this was left by a program that stopped mid-save (a save itself
/// takes milliseconds).
const STALE_LOCK: std::time::Duration = std::time::Duration::from_secs(5);

/// Held while one program saves the key file; the lock file goes when it is dropped.
pub(super) struct SaveLock(PathBuf);

impl Drop for SaveLock {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Whether the lock is older than [`STALE_LOCK`], or has a time that no clock gave it.
fn is_stale(lock: &Path) -> bool {
    std::fs::symlink_metadata(lock).and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().map_or(true, |age| age > STALE_LOCK))
}

/// Takes a stale lock away. Another program can do that at the same moment and have a lock of
/// its own by now, so it is moved aside and looked at once more.
fn clear_stale(lock: &Path) -> std::io::Result<()> {
    if std::fs::symlink_metadata(lock).is_ok_and(|m| m.is_dir()) {
        return Err(std::io::Error::other(format!("the folder {} is in the way", lock.display())));
    }
    let aside = lock.with_extension(format!("lock-{}", std::process::id()));
    match std::fs::rename(lock, &aside) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        moved => moved?,
    }
    if !is_stale(&aside) {
        let _ = std::fs::hard_link(&aside, lock);
    }
    std::fs::remove_file(&aside)
}

/// Take `<file>.lock` next to `target`, so two programs saving at once do not undo each other.
pub(super) fn lock(target: &Path) -> std::io::Result<SaveLock> {
    let name = target.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let lock = target.with_file_name(format!("{name}.lock"));
    let started = std::time::Instant::now();
    loop {
        match super::private_file::new_private_file(&lock) {
            Ok(_) => return Ok(SaveLock(lock)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                if started.elapsed() > SAVE_WAIT {
                    return Err(std::io::Error::new(std::io::ErrorKind::WouldBlock, format!("another program is saving {}, or left {} behind", target.display(), lock.display())));
                } else if is_stale(&lock) {
                    clear_stale(&lock)?;
                } else {
                    std::thread::sleep(std::time::Duration::from_millis(25));
                }
            }
            Err(e) => return Err(e),
        }
    }
}

/// Change the key file at `path` with `edit`, which gets its text (empty when it is missing) and
/// returns the new text. The file is replaced whole through a temporary file and a rename, so a
/// crash or a full disk never leaves half a file and never loses the other keys in it. A
/// symlinked key file is written through, and two programs saving at once take turns.
///
/// The file is made readable by its owner only: mode 600 on Unix; on Windows its inherited
/// access is replaced by one grant to the signed-in user (with `icacls`, as OpenSSH advises for
/// key files). Returns whether that worked; on Windows a failure leaves the home folder's own
/// access, which already keeps other users out.
pub fn update_settings(path: &Path, edit: impl FnOnce(&str) -> String) -> std::io::Result<bool> {
    let target = link_target(path);
    if let Some(dir) = target.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir)?;
    }
    let _lock = lock(&target)?;
    let text = match std::fs::read_to_string(&target) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e),
    };
    let text = edit(&text);
    retry_while_held(|| super::private_file::write_atomic(&target, &text))?;
    Ok(restrict_to_owner(&target))
}

/// Run `write` again a few times while Windows says the file is held (an antivirus or indexer
/// that has it open for a moment makes the rename fail with access denied).
#[cfg(windows)]
pub(super) fn retry_while_held(write: impl Fn() -> std::io::Result<()>) -> std::io::Result<()> {
    let mut tries = 0;
    loop {
        match write() {
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied && tries < 8 => {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(50 * tries));
            }
            done => return done,
        }
    }
}

/// On Unix a refused write is final.
#[cfg(not(windows))]
pub(super) fn retry_while_held(write: impl Fn() -> std::io::Result<()>) -> std::io::Result<()> {
    write()
}

/// Make `path` readable by its owner only. On Unix the file was written with mode 600.
#[cfg(unix)]
fn restrict_to_owner(_path: &Path) -> bool {
    true
}

/// Make `path` readable by its owner only: drop the access it inherits and grant the signed-in
/// user full control, nobody else. The user goes by their security ID (from `whoami /user`),
/// which is plain ASCII, so a name in another script or code page cannot break the grant.
#[cfg(windows)]
fn restrict_to_owner(path: &Path) -> bool {
    let quiet = |program: &str| {
        let mut c = std::process::Command::new(program);
        c.stdin(std::process::Stdio::null()).stderr(std::process::Stdio::null());
        c
    };
    let Some(sid) = quiet("whoami").args(["/user", "/fo", "csv", "/nh"]).output().ok().filter(|o| o.status.success()).and_then(|o| sid_of(&String::from_utf8_lossy(&o.stdout))) else {
        return false;
    };
    quiet("icacls")
        .arg(path)
        .args(["/inheritance:r", "/grant:r"])
        .arg(format!("*{sid}:F"))
        .stdout(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// The security ID in `whoami /user /fo csv /nh` output (`"DOMAIN\\name","S-1-5-21-…"`).
#[cfg(any(windows, test))]
fn sid_of(csv: &str) -> Option<String> {
    let sid = csv.trim().rsplit(',').next()?.trim().trim_matches('"');
    (sid.starts_with("S-1-") && sid.chars().all(|c| c.is_ascii_digit() || c == '-' || c == 'S')).then(|| sid.to_string())
}

/// Set `name` to `value` in the key file at `path` ([`set_line`] through [`update_settings`]).
pub fn save_setting(path: &Path, name: &str, value: &str) -> std::io::Result<()> {
    update_settings(path, |text| set_line(text, name, value)).map(|_| ())
}

/// Where the key file is for this process: the override, else the one in the home folder.
pub fn key_file() -> Option<PathBuf> {
    env_file_path(env_file_override(), std::env::var("HOME").ok())
}

/// [`parse_any`] for a single name.
pub fn parse(text: &str, name: &str) -> Option<String> {
    parse_any(text, &[name])
}

/// Where the key file lives: the override (`$KAEL_ENV` or `$JEV_ROUTER_ENV`) wins, else
/// `<home>/.jev-router.env` when only that older file exists, else `<home>/.kael.env`.
pub fn env_file_path(jev_router_env: Option<String>, home: Option<String>) -> Option<PathBuf> {
    env_file_path_with(jev_router_env, home, &|p| p.is_file())
}

/// [`env_file_path`] with the file check passed in, so the choice is testable without
/// touching the real file system.
pub fn env_file_path_with(
    override_path: Option<String>,
    home: Option<String>,
    exists: &dyn Fn(&Path) -> bool,
) -> Option<PathBuf> {
    if let Some(path) = override_path {
        return Some(PathBuf::from(path));
    }
    let home = PathBuf::from(home?);
    let (kael, jev) = (home.join(KAEL_KEY_FILE), home.join(JEV_KEY_FILE));
    Some(if !exists(&kael) && exists(&jev) { jev } else { kael })
}

/// The key file override from the environment: `$KAEL_ENV`, else `$JEV_ROUTER_ENV`.
fn env_file_override() -> Option<String> {
    from_env(KAEL_ENV_OVERRIDE).or_else(|| std::env::var(JEV_ENV_OVERRIDE).ok())
}

/// [`parse_any`] that accepts both names of each of `names`, whichever one is asked for: a
/// `KAEL_` line anywhere in the file wins over the `JEV_` lines, so a file being moved to the
/// new names can hold both.
pub fn parse_any_with_kael(text: &str, names: &[&str]) -> Option<String> {
    let kael: Vec<String> = names.iter().filter_map(|n| kael_twin(n).or_else(|| jev_twin(n).map(|_| (*n).to_string()))).collect();
    let rest: Vec<String> = names.iter().map(|n| jev_twin(n).unwrap_or_else(|| (*n).to_string())).collect();
    let kael: Vec<&str> = kael.iter().map(String::as_str).collect();
    let rest: Vec<&str> = rest.iter().map(String::as_str).collect();
    (!kael.is_empty()).then(|| parse_any(text, &kael)).flatten().or_else(|| parse_any(text, &rest))
}

/// A non-empty environment variable. Empty counts as unset so a blank `export X=`
/// cannot shadow a real key in the file.
pub fn from_env(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|v| !v.is_empty())
}

/// The first value for any of `names` in the key files ([`key_files_with`]); `None` when they
/// are missing or have none of them.
pub fn from_file_any(names: &[&str]) -> Option<String> {
    key_files().iter().find_map(|path| parse_any_with_kael(&std::fs::read_to_string(path).ok()?, names))
}

/// The key files of this person ([`key_files_with`]).
pub fn key_files() -> Vec<PathBuf> {
    key_files_with(env_file_override(), std::env::var("HOME").ok(), &|p| p.is_file())
}

/// The key files to read, in order: the override alone when one is set; else `~/.kael.env`,
/// then an older `~/.jev-router.env` that still exists. Reading both means a key added to a new
/// `~/.kael.env` (as every hint says) never hides the keys still in the old file, which stays
/// where it is on Windows.
pub fn key_files_with(override_path: Option<String>, home: Option<String>, exists: &dyn Fn(&Path) -> bool) -> Vec<PathBuf> {
    if let Some(path) = override_path {
        return vec![PathBuf::from(path)];
    }
    let Some(home) = home.map(PathBuf::from) else { return Vec::new() };
    [home.join(KAEL_KEY_FILE), home.join(JEV_KEY_FILE)].into_iter().filter(|p| exists(p)).collect()
}

/// `name` from the environment first, then from the key file.
pub fn lookup(name: &str) -> Option<String> {
    from_env(name).or_else(|| from_file_any(&[name]))
}

/// A number setting: `name` from the environment or the key file, parsed; `default` when
/// it is unset or not a number.
pub fn lookup_f64(name: &str, default: f64) -> f64 {
    parse_f64(lookup(name).as_deref(), default)
}

/// The pure half of [`lookup_f64`].
pub fn parse_f64(value: Option<&str>, default: f64) -> f64 {
    value.and_then(|v| v.trim().parse::<f64>().ok()).filter(|v| v.is_finite()).unwrap_or(default)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_security_id_is_read_from_whoami_csv() {
        assert_eq!(sid_of("\"PC\\Jos\u{e9}\",\"S-1-5-21-1004336348-1177238915-682003330-1001\"\r\n").as_deref(), Some("S-1-5-21-1004336348-1177238915-682003330-1001"));
        assert_eq!(sid_of("ERROR: something"), None);
        assert_eq!(sid_of(""), None);
    }

    #[test]
    fn number_settings_fall_back_to_the_default_when_unset_or_not_a_number() {
        assert_eq!(parse_f64(None, 0.85), 0.85);
        assert_eq!(parse_f64(Some(" 0.9 "), 0.85), 0.9);
        assert_eq!(parse_f64(Some("2"), 0.0), 2.0);
        for bad in ["", "abc", "NaN", "inf"] {
            assert_eq!(parse_f64(Some(bad), 7.0), 7.0, "{bad:?}");
        }
    }

    #[test]
    fn parses_plain_export_and_quoted_lines() {
        let text = "A=1\nexport B = \"two\"\n  C='three'  \n";
        assert_eq!(parse(text, "A").as_deref(), Some("1"));
        assert_eq!(parse(text, "B").as_deref(), Some("two"));
        assert_eq!(parse(text, "C").as_deref(), Some("three"));
    }

    #[test]
    fn missing_and_empty_values_are_none() {
        assert_eq!(parse("A=1\n", "B"), None);
        assert_eq!(parse("A=\nB=\"\"\n", "A"), None);
        assert_eq!(parse("A=\nB=\"\"\n", "B"), None);
        assert_eq!(parse("", "A"), None);
        assert_eq!(parse("no equals sign\n# A=1\n", "A"), None);
    }

    #[test]
    fn empty_line_is_skipped_and_search_continues() {
        assert_eq!(parse("A=\nA=2\n", "A").as_deref(), Some("2"));
    }

    #[test]
    fn name_must_match_exactly() {
        assert_eq!(parse("MY_A=1\nA_B=2\n", "A"), None);
    }

    #[test]
    fn value_keeps_inner_equals_signs() {
        assert_eq!(parse("A=x=y\n", "A").as_deref(), Some("x=y"));
    }

    #[test]
    fn any_of_several_names_takes_the_first_in_file_order() {
        let text = "JEV_API_KEY=second\nTYPESAFE_API_KEY=first\n";
        assert_eq!(parse_any(text, &["TYPESAFE_API_KEY", "JEV_API_KEY"]).as_deref(), Some("second"));
    }

    #[test]
    fn every_jev_setting_has_a_kael_name_except_typesafes_key() {
        assert_eq!(kael_twin("JEV_THEME").as_deref(), Some("KAEL_THEME"));
        assert_eq!(kael_twin("JEV_TRIAL").as_deref(), Some("KAEL_TRIAL"));
        assert_eq!(kael_twin("JEV_ROUTER_ENV").as_deref(), Some("KAEL_ENV"));
        assert_eq!(kael_twin("JEV_API_KEY"), None);
        assert_eq!(kael_twin("TYPESAFE_API_KEY"), None);
        assert_eq!(kael_twin("JEV_"), None);
    }

    #[test]
    fn kael_names_map_back_and_never_replace_typesafes_key() {
        assert_eq!(jev_twin("KAEL_THEME").as_deref(), Some("JEV_THEME"));
        assert_eq!(jev_twin("KAEL_ENV").as_deref(), Some("JEV_ROUTER_ENV"));
        assert_eq!(jev_twin("KAEL_API_KEY"), None);
        assert_eq!(jev_twin("KAEL_ROUTER_ENV"), None, "the override's Kael name is KAEL_ENV");
        assert_eq!(jev_twin("KAEL_"), None);
        assert_eq!(jev_twin(TURN_MARK), None, "a turn's mark is no setting");
        assert_eq!(kael_aliases([(TURN_MARK.to_string(), "7-1".to_string())]), []);
        assert_eq!(jev_twin("JEV_THEME"), None);
        assert_eq!(jev_twin("PATH"), None);
    }

    #[test]
    fn kael_twin_and_jev_twin_round_trip() {
        for jev in ["JEV_BELL", "JEV_THEME", "JEV_ROUTER_ENV", "JEV_DELEGATE_BIN"] {
            assert_eq!(jev_twin(&kael_twin(jev).unwrap()).as_deref(), Some(jev));
        }
    }

    #[test]
    fn aliases_give_each_non_empty_setting_both_names_with_kael_winning() {
        let vars = [
            ("KAEL_THEME", "dark"),
            ("KAEL_BELL", ""),
            ("KAEL_API_KEY", "not-typesafe"),
            ("KAEL_ENV", "/x/e"),
            ("JEV_VIM", "1"),
            ("HOME", "/h"),
        ]
        .map(|(k, v)| (k.to_string(), v.to_string()));
        let pairs = |list: &[(&str, &str)]| list.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect::<Vec<_>>();
        assert_eq!(kael_aliases(vars), pairs(&[("JEV_ROUTER_ENV", "/x/e"), ("JEV_THEME", "dark"), ("KAEL_VIM", "1")]));
        let both = [("JEV_THEME", "old"), ("KAEL_THEME", "new"), ("JEV_API_KEY", "k")].map(|(k, v)| (k.to_string(), v.to_string()));
        assert_eq!(kael_aliases(both), pairs(&[("JEV_THEME", "new")]), "the Kael value wins and TypeSafe's key gets no twin");
    }

    #[test]
    fn code_settings_have_kael_aliases() {
        for (code, kael) in [
            ("CODE_ALLOWED_TOOLS", "KAEL_ALLOWED_TOOLS"),
            ("CODE_CLAUDE_TOOLS", "KAEL_CLAUDE_TOOLS"),
            ("CODE_IDLE_TIMEOUT_SECS", "KAEL_IDLE_TIMEOUT_SECS"),
            ("CODE_PERMISSION_MODE", "KAEL_PERMISSION_MODE"),
            ("CODE_STRONG_THRESHOLD", "KAEL_STRONG_THRESHOLD"),
        ] {
            assert_eq!(kael_twin(code).as_deref(), Some(kael));
            assert_eq!(jev_twin(kael).as_deref(), Some(code));
        }
    }

    #[test]
    fn the_config_folder_setting_has_a_shorter_kael_name() {
        assert_eq!(kael_twin("JEV_CODE_CONFIG_DIR").as_deref(), Some("KAEL_CONFIG_DIR"));
        assert_eq!(jev_twin("KAEL_CONFIG_DIR").as_deref(), Some("JEV_CODE_CONFIG_DIR"));
        assert_eq!(jev_twin("KAEL_CODE_CONFIG_DIR"), None);
    }

    #[test]
    fn a_kael_name_asked_for_still_reads_an_old_jev_line() {
        assert_eq!(parse_any_with_kael("JEV_THEME=old\n", &["KAEL_THEME"]).as_deref(), Some("old"));
        assert_eq!(parse_any_with_kael("JEV_THEME=old\nKAEL_THEME=new\n", &["KAEL_THEME"]).as_deref(), Some("new"));
        assert_eq!(parse_any_with_kael("JEV_ROUTER_ENV=/e\n", &["KAEL_ENV"]).as_deref(), Some("/e"));
        assert_eq!(parse_any_with_kael("JEV_API_KEY=k\n", &["KAEL_API_KEY"]), None, "KAEL_API_KEY is not TypeSafe's key");
    }

    #[test]
    fn key_file_kael_lines_win_over_jev_lines() {
        let text = "JEV_THEME=old\nKAEL_THEME=new\nJEV_BELL=1\n";
        assert_eq!(parse_any_with_kael(text, &["JEV_THEME"]).as_deref(), Some("new"));
        assert_eq!(parse_any_with_kael(text, &["JEV_BELL"]).as_deref(), Some("1"));
        assert_eq!(parse_any_with_kael("KAEL_API_KEY=x\nJEV_API_KEY=k\n", &["JEV_API_KEY"]).as_deref(), Some("k"));
        assert_eq!(parse_any_with_kael("KAEL_API_KEY=x\n", &["JEV_API_KEY"]), None);
        assert_eq!(parse_any_with_kael("TYPESAFE_API_KEY=t\n", &["TYPESAFE_API_KEY", "JEV_API_KEY"]).as_deref(), Some("t"));
    }

    #[test]
    fn both_key_files_are_read_so_a_new_one_never_hides_the_old_keys() {
        let both = |p: &Path| p == Path::new("/h/.jev-router.env") || p == Path::new("/h/.kael.env");
        let jev_only = |p: &Path| p == Path::new("/h/.jev-router.env");
        assert_eq!(key_files_with(None, Some("/h".into()), &both), vec![PathBuf::from("/h/.kael.env"), PathBuf::from("/h/.jev-router.env")]);
        assert_eq!(key_files_with(None, Some("/h".into()), &jev_only), vec![PathBuf::from("/h/.jev-router.env")]);
        assert_eq!(key_files_with(Some("/x/e".into()), Some("/h".into()), &both), vec![PathBuf::from("/x/e")], "an override is the only file");
        assert_eq!(key_files_with(None, None, &both), Vec::<PathBuf>::new());
    }

    #[test]
    fn key_file_is_kael_env_unless_only_the_old_file_exists() {
        let none = |_: &Path| false;
        let kael_only = |p: &Path| p == Path::new("/h/.kael.env");
        let jev_only = |p: &Path| p == Path::new("/h/.jev-router.env");
        let both = |p: &Path| kael_only(p) || jev_only(p);
        assert_eq!(env_file_path_with(None, Some("/h".into()), &none), Some(PathBuf::from("/h/.kael.env")));
        assert_eq!(env_file_path_with(None, Some("/h".into()), &kael_only), Some(PathBuf::from("/h/.kael.env")));
        assert_eq!(env_file_path_with(None, Some("/h".into()), &jev_only), Some(PathBuf::from("/h/.jev-router.env")));
        assert_eq!(env_file_path_with(None, Some("/h".into()), &both), Some(PathBuf::from("/h/.kael.env")));
        assert_eq!(env_file_path_with(Some("/x/e".into()), Some("/h".into()), &kael_only), Some(PathBuf::from("/x/e")));
        assert_eq!(env_file_path_with(None, None, &kael_only), None);
    }

    #[test]
    fn the_old_key_file_moves_only_when_the_new_name_is_free() {
        let home = Path::new("/h");
        let no_link = |_: &Path| None;
        let jev_only = |p: &Path| p == Path::new("/h/.jev-router.env");
        let both = |p: &Path| p == Path::new("/h/.jev-router.env") || p == Path::new("/h/.kael.env");
        assert!(key_file_should_move(home, &jev_only, &no_link));
        assert!(!key_file_should_move(home, &both, &no_link), "never overwrite a ~/.kael.env");
        assert!(!key_file_should_move(home, &|_: &Path| false, &no_link), "nothing to move");
        let dotfiles = |_: &Path| Some(PathBuf::from("/h/dotfiles/jev-router.env"));
        assert!(key_file_should_move(home, &jev_only, &dotfiles), "someone's own link moves like a file");
        let ours = |_: &Path| Some(PathBuf::from(".kael.env"));
        assert!(!key_file_should_move(home, &jev_only, &ours), "the link a move left behind stays");
    }

    #[cfg(unix)]
    #[test]
    fn moving_the_key_file_keeps_a_link_at_the_old_name() {
        let home = std::env::temp_dir().join(format!("jev-kael-move-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        std::fs::create_dir_all(&home).unwrap();
        std::fs::write(home.join(".jev-router.env"), "JEV_THEME=dark\n").unwrap();

        assert!(move_key_file_to_kael(&home).unwrap());
        assert_eq!(std::fs::read_to_string(home.join(".kael.env")).unwrap(), "JEV_THEME=dark\n");
        assert_eq!(std::fs::read_link(home.join(".jev-router.env")).unwrap(), PathBuf::from(".kael.env"));
        assert_eq!(std::fs::read_to_string(home.join(".jev-router.env")).unwrap(), "JEV_THEME=dark\n", "old readers still see the keys");
        assert!(!move_key_file_to_kael(&home).unwrap(), "a second start moves nothing");
        std::fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn setting_a_line_replaces_the_first_setting_or_comment_or_appends() {
        assert_eq!(set_line("", "JEV_API_KEY", "k"), "JEV_API_KEY=k\n");
        assert_eq!(set_line("A=1", "JEV_API_KEY", "k"), "A=1\nJEV_API_KEY=k\n", "a file without a last line break gets one");
        assert_eq!(set_line("A=1\nexport JEV_API_KEY=old\nB=2\n", "JEV_API_KEY", "k"), "A=1\nexport JEV_API_KEY=k\nB=2\n", "`export` is kept");
        assert_eq!(set_line("# the Jev key\n# JEV_API_KEY=\nA=1\n", "JEV_API_KEY", "k"), "# the Jev key\nJEV_API_KEY=k\nA=1\n");
        assert_eq!(set_line("# JEV_API_KEY=aside\nA=1\n", "JEV_API_KEY", "k"), "# JEV_API_KEY=aside\nA=1\nJEV_API_KEY=k\n", "a key put aside stays");
        assert_eq!(set_line("JEV_API_KEY_OLD=x\n", "JEV_API_KEY", "k"), "JEV_API_KEY_OLD=x\nJEV_API_KEY=k\n", "a longer name is another setting");
        assert_eq!(set_line("JEV_API_KEY=\nA=1\nJEV_API_KEY=old\n", "JEV_API_KEY", "new"), "JEV_API_KEY=new\nA=1\n", "a later duplicate is dropped");
        assert_eq!(set_line("# JEV_API_KEY=\nJEV_API_KEY=old\n", "JEV_API_KEY", "new"), "# JEV_API_KEY=\nJEV_API_KEY=new\n", "a real setting wins over a comment");
        assert_eq!(set_line("A=1\r\nB=2\r\n", "JEV_API_KEY", "k"), "A=1\r\nB=2\r\nJEV_API_KEY=k\r\n", "Windows line endings are kept");
    }

    #[test]
    fn removing_settings_drops_every_line_for_those_names_and_keeps_the_rest() {
        let text = "# keys\nTYPESAFE_API_KEY=t\nA=1\nexport JEV_API_KEY=k\n# JEV_API_KEY=\nJEV_API_KEY_OLD=x\n";
        assert_eq!(remove_settings(text, &["JEV_API_KEY", "TYPESAFE_API_KEY"]), "# keys\nA=1\n# JEV_API_KEY=\nJEV_API_KEY_OLD=x\n");
        assert_eq!(remove_settings("JEV_API_KEY=k\n", &["JEV_API_KEY"]), "");
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("jev-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[cfg(unix)]
    fn mode(path: &Path) -> u32 {
        std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(path).unwrap().permissions()) & 0o777
    }

    #[test]
    fn saving_a_setting_creates_an_owner_only_file_and_keeps_other_lines() {
        let dir = scratch("save-setting");
        let path = dir.join(".kael.env");
        save_setting(&path, "JEV_API_KEY", "first").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "JEV_API_KEY=first\n");
        #[cfg(unix)]
        assert_eq!(mode(&path), 0o600);
        std::fs::write(&path, "DEEPSEEK_API_KEY=d\nJEV_API_KEY=first\n").unwrap();
        save_setting(&path, "JEV_API_KEY", "second").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "DEEPSEEK_API_KEY=d\nJEV_API_KEY=second\n");
        let left: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(left, vec![std::ffi::OsString::from(".kael.env")], "no temporary or lock file is left behind");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_readable_key_file_becomes_owner_only_and_the_key_is_never_written_into_it_while_readable() {
        let dir = scratch("save-perms");
        let path = dir.join(".kael.env");
        std::fs::write(&path, "DEEPSEEK_API_KEY=d\n").unwrap();
        std::fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o644)).unwrap();
        let before = std::os::unix::fs::MetadataExt::ino(&std::fs::metadata(&path).unwrap());
        save_setting(&path, "JEV_API_KEY", "k").unwrap();
        assert_eq!(mode(&path), 0o600);
        assert_ne!(std::os::unix::fs::MetadataExt::ino(&std::fs::metadata(&path).unwrap()), before, "a new owner-only file replaced the readable one");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "DEEPSEEK_API_KEY=d\nJEV_API_KEY=k\n");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_symlinked_key_file_is_written_through_and_stays_a_link() {
        let dir = scratch("save-link");
        std::fs::create_dir(dir.join("dotfiles")).unwrap();
        std::fs::write(dir.join("dotfiles/kael.env"), "A=1\n").unwrap();
        let path = dir.join(".kael.env");
        std::os::unix::fs::symlink("dotfiles/kael.env", &path).unwrap();
        save_setting(&path, "JEV_API_KEY", "k").unwrap();
        assert!(std::fs::symlink_metadata(&path).unwrap().file_type().is_symlink());
        assert_eq!(std::fs::read_to_string(dir.join("dotfiles/kael.env")).unwrap(), "A=1\nJEV_API_KEY=k\n");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[cfg(windows)]
    #[test]
    fn on_windows_the_key_file_is_open_to_the_signed_in_user_only() {
        let dir = scratch("save-acl");
        let path = dir.join(".kael.env");
        assert!(update_settings(&path, |_| "JEV_API_KEY=k\n".into()).unwrap(), "icacls narrowed the access");
        let acl = String::from_utf8_lossy(&std::process::Command::new("icacls").arg(&path).output().unwrap().stdout).to_string();
        let user = String::from_utf8_lossy(&std::process::Command::new("whoami").output().unwrap().stdout).trim().to_lowercase();
        assert!(acl.to_lowercase().contains(&user), "{acl}");
        assert!(!acl.contains("BUILTIN\\Users") && !acl.contains("Everyone") && !acl.contains("(I)"), "nothing inherited, no one else: {acl}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_save_waits_for_another_one_and_clears_a_lock_left_by_a_crash() {
        let dir = scratch("save-lock");
        let path = dir.join(".kael.env");
        let lock = dir.join(".kael.env.lock");
        std::fs::write(&lock, "").unwrap();
        let release = std::thread::spawn({
            let lock = lock.clone();
            move || {
                std::thread::sleep(std::time::Duration::from_millis(200));
                std::fs::remove_file(lock).unwrap();
            }
        });
        save_setting(&path, "A", "1").unwrap();
        release.join().unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "A=1\n");
        std::fs::write(&lock, "").unwrap();
        let old = std::time::SystemTime::now() - std::time::Duration::from_secs(120);
        std::fs::File::options().write(true).open(&lock).unwrap().set_modified(old).unwrap();
        save_setting(&path, "B", "2").unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "A=1\nB=2\n");
        assert!(!lock.exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn many_saves_at_once_lose_nothing() {
        let dir = scratch("save-race");
        let path = dir.join(".kael.env");
        let saves: Vec<_> = (0..8).map(|i| { let path = path.clone(); std::thread::spawn(move || save_setting(&path, &format!("K{i}"), "v").unwrap()) }).collect();
        saves.into_iter().for_each(|t| t.join().unwrap());
        let text = std::fs::read_to_string(&path).unwrap();
        assert!((0..8).all(|i| text.contains(&format!("K{i}=v\n"))), "{text}");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn env_file_path_prefers_the_override_then_home() {
        assert_eq!(env_file_path(Some("/x/e".into()), Some("/h".into())), Some(PathBuf::from("/x/e")));
        assert_eq!(env_file_path(None, Some("/h".into())), Some(PathBuf::from("/h/.kael.env")));
        assert_eq!(env_file_path(None, None), None);
    }
}
