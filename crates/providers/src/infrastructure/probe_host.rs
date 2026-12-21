//! Machine facts used by provider probes.

use std::path::{Path, PathBuf};
use std::process::Stdio;

use crate::domain::availability::host::find_on_path;
use crate::domain::availability::mise::{is_mise_wrapper, mise_data_dir, really_installed};

fn is_executable_file(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else { return false };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.is_file() && meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        meta.is_file()
    }
}

pub fn home() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from)
}

pub fn read_home_file(rel: &str) -> Option<String> {
    std::fs::read_to_string(home()?.join(rel)).ok()
}

pub fn home_path_exists(rel: &str) -> bool {
    home().is_some_and(|h| h.join(rel).exists())
}

pub fn installed_for_real(bin: &str) -> bool {
    if kael_shared::domain::platform::is_path(bin) {
        return is_executable_file(Path::new(bin)) && !is_mise_wrapper(Path::new(bin));
    }
    let dirs: Vec<PathBuf> = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    let candidates = find_on_path(bin, &dirs, &is_executable_file);
    let data = mise_data_dir(std::env::var("MISE_DATA_DIR").ok(), std::env::var("XDG_DATA_HOME").ok(), home());
    really_installed(&candidates, data.is_some_and(|d| mise_installs_binary(&d, bin)))
}

/// The first real executable called `bin` on PATH (a lazy mise wrapper does not count), for a stamp of its file.
pub fn find_binary(bin: &str) -> Option<PathBuf> {
    let dirs: Vec<PathBuf> = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    find_on_path(bin, &dirs, &is_executable_file).into_iter().find(|p| !is_mise_wrapper(p))
}

pub fn mise_installs_binary(data_dir: &Path, bin: &str) -> bool {
    let subdirs = |dir: &Path| -> Vec<PathBuf> {
        std::fs::read_dir(dir).map(|entries| entries.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect()).unwrap_or_default()
    };
    let versions = subdirs(&data_dir.join("installs")).iter().flat_map(|tool| subdirs(tool)).collect::<Vec<_>>();
    crate::domain::availability::mise::mise_installs_binary(&versions, bin, &is_executable_file)
}

pub struct Captured {
    pub ok: bool,
    pub text: String,
}

/// Whether `program` writes settings into the folder it starts in: Grok leaves a
/// `.grok/settings.json` there even when only asked for its version or models.
pub fn writes_into_cwd(program: &str) -> bool {
    Path::new(program).file_stem().is_some_and(|name| name == "grok")
}

/// A private folder for probes that must not run in the user's project.
fn probe_dir() -> Option<PathBuf> {
    let dir = kael_shared::infrastructure::jsonl_log::state_dir()?.join("probe");
    std::fs::create_dir_all(&dir).ok()?;
    Some(dir)
}

pub fn probe_command(program: &str, args: &[&str]) -> tokio::process::Command {
    let mut cmd = tokio::process::Command::new(program);
    cmd.args(args).env("MISE_OFFLINE", "1").stdin(Stdio::null()).kill_on_drop(true);
    if let Some(dir) = writes_into_cwd(program).then(probe_dir).flatten() {
        cmd.current_dir(dir);
    }
    cmd
}

pub async fn run_capture(program: &str, args: &[&str]) -> Option<Captured> {
    let out = probe_command(program, args).output().await.ok()?;
    let text = format!("{}\n{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    Some(Captured { ok: out.status.success(), text })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_grok_probe_never_runs_in_the_callers_folder() {
        for program in ["grok", "/usr/local/bin/grok", "grok.exe"] {
            assert!(probe_command(program, &["models"]).as_std().get_current_dir().is_some(), "{program}");
        }
        assert_eq!(probe_command("codex", &["--version"]).as_std().get_current_dir(), None);
    }
}
