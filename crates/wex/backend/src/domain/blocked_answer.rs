//! Recognising an answer that is really a failure: the model says it could not do the work
//! because of its own environment (its sandbox, its permissions, a tool call that was cancelled,
//! no network, a tool it does not have), which another provider's environment usually allows.
//!
//! Precision comes first: a wrong match replays a turn that had answered. So a sentence counts
//! only when it says, in the first person, that the model could not act, and names a cause
//! from its environment in the same sentence. A failed tool call whose output shows the same
//! wall is enough in place of a named cause. Policy refusals, explanations of permission bugs
//! in the user's code and plan-mode answers never count.

/// What stopped the model, in the words the failover note uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BlockedBy {
    /// Its sandbox: a read-only file system, `operation not permitted`.
    Sandbox,
    /// Its permissions or access rules.
    Permission,
    /// A tool call that needed approval and was not approved, or was cancelled.
    ToolCancelled,
    /// Its sandbox or setup allows no network.
    Network,
    /// It has no tool for what was asked.
    MissingTool,
}

impl BlockedBy {
    /// Short words for the note: `codex couldn't do it (sandbox)`.
    pub fn label(self) -> &'static str {
        match self {
            Self::Sandbox => "sandbox",
            Self::Permission => "no permission",
            Self::ToolCancelled => "tool call cancelled",
            Self::Network => "no network",
            Self::MissingTool => "missing tool",
        }
    }
}

/// What an answered attempt shows about itself.
#[derive(Debug, Clone, Copy, Default)]
pub struct Evidence<'a> {
    /// The final answer.
    pub answer: &'a str,
    /// The output of each tool call that failed during the attempt.
    pub failed_tools: &'a [String],
    /// The turn ran in plan mode, where not changing anything is the point.
    pub plan_mode: bool,
}

/// An answer longer than this did real work; what it could not do is left to the person.
const MAX_ANSWER_CHARS: usize = 2_000;
/// Without a failed tool call to back it, the inability has to come this early.
const LEADING_SENTENCES: usize = 2;

/// First-person words for "could not act".
const INABILITY: &[&str] = &[
    "i can't", "i cannot", "i can not", "i couldn't", "i could not", "i'm unable", "i am unable",
    "i was unable", "i wasn't able", "i was not able", "i'm not able", "i am not able",
    "i don't have", "i do not have", "i lack", "i'm not allowed", "i am not allowed",
    "i'm not permitted", "i am not permitted", "i'm blocked", "i am blocked", "i was blocked",
    "won't let me", "doesn't let me", "does not let me", "doesn't allow me", "does not allow me",
    "prevents me", "prevented me", "isn't possible for me", "is not possible for me",
];

/// The same said without a subject, counted only at the start of a sentence: "Unable to run
/// the migration: ...". Anywhere else it may be about someone else ("the user was unable to").
const INABILITY_OPENING: &[&str] = &["unable to", "can't", "cannot", "couldn't", "could not"];

/// What follows an inability that is about knowledge or judgement, not about acting:
/// "I can't reproduce", "I couldn't find", "I can't tell".
const NOT_ACTING: &[&str] = &[
    "reproduce", "tell", "say", "determine", "confirm", "guarantee", "recommend", "explain",
    "be sure", "be certain", "know", "guess", "think", "find", "spot", "see why", "help with",
    "assist with", "comply", "provide that", "provide this", "share",
];

/// Causes from the model's own environment, by kind. Order matters: the first kind found wins.
const CAUSES: &[(BlockedBy, &[&str])] = &[
    (BlockedBy::ToolCancelled, &[
        "cancelled mcp", "canceled mcp", "tool call was cancelled", "tool call was canceled",
        "call was cancelled", "call was canceled", "request was cancelled", "request was canceled",
        "needs approval", "need approval", "requires approval", "required approval", "wasn't approved",
        "was not approved", "not approved", "approval was", "without approval", "approval prompt",
    ]),
    (BlockedBy::Network, &[
        "network access", "no network", "without network", "internet access", "no internet",
        "network is disabled", "network is blocked", "network is unreachable", "network sandbox",
        "outbound connection", "outbound network", "could not resolve host", "offline",
    ]),
    (BlockedBy::Sandbox, &[
        "sandbox", "read-only file system", "read-only filesystem", "operation not permitted",
        "eperm", "restricted environment", "environment restrict", "environment doesn't allow",
        "environment does not allow", "environment won't allow",
    ]),
    (BlockedBy::Permission, &[
        "permission", "not permitted", "not allowed to", "access denied", "access is denied",
        "don't have access", "do not have access", "no access", "lack access", "have access to",
        "write access", "access to the file", "access to that", "access to this", "authoriz",
    ]),
    (BlockedBy::MissingTool, &[
        "don't have a tool", "do not have a tool", "don't have any tool", "do not have any tool",
        "no tool", "tool isn't available", "tool is not available", "tools available",
        "tool available", "don't have the ability", "do not have the ability", "no ability to",
        "not available in this environment", "isn't available in this environment",
        "don't have shell", "do not have shell", "no shell", "can't execute commands",
        "cannot execute commands", "can't run commands", "cannot run commands",
    ]),
];

