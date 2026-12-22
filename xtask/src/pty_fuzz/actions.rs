//! Fuzz action space and generator for chaotic TUI interaction sequences.

use super::rng::Rng;
use std::fmt;

/// Single terminal keystroke or control sequence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum KeySeq {
    Enter,
    Esc,
    Tab,
    ShiftTab,
    Backspace,
    CtrlL,
    CtrlU,
    CtrlW,
    Up,
    Down,
    Left,
    Right,
}

impl KeySeq {
    pub(crate) const ALL: [KeySeq; 12] = [
        KeySeq::Enter,
        KeySeq::Esc,
        KeySeq::Tab,
        KeySeq::ShiftTab,
        KeySeq::Backspace,
        KeySeq::CtrlL,
        KeySeq::CtrlU,
        KeySeq::CtrlW,
        KeySeq::Up,
        KeySeq::Down,
        KeySeq::Left,
        KeySeq::Right,
    ];

    /// Raw bytes sent to the pseudo-terminal.
    pub(crate) fn bytes(self) -> &'static str {
        match self {
            KeySeq::Enter => "\r",
            KeySeq::Esc => "\x1b",
            KeySeq::Tab => "\t",
            KeySeq::ShiftTab => "\x1b[Z",
            KeySeq::Backspace => "\x7f",
            KeySeq::CtrlL => "\x0c",
            KeySeq::CtrlU => "\x15",
            KeySeq::CtrlW => "\x17",
            KeySeq::Up => "\x1b[A",
            KeySeq::Down => "\x1b[B",
            KeySeq::Left => "\x1b[C",
            KeySeq::Right => "\x1b[D",
        }
    }

    /// Short human-readable label for failure logs.
    pub(crate) fn label(self) -> &'static str {
        match self {
            KeySeq::Enter => "Enter",
            KeySeq::Esc => "Esc",
            KeySeq::Tab => "Tab",
            KeySeq::ShiftTab => "ShiftTab",
            KeySeq::Backspace => "Backspace",
            KeySeq::CtrlL => "Ctrl-L",
            KeySeq::CtrlU => "Ctrl-U",
            KeySeq::CtrlW => "Ctrl-W",
            KeySeq::Up => "Up",
            KeySeq::Down => "Down",
            KeySeq::Left => "Left",
            KeySeq::Right => "Right",
        }
    }
}

/// One fuzzer step against the live TUI.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Action {
    TypeText(String),
    Key(KeySeq),
    Burst(Vec<KeySeq>),
    SlashCommand(&'static str),
    SubmitPrompt(&'static str),
    Resize(u16),
    Settle(u64),
}

impl fmt::Display for Action {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Action::TypeText(s) => write!(f, "type({s:?})"),
            Action::Key(k) => write!(f, "key({})", k.label()),
            Action::Burst(ks) => {
                let labels: Vec<&str> = ks.iter().map(|k| k.label()).collect();
                write!(f, "burst([{}])", labels.join(", "))
            }
            Action::SlashCommand(cmd) => write!(f, "cmd({cmd})"),
            Action::SubmitPrompt(p) => write!(f, "prompt({p:?})"),
            Action::Resize(cols) => write!(f, "resize({cols})"),
            Action::Settle(ms) => write!(f, "settle({ms}ms)"),
        }
    }
}

const SLASH_COMMANDS: &[&str] = &[
    "/help",
    "/status",
    "/model",
    "/providers",
    "/cost",
    "/cache",
    "/context",
    "/history",
    "/agents",
    "/workflows",
    "/failover",
    "/config",
    "/tips",
    "/keys",
    "/whatsnew",
    "/mode",
    "/thinking",
    "/why",
    "/new",
    "/clear",
    "/compact",
    "/audit",
    "/health",
    "/scoreboard",
    "/sessions",
    "/agentview",
    "/orchestration",
    "/failover",
    "/privacy",
    "/hooks",
    "/permissions",
    "/profile",
    "/project",
    "/team",
];

const TEXT_FRAGMENTS: &[&str] = &[
    "hello",
    "/",
    "/he",
    "/mo",
    "/ag",
    "@",
    "@src",
    "fix the bug",
    "unicode café 日本語 🚀",
    "   spaces   ",
    "a_very_long_identifier_that_wraps_across_narrow_terminals_easily",
    "?",
];

const PROMPTS: &[&str] = &[
    "say hi",
    "summarize status",
    "what is 2 + 2?",
    "check the repo",
];

/// Generate one random fuzz action within the configured terminal width bounds.
pub(crate) fn next_action(rng: &mut Rng, cols_min: u16, cols_max: u16) -> Action {
    match rng.gen_below(100) {
        0..=24 => Action::Key(rng.choose_copy(&KeySeq::ALL)),
        25..=44 => Action::TypeText((*rng.choose(TEXT_FRAGMENTS)).to_string()),
        45..=64 => Action::SlashCommand(rng.choose_copy(SLASH_COMMANDS)),
        65..=76 => {
            let len = 2 + rng.gen_below(5);
            let burst = (0..len).map(|_| rng.choose_copy(&KeySeq::ALL)).collect();
            Action::Burst(burst)
        }
        77..=86 => Action::Resize(rng.gen_u16_range(cols_min, cols_max)),
        87..=92 => Action::SubmitPrompt(rng.choose_copy(PROMPTS)),
        _ => Action::Settle(50 + (rng.gen_below(5) as u64) * 50),
    }
}

/// Generate a deterministic sequence of `steps` fuzz actions.
pub(crate) fn generate_sequence(rng: &mut Rng, steps: usize, cols_min: u16, cols_max: u16) -> Vec<Action> {
    (0..steps).map(|_| next_action(rng, cols_min, cols_max)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sequence_is_reproducible_from_seed() {
        let a = generate_sequence(&mut Rng::new(999), 50, 40, 140);
        let b = generate_sequence(&mut Rng::new(999), 50, 40, 140);
        assert_eq!(a, b);
        assert_eq!(a.len(), 50);
    }

    #[test]
    fn slash_commands_never_include_quit_or_external_editor() {
        for cmd in SLASH_COMMANDS {
            assert!(!matches!(*cmd, "/quit" | "/edit" | "/memory" | "/uninstall" | "/update"));
        }
    }
}
