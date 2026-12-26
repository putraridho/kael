//! Whether a Codex can go without one plugin and have the others.

use std::collections::BTreeMap;
use std::path::Path;
use std::process::Command;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use crate::infrastructure::mcp_health_check::{run_command, Stop};
use crate::infrastructure::mcp_list::Provider;
use kael_shared::infrastructure::env_file;

/// The first that can. An older one has to go without all of them.
/// FOUND with codex 0.151.0, 0.155.0, 0.159.3, 0.160.0, 0.167.0 and 0.180.0, and not with 0.150.0 and 0.150.1 (2026-12-26).
const FIRST: (u32, u32) = (0, 151);

/// How long Codex is waited for to say its version.
const TIMEOUT: Duration = Duration::from_secs(5);

/// The version that each program said last, for as long as Kael runs.
static SAID: Mutex<BTreeMap<String, String>> = Mutex::new(BTreeMap::new());

/// Whether the Codex of this `version` can. One that nobody can tell can't.
pub(in crate::infrastructure) fn one(version: &str) -> bool {
    let mut numbers = version.split(|c: char| !c.is_ascii_digit()).map_while(|number| number.parse::<u32>().ok());
    numbers.next().zip(numbers.next()).is_some_and(|version| version >= FIRST)
}

/// The version of a server that calls itself `agent`: `kael/0.180.0 (…`.
pub(in crate::infrastructure) fn version_of(agent: &str) -> &str {
    agent.split_once('/').and_then(|(_, rest)| rest.split_whitespace().next()).unwrap_or_default()
}

/// Keep the `version` that `program` said in a turn, since it can have been updated.
pub(in crate::infrastructure) fn note(program: &str, version: &str) {
    if !version.is_empty() {
        SAID.lock().unwrap_or_else(PoisonError::into_inner).insert(program.into(), version.into());
    }
}

/// The version of the Codex that Kael runs, from `codex --version` in `dir`: `codex-cli 0.180.0`.
pub(in crate::infrastructure) fn version_here(dir: &Path) -> Option<String> {
    let (variable, command) = Provider::Codex.command();
    let program = env_file::lookup(variable).unwrap_or_else(|| command.into());
    let said = SAID.lock().unwrap_or_else(PoisonError::into_inner).get(&program).cloned();
    if said.is_some() {
        return said;
    }
    let mut asked = Command::new(&program);
    asked.arg("--version").current_dir(dir);
    let answer = run_command(asked, None, TIMEOUT, &Stop::default(), |_| {}).ok()?;
    let version = answer.lines().find_map(|line| line.trim().strip_prefix("codex-cli ")).map(|version| version.trim().to_string())?;
    note(&program, &version);
    Some(version)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_plugin_can_be_left_out_since_0_151() {
        for old in ["kael/0.150.0 (Ubuntu 24.4.0; x86_64)", "kael/0.150.1", "kael", "kael (Ubuntu 24.4.0)", ""] {
            assert!(!one(version_of(old)), "{old}");
        }
        for new in ["kael/0.151.0 (Ubuntu 24.4.0; x86_64) unknown (kael; 1.0.0)", "kael/0.180.0", "kael/1.0.0-alpha.1 (x)"] {
            assert!(one(version_of(new)), "{new}");
        }
    }
}