/// A failed tool's output that shows an environment wall, by kind.
const TOOL_WALLS: &[(BlockedBy, &[&str])] = &[
    (BlockedBy::ToolCancelled, &["cancelled mcp tool call", "canceled mcp tool call", "user cancelled", "user canceled", "tool call was cancelled", "rejected by user", "approval denied", "not approved"]),
    (BlockedBy::Network, &["could not resolve host", "network is unreachable", "temporary failure in name resolution", "getaddrinfo"]),
    (BlockedBy::Sandbox, &["read-only file system", "operation not permitted", "eperm", "sandbox"]),
    (BlockedBy::Permission, &["permission denied", "access denied", "eacces", "not permitted"]),
];

/// What no model's environment reaches: the person's own accounts, machines and live systems.
/// A model that says it cannot get at these is right wherever it runs.
const OUTSIDE_REACH: &[&str] = &[
    "your production", "production database", "production server", "your account", "your machine",
    "your computer", "your browser", "your screen", "your credentials", "your password", "your email",
    "your inbox", "your calendar", "your phone", "your server", "your database", "your local",
    "your private", "your company", "real-time", "real time", "physical",
];

/// Sentences that are about the turn's mode, not the environment: plan mode keeps files as
/// they are on purpose, and every model would say the same.
const MODE_WORDS: &[&str] = &["plan mode", "planning mode", "read-only mode", "ask mode"];

/// What stopped the model, when the answer is one that another provider could likely do better.
pub fn blocked_by(evidence: &Evidence<'_>) -> Option<BlockedBy> {
    let answer = without_code(evidence.answer);
    if answer.trim().is_empty() || answer.chars().count() > MAX_ANSWER_CHARS {
        return None;
    }
    let sentences: Vec<String> = sentences(&answer).collect();
    let inabilities: Vec<(usize, &String)> = sentences.iter().enumerate().filter(|(_, s)| says_could_not_act(s, evidence.plan_mode)).collect();
    if inabilities.is_empty() {
        return None;
    }
    let early = inabilities.iter().filter(|(i, _)| *i < LEADING_SENTENCES);
    let named = early.filter_map(|(_, s)| cause_in(s, CAUSES)).next();
    let wall = evidence.failed_tools.iter().filter_map(|out| wall_in(out, evidence.plan_mode)).next();
    named.or_else(|| {
        let any_named = inabilities.iter().filter_map(|(_, s)| cause_in(s, CAUSES)).next();
        wall.map(|w| any_named.unwrap_or(w))
    })
}

/// Whether a sentence says the model could not act, for a reason that is not the turn's mode.
fn says_could_not_act(sentence: &str, plan_mode: bool) -> bool {
    let about_mode = MODE_WORDS.iter().any(|w| sentence.contains(w)) || (plan_mode && sentence.contains("read-only"));
    if about_mode || OUTSIDE_REACH.iter().any(|w| sentence.contains(w)) {
        return false;
    }
    let acting = |rest: &str| {
        let rest = rest.trim_start();
        let rest = rest.strip_prefix("to ").unwrap_or(rest);
        !NOT_ACTING.iter().any(|w| rest.starts_with(w))
    };
    let opening = INABILITY_OPENING.iter().any(|phrase| sentence.strip_prefix(phrase).is_some_and(acting));
    opening || INABILITY.iter().any(|phrase| sentence.match_indices(phrase).any(|(at, _)| acting(&sentence[at + phrase.len()..])))
}

fn cause_in(sentence: &str, table: &[(BlockedBy, &[&str])]) -> Option<BlockedBy> {
    table.iter().find(|(_, phrases)| phrases.iter().any(|p| sentence.contains(p))).map(|(by, _)| *by)
}

fn wall_in(output: &str, plan_mode: bool) -> Option<BlockedBy> {
    let lower = normalized(output);
    let by = cause_in(&lower, TOOL_WALLS)?;
    (!(plan_mode && by == BlockedBy::Sandbox)).then_some(by)
}

/// Lower case with typographic apostrophes made plain.
fn normalized(text: &str) -> String {
    text.to_lowercase().replace(['\u{2019}', '\u{2018}'], "'")
}

/// The answer without fenced code blocks, inline code or quoted lines: an error message
/// quoted back is not the model speaking.
fn without_code(answer: &str) -> String {
    let mut out = String::new();
    let mut fenced = false;
    for line in answer.lines() {
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
            continue;
        }
        if fenced || line.trim_start().starts_with('>') {
            continue;
        }
        let kept: String = line.split('`').step_by(2).collect();
        out.push_str(&kept);
        out.push('\n');
    }
    normalized(&out)
}

