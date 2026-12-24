//! What a command shows: a line, a sheet, or a picker.

use super::*;

/// One thing a command showed: a line, a sheet, or a picker with its printed sheet.
#[derive(Debug, Clone)]
pub enum Shown {
    Print(String),
    Sheet(String),
    Pick(Box<crate::render::picker::Picker>, String),
}

impl Shown {
    /// Command output as [`crate::repl::session::Repl::page_out`] shows it: a sheet when it
    /// opens under a sheet's rule, else lines followed by a blank one.
    pub fn page(text: &str) -> Vec<Self> {
        if crate::render::sheet::opens_sheet(text) {
            vec![Self::Sheet(text.strip_suffix('\n').unwrap_or(text).to_string())]
        } else {
            vec![Self::Print(text.strip_suffix('\n').unwrap_or(text).to_string()), Self::Print(String::new())]
        }
    }

    /// What the front is told to show it.
    pub fn message(self) -> FrontMsg {
        match self {
            Self::Print(text) => FrontMsg::Print(text),
            Self::Sheet(text) => FrontMsg::Sheet(text),
            Self::Pick(picker, text) => FrontMsg::Pick { picker, text },
        }
    }
}

impl Console {
    /// Show what a command shows: a line, a sheet, or a picker (its sheet without a front).
    pub fn show(&self, shown: Shown) {
        match shown {
            Shown::Print(text) => self.out(&text),
            Shown::Sheet(text) => self.sheet(&text),
            Shown::Pick(picker, text) => {
                if !self.pick(*picker, &text) {
                    self.sheet(&text);
                }
            }
        }
    }
}
