//! Builds turns from a stream of user prompts, answers and tool calls, whichever tool wrote them.

use kael_backend::ProviderId;
use crate::domain::turn_record::TurnRecord;

/// Builds turns from a stream of user prompts, answers and tool calls.
pub(super) struct TurnBuilder {
    provider: ProviderId,
    done: Vec<TurnRecord>,
    open: Option<TurnRecord>,
    /// The open turn is a command of the app's own, which counts only once a model answers it.
    unsure: bool,
}

impl TurnBuilder {
    pub(super) fn new(provider: ProviderId) -> Self {
        Self { provider, done: Vec::new(), open: None, unsure: false }
    }

    pub(super) fn prompt(&mut self, text: &str) {
        self.close();
        self.open = Some(TurnRecord { prompt: text.trim().to_string(), provider: self.provider, model: String::new(), reply: String::new(), tools: Vec::new(), ok: true, shown: Default::default() });
    }

    /// A command typed in the app (`/review`, `/clear`): a turn only if something answers it.
    pub(super) fn command(&mut self, text: &str) {
        self.prompt(text);
        self.unsure = true;
    }

    /// One text of the answer; an answer has several when the model spoke between its steps.
    pub(super) fn answer(&mut self, text: &str, model: Option<&str>) {
        if let Some(t) = self.open.as_mut() {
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
        if let Some(t) = self.open.as_mut() {
            t.tools.push(summary);
        }
    }

    /// The person went back in the app: only the first `kept` turns still count.
    pub(super) fn back_to(&mut self, kept: usize) {
        self.close();
        self.done.truncate(kept);
    }

    /// The person took back the last `turns` turns in the app.
    pub(super) fn take_back(&mut self, turns: usize) {
        self.close();
        self.done.truncate(self.done.len().saturating_sub(turns));
    }

    fn close(&mut self) {
        let unsure = std::mem::take(&mut self.unsure);
        let Some(mut turn) = self.open.take() else { return };
        turn.ok = !(turn.reply.is_empty() && turn.tools.is_empty());
        if turn.ok || !unsure {
            self.done.push(turn);
        }
    }

    pub(super) fn finish(mut self) -> Vec<TurnRecord> {
        self.close();
        self.done
    }
}

/// A "user" message the person did not type: injected context and command wrappers.
pub(super) fn is_injected(text: &str) -> bool {
    let t = text.trim_start();
    t.is_empty() || t.starts_with("Caveat:") || t.starts_with("[Request interrupted") || opens_with_a_tag(t)
}

/// `<environment_context>`, `<command-name>`: the apps wrap what they add in tags of several
/// words. One that a person types as code (`<div>`, `<T>`) is a single word.
fn opens_with_a_tag(text: &str) -> bool {
    let Some(tag) = text.strip_prefix('<') else { return false };
    let name = tag.split(['>', ' ', '\n']).next().unwrap_or_default();
    name.contains(['-', '_']) && name.chars().all(|c| c.is_ascii_alphabetic() || matches!(c, '-' | '_'))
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
