//! Owns what is known about the terminals and the console built from it. Must not read
//! arguments or start a session.

use std::io::IsTerminal;
use std::path::Path;
use crate::console::terminal_ui::{Console, ConsoleConfig};
use crate::console::front::Front;
use crate::tty::terminal_environment::{self, Kind, TermEnv};
use crate::tty::terminal_guard as terminal;
use crate::render::Style;

/// What is known about the terminals before anything is printed.
pub(super) struct Term {
    pub(super) stdin_tty: bool,
    pub(super) stdout_tty: bool,
    pub(super) stderr_tty: bool,
    pub(super) out_style: Style,
    pub(super) err_style: Style,
    pub(super) width: usize,
    pub(super) env: TermEnv,
}

impl Term {
    pub(super) fn detect(no_color: bool) -> Self {
        let (stdin_tty, stdout_tty, stderr_tty) =
            (std::io::stdin().is_terminal(), std::io::stdout().is_terminal(), std::io::stderr().is_terminal());
        let env = terminal_environment::detect(&|name| std::env::var(name).ok());
        let width = if stdout_tty || stderr_tty { terminal::width() } else { crate::render::terminal_width() };
        let term = Self::from_parts(stdin_tty, stdout_tty, stderr_tty, no_color, width, env);
        crate::render::set_no_colour_anywhere(!term.out_style.enabled && !term.err_style.enabled);
        term
    }

    pub(super) fn from_parts(stdin_tty: bool, stdout_tty: bool, stderr_tty: bool, no_color: bool, width: usize, env: TermEnv) -> Self {
        let style = |tty: bool| if no_color || env.kind == Kind::Dumb { Style::off() } else { Style::detect(tty) };
        let (out_style, err_style) = (style(stdout_tty), style(stderr_tty));
        Self { stdin_tty, stdout_tty, stderr_tty, out_style, err_style, width, env }
    }

    /// Whether this is a person at a keyboard: the line editor, the banner hints and the
    /// first-run hint are for them only.
    pub(super) fn interactive(&self) -> bool {
        self.stdin_tty && self.stdout_tty
    }

    /// The live status line needs a terminal on stderr that takes escape sequences.
    pub(super) fn live(&self) -> bool {
        self.stderr_tty && self.err_style.enabled && self.env.kind != Kind::Dumb
    }

    /// Whether to start the full-screen interactive front end instead of the classic UI.
    pub(super) fn uses_front(&self, classic_ui: bool) -> bool {
        self.interactive() && !classic_ui && self.env.kind != Kind::Dumb
    }
}

/// `stream_answers` is false for `-p`, which also never asks: a one-shot run behaves the
/// same on a terminal and in a pipe. A session on a terminal hands the screen to the
/// interactive front end (`front`), which draws everything and asks about each tool call on
/// a card.
pub(super) fn console_for(term: &Term, project: &Path, stream_answers: bool, front: Option<Front>) -> Console {
    let console = Console::stdio(ConsoleConfig {
        out_style: term.out_style,
        err_style: term.err_style,
        width: term.width,
        live: term.live() && front.is_none(),
        project: project.to_path_buf(),
        stream_answers,
    });
    if let Some(front) = front {
        return console.with_front(front);
    }
    if term.interactive() && stream_answers {
        let console = console.with_key_reader(crate::console::terminal_ui::key_reader::terminal_keys());
        if term.live() {
            console.with_type_ahead()
        } else {
            console
        }
    } else {
        console
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dumb_terminal_routes_to_classic_non_live_ui_without_alt_screen() {
        let dumb = terminal_environment::detect(&|k| (k == "TERM").then(|| "dumb".to_string()));
        let term = Term::from_parts(true, true, true, false, 80, dumb);
        assert!(term.interactive());
        assert!(!term.live(), "dumb terminal must not emit live status line escapes");
        assert!(!term.uses_front(false), "dumb terminal must not enter full-screen alt-screen TUI");

        let normal = terminal_environment::detect(&|k| (k == "TERM").then(|| "xterm-256color".to_string()));
        let normal_term = Term::from_parts(true, true, true, false, 80, normal);
        assert!(normal_term.uses_front(false));
        assert!(!normal_term.uses_front(true));
    }
}
