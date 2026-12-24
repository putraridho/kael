//! Who stopped a turn, as Claude Code tells its mods (`session.stop`'s `source`).

/// Who sent the Stop that ended a turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StopSource {
    /// A person (Esc, Ctrl+C, an app), and any sender that does not say.
    User,
    /// Another session's Claude.
    Session,
    /// An app or service that says it acted by itself.
    System,
}

impl StopSource {
    /// Claude Code's word; anything else, or nothing, is a person, as Claude Code reads it.
    pub fn parse(word: Option<&str>) -> Self {
        match word {
            Some("session") => Self::Session,
            Some("system") => Self::System,
            _ => Self::User,
        }
    }

    /// The word written to the turn log.
    pub fn name(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::Session => "session",
            Self::System => "system",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sender_claude_code_names_is_kept_and_an_unnamed_one_is_a_person() {
        for s in [StopSource::User, StopSource::Session, StopSource::System] {
            assert_eq!(StopSource::parse(Some(s.name())), s);
        }
        assert_eq!(StopSource::parse(None), StopSource::User);
        assert_eq!(StopSource::parse(Some("robot")), StopSource::User);
    }
}
