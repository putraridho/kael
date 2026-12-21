//! Owns the prompt text: the routing label, the plain and the coloured prompt, the mode line.
//! Must not read the line editor.

use kael_routing::domain::decide::Pin;
use kael_backend::ProviderId;
use crate::render::look::Look;
use crate::render::Style;

/// What the prompt says about routing: the pin (`codex`, `claude:claude-opus-5-5`), or
/// `by tier` when routing is off; `None` when the router is free to choose.
pub fn prompt_label(pin: &Pin, routing_on: bool) -> Option<String> {
    match pin {
        Pin::Auto => (!routing_on).then(|| "by tier".to_string()),
        other => Some(other.to_string()),
    }
}

/// `auto (accepts edits and safe commands, asks about the rest)`.
pub fn mode_line(mode: kael_approval::domain::mode::Mode) -> String {
    format!("{mode} ({})", mode.about())
}

/// The prompt as plain text, which is what the line editor measures: `› ` or `[codex] › `.
pub fn plain_prompt(label: Option<&str>) -> String {
    match label {
        Some(l) => format!("[{l}] › "),
        None => "› ".to_string(),
    }
}

/// The same prompt in the jev look: the arrow in ink, the label faint. A pinned provider is
/// named in secondary, never in a colour of its own.
pub fn styled_prompt(label: Option<&str>, style: Style) -> String {
    let lk = Look::new(style);
    let arrow = lk.strong("›");
    match label {
        Some(l) => {
            let provider = l.split(':').next().unwrap_or(l);
            let tag = format!("[{l}]");
            let tag = if provider.parse::<ProviderId>().is_ok() { lk.secondary(&tag) } else { lk.faint(&tag) };
            format!("{tag} {arrow} ")
        }
        None => format!("{arrow} "),
    }
}
