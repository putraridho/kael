//! Words for a session: its folder's name and path, and what it is doing or waits for. The panel
//! that lists the sessions is in [`crate::panel`].

use turnout_core::domain::transcript::StepState;

use crate::window::Workspace;

/// The last part of a folder path.
pub fn folder_name(folder: &str) -> &str {
    folder
        .trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(folder)
}

/// A path with the home folder shown as `~`.
pub fn tilde(path: &str) -> String {
    match std::env::var("HOME") {
        Ok(home) if !home.is_empty() && path.starts_with(&home) => {
            format!("~{}", &path[home.len()..])
        }
        _ => path.to_owned(),
    }
}

impl Workspace {
    /// What the open session waits on you for, in a few words.
    pub(crate) fn needs_line(&self) -> String {
        if self.session.questions.is_some() {
            return "Has a question for you".into();
        }
        match self.session.approval.as_ref().map(|a| a.tool.as_str()) {
            Some("Bash" | "Shell" | "run_command" | "exec") => "Wants to run a command".into(),
            Some("Edit" | "Write" | "MultiEdit" | "NotebookEdit" | "apply_patch") => {
                "Wants to change a file".into()
            }
            Some(_) => "Wants your OK".into(),
            None => "Needs you".into(),
        }
    }

    /// "Step 47", "Thinking" or "Writing" for the running turn: the same word as the
    /// conversation header (see [`turnout_core::domain::transcript::Turn::activity`]).
    pub(crate) fn working_line(&self) -> String {
        match self.session.running() {
            Some(_)
                if self.session.workers.iter().any(|w| {
                    matches!(
                        w.state,
                        turnout_core::domain::team::WorkerState::Running
                            | turnout_core::domain::team::WorkerState::Starting
                    )
                }) =>
            {
                let n = self
                    .session
                    .workers
                    .iter()
                    .filter(|w| !matches!(w.state, turnout_core::domain::team::WorkerState::Failed))
                    .count();
                format!("Team of {n} working")
            }
            Some(turn) if turn.steps.last().is_some_and(|s| s.state == StepState::Running) => {
                format!("Step {}", turn.steps.len())
            }
            Some(turn) if turn.route.is_none() => "Choosing a model".into(),
            Some(turn) => turn.activity().into(),
            None => "Working".into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_read_by_their_last_part() {
        assert_eq!(folder_name("/home/r/proj/parser/"), "parser");
        assert_eq!(folder_name("C:\\code\\app"), "app");
    }
}
