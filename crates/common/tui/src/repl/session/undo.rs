//! `/undo`: revert the last turn's changes, after asking.

use kael_shared::domain::kbd::{text, word};
use crate::render::Notice;
use kael_changes::domain::undo_report::UndoError;
use crate::render as uifmt;
use crate::repl::session::{Io, Repl};
use crate::views::status_facts as views;

impl Repl {
    pub(super) async fn undo(&mut self, io: &mut Io<'_>) {
        let style = self.out_style();
        if self.engine.is_beside() {
            if self.engine.look_at_running_turn().await {
                self.hands_over("/undo");
            } else {
                let before = if self.engine.last_changes().is_some() { text!(". To take back what came before it, stop it with ", word::ESC, " first") } else { ", and goes on" };
                self.console.out(&format!("  {}", style.dim(&format!("Nothing to undo yet: what runs now changed no files so far{before}."))));
            }
            return;
        }
        let Some(summary) = self.engine.last_changes().cloned() else {
            self.console.out(&format!("  {}", style.dim("Nothing to undo: the last turn changed no files.")));
            return;
        };
        if let Some(m) = &summary.outside.moved {
            let e = UndoError::RepoMoved(format!("the repository moved during the turn ({})", m.describe()));
            self.console.out(&uifmt::problem_block("Not undone", &[e.to_string()], &[], style));
            return;
        }
        if summary.files.is_empty() {
            self.console.out(&format!("  {}", style.dim("Nothing to undo: the last turn's own tools changed no files.")));
            return;
        }
        if let Some(w) = summary.outside.warning() {
            self.console.out(&format!("  {} {}", Notice::NeedsYou.paint(style), w));
        }
        let files = views::turns::file_changes(&summary);
        let noun = if files.len() == 1 { "file" } else { "files" };
        self.console.out(&format!("  Would revert {} {noun}:", files.len()));
        self.console.out(&uifmt::changes_block(&files, style, self.console.width()));
        let Some(confirm) = io.confirm.as_mut() else {
            self.console.out(&format!(
                "{} Not undone: asking needs a terminal. Run /undo in an interactive session.",
                Notice::NeedsYou.paint(style)
            ));
            return;
        };
        if !confirm.confirm(&format!("Revert {} {noun}? [y/N] ", files.len())) {
            self.console.out(&format!("  {}", style.dim("Left as it is.")));
            return;
        }
        match self.engine.undo_last() {
            Ok(r) => {
                let mut parts: Vec<String> = Vec::new();
                for (verb, list) in [("restored", &r.restored), ("removed", &r.removed), ("recreated", &r.recreated)] {
                    if !list.is_empty() {
                        parts.push(format!("{verb} {}", kael_shared::domain::text::one_line(&list.join(", "))));
                    }
                }
                self.console.out(&format!("{} reverted: {}", Notice::Done.paint(style), parts.join("; ")));
            }
            Err(UndoError::ChangedSince(changed)) => {
                let steps = [
                    "Look at what differs: `/diff`".to_string(),
                    "Revert by hand (for example `git checkout -- <file>`), or commit your edits first".to_string(),
                ];
                self.console.out(&uifmt::problem_block("Not undone: those files changed since the turn", &changed, &steps, style));
            }
            Err(e) => self.console.out(&uifmt::problem_block("Not undone", &[e.to_string()], &[], style)),
        }
    }
}
