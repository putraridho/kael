//! Helpers every command shares: the repository root and running a program for its output.

use std::path::PathBuf;
use std::process::Command;

/// The repository root (the folder above `xtask/`), whatever the current directory is.
pub fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).parent().expect("xtask sits in the repository root").to_path_buf()
}

/// Run `program args` and return its stdout as lines, or `None` when it fails to start or exits non-zero.
pub fn lines(program: &str, args: &[&str]) -> Option<Vec<String>> {
    let out = Command::new(program).args(args).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).lines().map(str::to_string).collect())
}

/// Kael's state folder under `base` (`~/.local/state` or `$XDG_STATE_HOME`): `kael`, or the
/// older `jev-router` while only that one exists (Kael moves it on its next start).
pub fn state_folder(base: &std::path::Path) -> PathBuf {
    let (kael, old) = (base.join("kael"), base.join("jev-router"));
    if !kael.exists() && old.exists() {
        old
    } else {
        kael
    }
}

/// The Kael program a benchmark runs: `KAEL_BIN`, else the older `JEV_CODE_BIN`, else `kael` on
/// PATH.
pub fn kael_binary() -> String {
    binary_from(std::env::var("KAEL_BIN").ok(), std::env::var("JEV_CODE_BIN").ok())
}

fn binary_from(kael: Option<String>, old: Option<String>) -> String {
    kael.or(old).filter(|b| !b.is_empty()).unwrap_or_else(|| "kael".into())
}

/// Write the program `text` to `path` for a test to run. A shell writes it: a file that this
/// process holds open for writing leaks into what a test beside it starts, and running it then
/// fails with "Text file busy".
#[cfg(test)]
pub fn write_program(path: &std::path::Path, text: &str) {
    use std::io::Write as _;
    let mut sh = std::process::Command::new("sh").args(["-c", r#"cat > "$0" && chmod 755 "$0""#]).arg(path).stdin(std::process::Stdio::piped()).spawn().unwrap();
    sh.stdin.take().unwrap().write_all(text.as_bytes()).unwrap();
    assert!(sh.wait().unwrap().success(), "{} is written", path.display());
}

#[cfg(test)]
mod tests {
    use super::binary_from;

    #[test]
    fn a_benchmark_runs_kael_unless_told_otherwise() {
        assert_eq!(binary_from(None, None), "kael");
        assert_eq!(binary_from(None, Some("/opt/jev-code".into())), "/opt/jev-code", "the older setting still works");
        assert_eq!(binary_from(Some("/opt/kael".into()), Some("/opt/jev-code".into())), "/opt/kael");
    }
}
