//! A side question: asked of the Light model through the user's own `claude` CLI, beside the
//! main chat and never in it. The CLI runs in the session's folder with read-only tools (read,
//! search, list), no settings sources, no MCP servers, nothing saved and a time limit, so it can
//! look at the code but not change it or anything else.

use std::path::Path;
use std::time::Duration;

use serde::Deserialize;

use crate::oneshot::{self, Failure};

/// The model side questions are asked of (the Light one).
pub const ASIDE_MODEL: &str = "claude-haiku-5-5";
/// The model's name as the side chat shows it.
pub const ASIDE_MODEL_NAME: &str = "Haiku 5.5";
/// The tools it may use: reading and searching only.
const TOOLS: &str = "Read,Grep,Glob,LS";
/// The tools it is refused by name as well, so no setting or default can hand it one that
/// changes files or runs commands.
const REFUSED: &str = "Edit,Write,MultiEdit,NotebookEdit,Bash";
/// The call is abandoned after this long.
const LIMIT: Duration = Duration::from_mins(2);

const SYSTEM: &str = "You answer a quick side question about a coding chat that is still going on. \
The user's main chat is quoted below the question. Answer briefly and directly, in the language the \
user wrote in. You may read and search files in the working folder to check facts, but you cannot \
change anything, and nothing you say goes into the main chat.";

/// What the side question cost, as the CLI reported it.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Usage {
    /// Tokens read fresh, written to the cache, and written out.
    pub new: u64,
    /// Tokens read from the cache.
    pub cached: u64,
}

/// A side answer.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Aside {
    /// The answer.
    pub text: String,
    /// Its cost, when the CLI said.
    pub usage: Usage,
}

/// The CLI's arguments: the Light model, a JSON result, read-only tools, plan mode (which
/// changes nothing) and the side chat's own instructions.
const ARGS: [&str; 14] = [
    "--model", ASIDE_MODEL, "--output-format", "json", "--tools", TOOLS, "--allowedTools", TOOLS, "--disallowedTools", REFUSED,
    "--permission-mode", "plan", "--system-prompt", SYSTEM,
];

/// What the model is asked: the question, then the main chat.
pub fn aside_request(snapshot: &str, question: &str) -> String {
    format!("Side question:\n{}\n\nThe main chat so far:\n\"\"\"\n{}\n\"\"\"\n", question.trim(), snapshot.trim())
}

/// Reads the CLI's JSON result: the answer and its usage. `Err` with the CLI's own words when
/// it reported an error, or a plain reason when the output is not a result.
pub fn read_result(stdout: &str) -> Result<Aside, String> {
    let wire: WireResult = serde_json::from_str(stdout.trim()).map_err(|_| String::from("The answer could not be read."))?;
    let text = wire.result.trim().to_owned();
    if wire.is_error {
        return Err(if text.is_empty() { String::from("Claude reported an error.") } else { text });
    }
    if text.is_empty() {
        return Err(String::from("The answer was empty."));
    }
    let used = wire.usage;
    let new = used.input.saturating_add(used.cache_creation).saturating_add(used.output);
    Ok(Aside { text, usage: Usage { new, cached: used.cache_read } })
}

/// The CLI's `--output-format json` result, as far as the side chat reads it.
#[derive(Default, Deserialize)]
#[serde(default)]
struct WireResult {
    result: String,
    is_error: bool,
    usage: WireUsage,
}

/// The result's token counts.
#[derive(Default, Deserialize)]
#[serde(default)]
struct WireUsage {
    #[serde(rename = "input_tokens")]
    input: u64,
    #[serde(rename = "cache_creation_input_tokens")]
    cache_creation: u64,
    #[serde(rename = "cache_read_input_tokens")]
    cache_read: u64,
    #[serde(rename = "output_tokens")]
    output: u64,
}

/// The `claude` binary side questions run: `CLAUDE_BIN` when set (as the engine does), else `claude` on PATH.
pub fn claude_bin() -> String {
    std::env::var("CLAUDE_BIN")
        .ok()
        .filter(|b| !b.trim().is_empty())
        .unwrap_or_else(|| String::from("claude"))
}

/// Asks `question` about `snapshot` in `folder`. `Err` says why there is no answer, in words.
pub async fn ask_aside(bin: &str, folder: &Path, snapshot: &str, question: &str) -> Result<Aside, String> {
    match oneshot::ask(bin, folder, &ARGS, &aside_request(snapshot, question), LIMIT).await {
        Ok(stdout) => read_result(&stdout),
        Err(Failure::NotStarted) => Err(String::from("The claude command isn't installed or can't be started.")),
        Err(Failure::TimedOut) => Err(String::from("Claude took longer than two minutes.")),
        Err(Failure::Exited(line)) if line.is_empty() => Err(String::from("Claude stopped with an error.")),
        Err(Failure::Exited(line)) => Err(line),
    }
}

#[cfg(test)]
#[allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects,
    clippy::as_conversions,
    clippy::disallowed_types,
    clippy::disallowed_macros
)]
mod tests {
    use super::*;

    #[test]
    fn a_result_gives_the_answer_and_its_cost() {
        let out = r#"{"type":"result","is_error":false,"result":" A boolean. ","usage":{"input_tokens":200,"cache_creation_input_tokens":10,"cache_read_input_tokens":14200,"output_tokens":102}}"#;
        assert_eq!(read_result(out), Ok(Aside { text: "A boolean.".into(), usage: Usage { new: 312, cached: 14_200 } }));
    }

    #[test]
    fn an_error_or_garbage_says_why() {
        assert_eq!(read_result(r#"{"is_error":true,"result":"Credit balance is too low"}"#), Err("Credit balance is too low".into()));
        assert_eq!(read_result("not json"), Err("The answer could not be read.".into()));
        assert_eq!(read_result(r#"{"result":""}"#), Err("The answer was empty.".into()));
    }

    #[test]
    fn a_side_question_can_read_but_never_change_anything() {
        let value = |flag: &str| ARGS.iter().position(|a| *a == flag).map(|i| ARGS[i + 1]);
        assert_eq!(value("--tools"), Some("Read,Grep,Glob,LS"));
        assert_eq!(value("--permission-mode"), Some("plan"));
        let refused = value("--disallowedTools").unwrap();
        for tool in ["Edit", "Write", "Bash"] {
            assert!(refused.split(',').any(|t| t == tool), "{tool}");
        }
    }

    #[test]
    fn the_request_puts_the_question_first() {
        let req = aside_request("You: fix it\n", " why? ");
        assert!(req.starts_with("Side question:\nwhy?\n"));
        assert!(req.contains("You: fix it"));
    }

    #[test]
    fn a_missing_cli_says_so() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let got = rt.block_on(ask_aside("/nonexistent/claude-for-test", &std::env::temp_dir(), "", "why?"));
        assert_eq!(got, Err("The claude command isn't installed or can't be started.".into()));
    }
}
