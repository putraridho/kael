//! Test-only helpers: `fixture!` loads a recorded provider output, `golden!` loads an expected-bytes file,
//! `unified_patch` writes a diff, `scratch_dir` makes a fresh temp directory, `git_repo` runs git in one and makes a committed repository.

pub mod fixture;
pub mod golden;
pub mod capture;
pub mod fake_jev;
pub mod git_repo;
pub mod scratch_dir;
pub mod unified_patch;
pub mod temp_folder;

/// A fake `claude` and `codex` for their plugin commands.
pub const PLUGIN_INSTALLER: &str = include_str!("plugin_installer.sh");
/// A fake `grok` and `agy` for theirs.
pub const PLUGIN_TAKER: &str = include_str!("plugin_taker.sh");
