//! Builds turns from a stream of user prompts, answers and tool calls, whichever tool wrote them.

use kael_backend::ProviderId;
use crate::domain::turn_record::TurnRecord;

/// Builds turns from a stream of user prompts, answers and tool calls.
pub(super) struct TurnBuilder {
    provider: ProviderId,
    /// Each turn with its number, as the app counts what was typed.
    done: Vec<(usize, TurnRecord)>,
    open: Option<(usize, TurnRecord)>,
    /// The open turn is a command of the app's own, which counts only once a model answers it.
    unsure: bool,
}

impl TurnBuilder {
    pub(super) fn new(provider: ProviderId) -> Self {
        Self { provider, done: Vec::new(), open: None, unsure: false }
    }

    pub(super) fn prompt(&mut self, text: &str) {
        self.close();
        let next = self.done.last().map_or(0, |(number, _)| number + 1);
        self.prompt_numbered(next, text);
    }

    /// [`TurnBuilder::prompt`], where the app says itself which one it is.
    pub(super) fn prompt_numbered(&mut self, number: usize, text: &str) {
        self.close();
        let turn = TurnRecord { prompt: text.trim().to_string(), provider: self.provider, model: String::new(), reply: String::new(), tools: Vec::new(), ok: true, shown: Default::default() };
        self.open = Some((number, turn));
    }

    /// A command typed in the app (`/review`, `/clear`): a turn only if something answers it.
    pub(super) fn command(&mut self, text: &str) {
        self.prompt(text);
        self.unsure = true;
    }

    /// One text of the answer; an answer has several when the model spoke between its steps.
    pub(super) fn answer(&mut self, text: &str, model: Option<&str>) {
        if let Some((_, t)) = self.open.as_mut() {
            if !text.trim().is_empty() {
                if !t.reply.is_empty() {
                    t.reply.push_str("\n\n");
                }
                t.reply.push_str(text.trim());
            }
            if let Some(m) = model.filter(|m| !m.is_empty()) {
                t.model = m.to_string();
            }
        }
    }

    pub(super) fn tool(&mut self, summary: String) {
        if let Some((_, t)) = self.open.as_mut() {
            t.tools.push(summary);
        }
    }

    /// The person went back in the app to before turn `number`: it and those after it don't count.
    pub(super) fn back_to(&mut self, number: usize) {
        self.close();
        self.done.retain(|(n, _)| *n < number);
    }

    /// The person took back the last `turns` turns in the app.
    pub(super) fn take_back(&mut self, turns: usize) {
        self.close();
        self.done.truncate(self.done.len().saturating_sub(turns));
    }

    fn close(&mut self) {
        let unsure = std::mem::take(&mut self.unsure);
        let Some((number, mut turn)) = self.open.take() else { return };
        turn.ok = !(turn.reply.is_empty() && turn.tools.is_empty());
        if turn.ok || !unsure {
            self.done.push((number, turn));
        }
    }

    pub(super) fn finish(mut self) -> Vec<TurnRecord> {
        self.close();
        self.done.into_iter().map(|(_, turn)| turn).collect()
    }
}

/// How the apps begin what they add to a conversation as a message of the person: what they tell
/// the model, and what a command or a shell line of the person did.
const ADDED: &[&str] = &[
    "Caveat: The messages below",
    "[Request interrupted",
    "<bash-input>",
    "<bash-stderr>",
    "<bash-stdout>",
    "<command-",
    "<environment_context>",
    "<git_status>",
    "<local-command-",
    "<permissions",
    "<session-start-hook>",
    "<subagent_notification>",
    "<system-reminder>",
    "<task-notification>",
    "<turn_aborted>",
    "<user-prompt-submit-hook>",
    "<user_info>",
    "<user_instructions>",
    "<user_shell_command>",
];

/// A "user" message the person did not type: injected context and command wrappers.
pub(super) fn is_injected(text: &str) -> bool {
    let text = text.trim_start();
    text.is_empty() || ADDED.iter().any(|start| text.starts_with(start))
}

/// What stands between `<tag>` and `</tag>`.
pub(super) fn inside<'a>(text: &'a str, tag: &str) -> Option<&'a str> {
    let from = text.split_once(&format!("<{tag}>"))?.1;
    Some(from.split_once(&format!("</{tag}>")).map_or(from, |(inner, _)| inner).trim())
}

pub(super) fn tool_summary(name: &str, arg: Option<&str>) -> String {
    match arg.map(str::trim).filter(|a| !a.is_empty()) {
        Some(a) => format!("{name} {}", a.lines().next().unwrap_or_default()),
        None => name.to_string(),
    }
}
