//! What a rewind, a restore, a redo or a fork tells the screen: what would go back, what
//! did, and why it was refused.

use std::fmt;

use kael_changes::domain::undo_report::UndoError;

/// What rewinding to just before a logged turn would do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RewindPreview {
    /// How many logged turns leave the conversation.
    pub turns: usize,
    /// The files that go back, repository-relative, in the order the turns changed them.
    pub files: Vec<String>,
    /// When the turn rewound to was asked, in ms since 1970, when that is known.
    pub asked_ms: Option<u64>,
}

/// What a rewind did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RewindReport {
    /// How many logged turns left the conversation.
    pub turns: usize,
    /// The files put back.
    pub files: Vec<String>,
    /// A restore can bring the turns and their files back (until the next turn).
    pub restorable: bool,
}

/// Why a rewind, a restore, a redo or a fork was not done. Nothing changed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RewindRefused {
    /// The conversation has no such turn.
    NoSuchTurn,
    /// What the turns did to the files is not known: they ran before this session was
    /// opened here.
    Unknown,
    /// There is nothing to restore or redo.
    Nothing,
    /// The files could not be put back.
    Files(UndoError),
    /// The session could not be saved.
    Save(String),
}

impl fmt::Display for RewindRefused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoSuchTurn => f.write_str("There is no such turn."),
            Self::Unknown => f.write_str("Those turns ran before this session was opened here, so what they did to your files is not known. Fork starts a new session from there instead."),
            Self::Nothing => f.write_str("There is nothing to bring back."),
            Self::Files(e) => write!(f, "Nothing changed: {e}."),
            Self::Save(e) => write!(f, "The session could not be saved: {e}."),
        }
    }
}
