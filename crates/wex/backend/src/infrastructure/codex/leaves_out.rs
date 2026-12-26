//! Whether a Codex can go without one plugin and have the others.

use std::collections::BTreeMap;
use std::path::Path;
use std::process::Command;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use crate::infrastructure::mcp_health_check::{run_command, Stop};
use crate::infrastructure::mcp_list::Provider;
use kael_approval::domain::visible_text::visible;
use kael_shared::infrastructure::env_file;

/// The first that can. An older one has to go without all of them.
/// FOUND with codex 0.151.0, 0.155.0, 0.159.3, 0.160.0, 0.167.0 and 0.180.0, and not with 0.150.0 and 0.150.1 (2026-12-26).
const FIRST: (u32, u32) = (0, 151);

/// How long Codex is waited for to say its version.
const TIMEOUT: Duration = Duration::from_secs(2);

/// The version that each program said last, until [`forget`]; `None` for one that gave no answer.
static SAID: Mutex<BTreeMap<String, Option<String>>> = Mutex::new(BTreeMap::new());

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
        SAID.lock().unwrap_or_else(PoisonError::into_inner).insert(program.into(), Some(version.into()));
    }
}

/// Ask for the versions again, since a program can have been replaced.
pub(in crate::infrastructure) fn forget() {
    SAID.lock().unwrap_or_else(PoisonError::into_inner).clear();
}

/// The line that a turn without plugins had last in each thread of Codex's.
static TOLD: Mutex<BTreeMap<String, String>> = Mutex::new(BTreeMap::new());

/// `line` where it is news in `thread`. A turn that has none lets the same one be news again.
pub(in crate::infrastructure) fn news(thread: &str, line: Option<String>) -> Option<String> {
    let mut told = TOLD.lock().unwrap_or_else(PoisonError::into_inner);
    let last = match &line {
        Some(line) => told.insert(thread.into(), line.clone()),
        None => told.remove(thread),
    };
    line.filter(|line| last.as_ref() != Some(line))
}

/// The plugins called `names` in a few words, as they may stand on the screen.
pub(in crate::infrastructure) fn in_a_few_words(names: &[String]) -> String {
    let names: Vec<String> = names.iter().map(|name| visible(name)).collect();
    match names.as_slice() {
        [first, _, _, ..] => format!("{first} and {} more", names.len() - 1),
        names => names.join(" and "),
    }
}

fn program() -> String {
    let (variable, command) = Provider::Codex.command();
    env_file::lookup(variable).unwrap_or_else(|| command.into())
}

/// [`version_now`], or what it said last.
pub(in crate::infrastructure) fn version_here(dir: &Path) -> Option<String> {
    let said = SAID.lock().unwrap_or_else(PoisonError::into_inner).get(&program()).cloned();
    said.unwrap_or_else(|| version_now(dir))
}

/// The version of the Codex that Kael runs, from `codex --version` in `dir`: `codex-cli 0.180.0`. One that
/// gave no answer isn't asked again, since the full screen waits for it.
pub(in crate::infrastructure) fn version_now(dir: &Path) -> Option<String> {
    let program = program();
    let said = || SAID.lock().unwrap_or_else(PoisonError::into_inner);
    if said().get(&program) == Some(&None) {
        return None;
    }
    let mut asked = Command::new(&program);
    asked.arg("--version").current_dir(dir);
    let answer = run_command(asked, None, TIMEOUT, &Stop::default(), |_| {}).unwrap_or_default();
    let version = answer.lines().find_map(|line| line.trim().strip_prefix("codex-cli ")).map(|version| version.trim().to_string());
    match &version {
        Some(version) => note(&program, version),
        None => {
            said().entry(program).or_insert(None);
        }
    }
    version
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

    #[test]
    fn a_line_is_news_once_in_each_thread_until_it_changes_or_goes() {
        let line = |thread: &str, line: Option<&str>| news(thread, line.map(str::to_string));
        let said = [("news-1", Some("a")), ("news-1", Some("a")), ("news-2", Some("a")), ("news-1", Some("b")), ("news-1", None), ("news-1", Some("b"))].map(|(thread, text)| line(thread, text).is_some());
        assert_eq!(said, [true, false, true, true, false, true]);
    }

    #[test]
    fn a_few_words_name_the_first() {
        let names = |names: &[&str]| in_a_few_words(&names.iter().map(ToString::to_string).collect::<Vec<_>>());
        assert_eq!([names(&["good"]), names(&["good", "kit"]), names(&["good", "kit", "x"])], ["good", "good and kit", "good and 2 more"]);
        assert!(!names(&["a\u{1b}[2J"]).contains('\u{1b}'));
    }
}
