//! The conversation pane of the full-screen layout.

mod preview;
mod welcome;

pub use preview::AnswerPreview;

use crate::app::screen_state::App;
use crate::render::roles::prose::speaker_from_label;
use crate::render::{truncate_to_width, Style};
use std::time::Instant;

/// The conversation rows for the chat pane, ending with the run of tool calls going on or the
/// answer as it is being written.
/// The preview is shown only while following the end; it never enters the transcript, and
/// the finished answer replaces it when the turn commits. Before the first message, the
/// welcome sits at the top of the pane when there is room for it.
pub(super) fn chat_rows(app: &App, width: usize, height: usize, now: Instant, style: Style) -> Vec<String> {
    let following = app.transcript.scrolled() == 0;
    let preview = app.live_answer.as_deref().filter(|t| !t.trim().is_empty()).filter(|_| following);
    let run: Vec<String> = if following { app.run_rows.iter().map(|l| truncate_to_width(l, width)).collect() } else { Vec::new() };
    let Some(text) = preview else {
        if !run.is_empty() {
            let run_h = run.len().min(height);
            let mut all = transcript_rows(app, width, height - run_h, now, style);
            let skip = run.len() - run_h;
            all.extend(run.into_iter().skip(skip));
            return all;
        }
        let rows = transcript_rows(app, width, height, now, style);
        return if app.sent == 0 && app.working.is_none() {
            let mut block = welcome::welcome_rows(width, app.last_session.as_ref(), style);
            if app.fullscreen {
                let lk = crate::render::look::Look::new(style);
                super::arrive::welcome(app, &mut block, width, now, &lk);
            }
            welcome::place(rows, app.transcript.len(), block)
        } else {
            rows
        };
    };
    let speaker = app.working.as_ref().map_or(String::new(), |w| speaker_from_label(&w.label));
    let rows = app.answer_preview.rows(text, &speaker, style, width, height);
    let above = height - rows.len();
    let mut all = transcript_rows(app, width, above, now, style);
    all.extend(rows);
    all
}

/// The newest `height` rows of the conversation (or the stretch scrolled to), cut to `width`.
/// Rows that just arrived ink in, top to bottom, while the screen moves.
fn transcript_rows(app: &App, width: usize, height: usize, now: Instant, style: Style) -> Vec<String> {
    let rows = app.transcript.window_cut(height, width).into_iter();
    if app.motion.is_still() {
        return rows.collect();
    }
    let lk = crate::render::look::Look::new(style);
    rows.zip(app.transcript.ages(height, now)).map(|(row, age)| match age {
        Some(since) => app.motion.ink_row(&row, since, &lk),
        None => row,
    }).collect()
}