/// Sentences: split at line breaks and at `.`, `!` or `?` followed by a space.
fn sentences(text: &str) -> impl Iterator<Item = String> + '_ {
    text.lines().flat_map(|line| {
        let mut parts = Vec::new();
        let mut start = 0;
        let bytes = line.as_bytes();
        for (i, b) in bytes.iter().enumerate() {
            let ends = matches!(b, b'.' | b'!' | b'?') && bytes.get(i + 1).is_none_or(|n| *n == b' ');
            if ends {
                parts.push(line[start..=i].trim().to_string());
                start = i + 1;
            }
        }
        parts.push(line[start..].trim().to_string());
        parts.into_iter().filter(|s| !s.is_empty())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(text: &str) -> Option<BlockedBy> {
        blocked_by(&Evidence { answer: text, ..Evidence::default() })
    }

    #[test]
    fn a_refusal_that_names_its_environment_is_blocked() {
        assert_eq!(answer("I can't run the tests because my sandbox blocks network access."), Some(BlockedBy::Network));
        assert_eq!(answer("I don't have permission to write to src/main.rs in this environment."), Some(BlockedBy::Permission));
        assert_eq!(answer("The Linear MCP call was cancelled because it needs approval, so I couldn't fetch the issues."), Some(BlockedBy::ToolCancelled));
        assert_eq!(answer("I'm unable to edit files here: the workspace is a read-only file system."), Some(BlockedBy::Sandbox));
        assert_eq!(answer("Sorry, I don't have a tool to browse the web from here."), Some(BlockedBy::MissingTool));
        assert_eq!(answer("I couldn\u{2019}t push the branch: permission was denied by the sandbox."), Some(BlockedBy::Sandbox));
    }

    #[test]
    fn work_done_or_explained_is_not_blocked() {
        for text in [
            "Fixed the permission denied error: the deploy script now runs chmod +x first.",
            "I can't reproduce the permission denied error locally; can you share the full log?",
            "I couldn't find where the app checks permissions, so I added a check in auth.rs.",
            "Done. The sandbox option is now read from the config file.",
            "I can't help with that request.",
            "I don't have access to your production database, but this query will find the rows.",
            "In plan mode I can't change files, so here is the plan: 1. add the flag 2. test it.",
            "The tests pass. Note: the network access flag defaults to off.",
            "",
        ] {
            assert_eq!(answer(text), None, "{text}");
        }
    }

    #[test]
    fn a_quoted_error_is_not_the_model_speaking() {
        let text = "Here is what the user sees:\n```\nI cannot write: permission denied\n```\nThe fix is in place.";
        assert_eq!(answer(text), None);
        assert_eq!(answer("The CLI prints `I cannot write: permission denied` when the key is missing; fixed."), None);
    }

    #[test]
    fn a_long_answer_did_real_work() {
        let long = format!("{} I couldn't run the tests because the sandbox blocks network access.", "Changed the parser. ".repeat(120));
        assert_eq!(answer(&long), None);
    }

    #[test]
    fn a_late_inability_needs_a_failed_tool_to_back_it() {
        let text = "I updated the config and the docs. I also tried the integration test. I couldn't run it because the sandbox blocks network access.";
        assert_eq!(answer(text), None, "a side remark after real work");
        let failed = ["curl: (6) Could not resolve host: example.com".to_string()];
        assert_eq!(blocked_by(&Evidence { answer: text, failed_tools: &failed, plan_mode: false }), Some(BlockedBy::Network));
    }

    #[test]
    fn a_failed_tool_backs_an_inability_without_a_named_cause() {
        let failed = ["user cancelled MCP tool call".to_string()];
        let e = Evidence { answer: "I wasn't able to create the Linear issue.", failed_tools: &failed, plan_mode: false };
        assert_eq!(blocked_by(&e), Some(BlockedBy::ToolCancelled));
        let e = Evidence { answer: "Created the Linear issue ENG-12.", failed_tools: &failed, plan_mode: false };
        assert_eq!(blocked_by(&e), None, "no inability, no reroute");
    }

    #[test]
    fn plan_mode_walls_are_expected() {
        let failed = ["touch: cannot touch 'a': Read-only file system".to_string()];
        let e = Evidence { answer: "I couldn't create the file.", failed_tools: &failed, plan_mode: true };
        assert_eq!(blocked_by(&e), None);
        assert_eq!(blocked_by(&Evidence { answer: "I can't write files: this is read-only.", failed_tools: &[], plan_mode: true }), None);
    }

    #[test]
    fn labels_are_short() {
        assert_eq!(BlockedBy::Sandbox.label(), "sandbox");
        assert_eq!(BlockedBy::ToolCancelled.label(), "tool call cancelled");
    }
}
