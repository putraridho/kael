//! What the person's mode means for the work a planner hands out. Kael writes the mode of a
//! conversation down whenever it is picked, and whoever runs or lands its workers reads it at the
//! moment it counts, so a change also reaches the ones that run already.

use std::path::{Path, PathBuf};

/// How far workers may go without the person.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Leave {
    /// Ask and plan mode: nothing of theirs reaches the person's files without a yes.
    Asks,
    /// Edit mode, or a planner that is not Kael's: tested work merges by itself, and a command is
    /// allowed by rule.
    #[default]
    Usual,
    /// Auto mode: their commands are not asked about either.
    All,
}

impl Leave {
    /// By the mode's name.
    pub fn of_mode(mode: &str) -> Self {
        match mode.trim() {
            "ask" | "plan" => Self::Asks,
            "auto" => Self::All,
            _ => Self::Usual,
        }
    }
}

/// A file name for a conversation's key that names it alone: letters, digits, `-` and `_`
/// kept, anything else spelled out, so no key reaches outside the folder.
pub(crate) fn conversation_file_name(conversation: &str) -> String {
    conversation.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c.to_string() } else { format!("%{:x}", c as u32) }).collect()
}

/// Where the mode of `conversation` is written down.
pub fn mode_file(state_dir: &Path, conversation: &str) -> PathBuf {
    state_dir.join("workers").join("tasks").join(format!("{}.mode", conversation_file_name(conversation)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mode_nobody_wrote_or_knows_gives_no_extra_leave() {
        let of = |m| Leave::of_mode(m);
        assert_eq!([of("ask"), of("plan"), of("edit"), of("auto\n"), of(""), of("AUTO!")], [Leave::Asks, Leave::Asks, Leave::Usual, Leave::All, Leave::Usual, Leave::Usual]);
        assert_eq!(mode_file(Path::new("/s"), "../x"), Path::new("/s/workers/tasks/%2e%2e%2fx.mode"));
    }
}
