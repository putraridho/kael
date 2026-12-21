//! The same session open in another program at once: jev-code in a terminal, or another
//! Turnout. Both save into one session; only one of them runs a turn at a time.

/// Another program that holds the session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// jev-code in a terminal.
    Terminal,
    /// Another Turnout window.
    Turnout,
}

impl Place {
    /// The place in a sentence: "in the terminal".
    pub fn phrase(self) -> &'static str {
        match self {
            Place::Terminal => "in the terminal",
            Place::Turnout => "in another Turnout window",
        }
    }

    /// The place in a short label: "in terminal", as in "Also open in terminal".
    pub fn short(self) -> &'static str {
        match self {
            Place::Terminal => "in terminal",
            Place::Turnout => "in another window",
        }
    }
}

/// A turn running in the session in another program.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunningThere {
    /// Where it runs.
    pub place: Place,
    /// The first line of what was sent there.
    pub prompt: String,
    /// The step it is on, e.g. `Edit src/parser.rs`; empty before the first.
    pub doing: String,
    /// When it was sent, in ms since the epoch.
    pub started_ms: u64,
    /// The provider running it, as people write it ("Codex"); empty until it is routed.
    pub by: String,
}

impl RunningThere {
    /// Who runs it, as the subject of a sentence: the provider ("Codex") once the turn is
    /// routed, else the place ("The terminal").
    pub fn who(&self) -> String {
        if !self.by.is_empty() {
            return self.by.clone();
        }
        match self.place {
            Place::Terminal => "The terminal".into(),
            Place::Turnout => "Another Turnout window".into(),
        }
    }

    /// What it is doing, as a verb and its object: ("changing", "src/parser.rs"). The object
    /// is empty when the step has none, and the verb is "thinking" before the first step.
    pub fn activity(&self) -> (&'static str, &str) {
        let doing = self.doing.trim();
        if doing.is_empty() {
            return ("thinking", "");
        }
        let (tool, rest) = doing.split_once(' ').unwrap_or((doing, ""));
        let verb = match tool {
            "Edit" | "Write" | "MultiEdit" | "NotebookEdit" | "apply_patch" => "changing",
            "Read" | "View" => "reading",
            "Bash" | "Shell" | "Run" | "run_command" | "exec" => "running",
            "Grep" | "Glob" | "Search" | "LS" | "List" => "looking through",
            "WebFetch" | "WebSearch" | "Fetch" => "reading the web for",
            _ => return ("working on", doing),
        };
        (verb, rest.trim())
    }
}

/// Where else the session is open, and what runs there.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Elsewhere {
    /// The other program holding the session, when one does.
    pub open_in: Option<Place>,
    /// The turn running there.
    pub turn: Option<RunningThere>,
}

impl Elsewhere {
    /// Where the session also is: the running turn's place, else the holder's.
    pub fn place(&self) -> Option<Place> {
        self.turn.as_ref().map(|t| t.place).or(self.open_in)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn there(doing: &str) -> RunningThere {
        RunningThere {
            place: Place::Terminal,
            prompt: String::new(),
            doing: doing.into(),
            started_ms: 0,
            by: String::new(),
        }
    }

    #[test]
    fn a_step_reads_as_what_the_terminal_is_doing() {
        assert_eq!(
            there("Edit src/parser.rs").activity(),
            ("changing", "src/parser.rs")
        );
        assert_eq!(
            there("Bash cargo test -p parser").activity(),
            ("running", "cargo test -p parser")
        );
        assert_eq!(there("").activity(), ("thinking", ""));
        assert_eq!(
            there("Frobnicate x").activity(),
            ("working on", "Frobnicate x")
        );
        assert_eq!(there("x").who(), "The terminal");
        let routed = RunningThere {
            by: "Codex".into(),
            ..there("x")
        };
        assert_eq!(routed.who(), "Codex");
    }

    #[test]
    fn the_running_turn_names_the_place_first() {
        let e = Elsewhere {
            open_in: Some(Place::Turnout),
            turn: Some(there("x")),
        };
        assert_eq!(e.place(), Some(Place::Terminal));
        assert_eq!(Elsewhere::default().place(), None);
    }
}
