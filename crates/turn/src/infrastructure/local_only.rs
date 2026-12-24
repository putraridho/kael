//! Local-only mode for the programs that keep no session of their own: `kael-ask`, `kael-chat`,
//! `kael-gateway`, `kael-delegate-mcp` and the tools that measure the router. The first
//! four ask right before something would leave, so a mode turned on while the program runs counts for
//! what comes next.

use std::path::Path;

use kael_approval::infrastructure::layered_settings::Layered;
use kael_shared::infrastructure::env_file;
use kael_shared::infrastructure::jsonl_log;
use kael_shared::infrastructure::system_host::SystemHost;

use crate::application::guards::says_local_only;
use crate::application::privacy_files;

/// Why nothing written in the project `dir` may leave this computer, or `None` when it may.
/// `KAEL_LOCAL_ONLY` of this program's environment wins over the settings files, as everywhere.
pub fn why(dir: &Path) -> Option<String> {
    let set_here = env_file::from_env(MODE).filter(|value| !value.trim().is_empty());
    let files = if set_here.is_some() { Layered::default() } else { Layered::for_project(dir) };
    why_with(set_here.as_deref(), &[files], dir, "KAEL_LOCAL_ONLY=0")
}

/// [`why`] for a program that serves every terminal, whose own environment is that of whoever
/// started it first: there it can turn the mode on, never off against a file. Without a `dir` only
/// what holds in every project counts, not what is said where the program happens to be.
pub fn why_for_everyone(dir: Option<&Path>) -> Option<String> {
    let dir = dir.unwrap_or(Path::new("/"));
    let set_here = env_file::from_env(MODE).filter(|value| says_local_only(Some(value)));
    let mut files = vec![Layered::for_everyone(dir)];
    if env_file::from_env("JEV_PROFILE").is_some() {
        files.push(Layered::for_project(dir));
    }
    why_with(set_here.as_deref(), &files, dir, "KAEL_LOCAL_ONLY=0 in config.env")
}

fn why_with(set_here: Option<&str>, files: &[Layered], dir: &Path, off: &str) -> Option<String> {
    let on = |place: &str| Some(format!("local-only mode is on ({place}), and every model Kael can use is online"));
    if says_local_only(set_here) {
        return on("KAEL_LOCAL_ONLY");
    }
    if let Some((_, place)) = files.iter().filter_map(Layered::local_only).find(|(value, _)| says_local_only(Some(value))) {
        return on(&format!("KAEL_LOCAL_ONLY in {place}"));
    }
    let (policy, problems) = privacy_files::load(&SystemHost, jsonl_log::state_dir().as_deref(), dir);
    if policy.local_only() {
        let unread = problems.iter().find(|(_, e)| e.line == 0).map(|(file, e)| format!("{}: {e}", file.display()));
        return unread.or_else(|| on("privacy.rules"));
    }
    files.iter().find_map(Layered::hidden_local_only).map(|slip| format!("{}. Correct it, or set {off} to turn the mode off", may_be_on(slip)))
}

/// What the person is told when `slip`, a part of the settings that doesn't count, may have been meant
/// to turn local-only mode on.
pub fn may_be_on(slip: &str) -> String {
    format!("local-only mode may be on, as this part of the settings doesn't count: {slip}")
}

/// The name [`Layered`] and the environment know the mode by.
const MODE: &str = "JEV_LOCAL_ONLY";
