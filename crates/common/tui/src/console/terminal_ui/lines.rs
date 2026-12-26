use crate::render::Notice;
use super::*;

/// `JEV_SHOW_THINKING=1` seeds whether the model's reasoning is printed; `/thinking`
/// changes it for the session and keeps the choice.
pub(super) fn show_thinking_from_env() -> bool {
    kael_shared::infrastructure::env_file::lookup("JEV_SHOW_THINKING").is_some_and(|v| !v.is_empty() && v != "0")
}

/// The line an edit starts at, found by reading the file (never writing it): where the text
/// being replaced is now, or where the new text is when the edit has already landed. `None`
/// when neither is there (a new file, a path outside the project, a file too large to scan).
pub(super) fn edit_start_line(project: &std::path::Path, path: &str, removed: &[String], added: &[String]) -> Option<usize> {
    let file = std::path::Path::new(path);
    let full = if file.is_absolute() { file.to_path_buf() } else { project.join(file) };
    if std::fs::metadata(&full).ok()?.len() > 2_000_000 {
        return None;
    }
    let text = std::fs::read_to_string(&full).ok()?;
    [removed, added].into_iter().filter(|b| !b.is_empty()).find_map(|block| {
        let needle = block.join("\n");
        text.find(&needle).map(|at| text[..at].matches('\n').count() + 1)
    })
}

/// `JEV_SHOW_NARRATION=1` prints what the model says between tool calls into the scrollback.
pub(super) fn show_narration() -> bool {
    kael_shared::infrastructure::env_file::lookup("JEV_SHOW_NARRATION").is_some_and(|v| !v.is_empty() && v != "0")
}

/// The speaker column beside an answer printed outside the interactive screen is opt-in:
/// `JEV_CODE_GUTTER=1`. Off by default so plain output (pipes, `-p`) stays flush left.
pub(super) fn attribution_gutter_enabled() -> bool {
    gutter_setting(kael_shared::infrastructure::env_file::lookup("JEV_CODE_GUTTER").as_deref())
}

pub(super) fn gutter_setting(value: Option<&str>) -> bool {
    value == Some("1")
}

/// A plain engine note ("[jev] unavailable ...") as a warning line: the bracketed tag
/// becomes a prefix (`jev: unavailable ...`).
/// A verify note that says the check passed gets the done mark, and one that says it is
/// running a quiet dot: only the other verify notes (failed, not checked, retrying) keep the
/// warning mark.
pub fn note_line(line: &str, style: Style) -> String {
    let line = kael_shared::domain::text::one_line(line);
    let line = line.as_str();
    let parts = line.strip_prefix('[').and_then(|r| r.split_once("] "));
    let text = match parts {
        Some((tag, rest)) => format!("{tag}: {rest}"),
        None => line.to_string(),
    };
    match parts {
        Some(("verify", rest)) if rest == "the check passed" || rest.contains("` passed in the turn") => {
            format!("  {} {text}", Notice::Done.paint(style))
        }
        Some(("verify", rest)) if rest.starts_with("running ") => format!("  {}", style.dim(&format!("\u{b7} {text}"))),
        Some(("chat", rest)) => format!("  {}", style.dim(&format!("\u{b7} {rest}"))),
        Some(("team" | "folders", rest)) => format!("  {} {rest}", Notice::NeedsYou.paint(style)),
        Some((tag @ "opencode-go", rest)) => format!("  {} {tag} {rest}", Notice::NeedsYou.paint(style)),
        _ => format!("  {} {text}", Notice::Failed.paint(style)),
    }
}

/// Whether a queued line is a message for the model. A command (`/model`, `!ls`, a custom
/// `/name`) is run by the session after the turn and is never written into the turn.
pub(super) fn steerable_text(text: &str) -> bool {
    !text.trim_start().starts_with(['/', '!']) && matches!(crate::command::parse(text), crate::command::Command::Prompt(_))
}

/// `↳ message (taken into the running turn)`: a queued message the model has now.
pub(super) fn steered_line(text: &str, style: Style) -> String {
    let shown = kael_shared::domain::text::one_line(text.lines().next().unwrap_or_default());
    let more = if text.lines().count() > 1 { " …" } else { "" };
    format!("  {} {}{more} {}", uifmt::look::Look::new(style).ink("↳"), shown, style.dim("(taken into the running turn)"))
}

/// `JEV_TOOL_ROWS=all` prints every tool call as it comes, with its result and an edit's diff,
/// instead of one row per run.
pub(super) fn group_tool_runs() -> bool {
    kael_shared::infrastructure::env_file::lookup("JEV_TOOL_ROWS").is_none_or(|v| !v.trim().eq_ignore_ascii_case("all"))
}

/// Calls that always print on their own: what is handed to a worker (orchestration is the
/// thing to watch).
pub(super) fn stands_alone(tool: &str) -> bool {
    let t = tool.to_ascii_lowercase();
    t == "delegate"
        || t.ends_with("__delegate")
        || matches!(t.as_str(), "agent" | "task" | "spawn_agent" | "invoke_subagent" | "subagent")
}

/// The note that a call was allowed without asking (`✓ auto-allowed …`).
pub(super) fn is_allow_note(text: &str) -> bool {
    let flat = uifmt::strip_ansi(text);
    flat.trim_start().starts_with("\u{2713} auto-allowed ") || flat.trim_start().starts_with("\u{2713} allowed (remembered) ")
}

/// Whether a hint only tells how things stand (the model's own copy of the conversation was
/// compacted) and asks nothing of the person: it gets the quiet look of [`quiet_notice`], not the
/// amber of a decision.
pub(super) fn is_info_hint(text: &str) -> bool {
    let flat = uifmt::strip_ansi(text);
    flat.starts_with("Claude ") && flat.contains("compacted this conversation")
}

/// A notice that only informs, set apart from the rows around it by a blank row on each side
/// and kept quiet: a faint dot and secondary text, cut to one line. Used where a notice would
/// otherwise sit flush against a tool list or the prompt.
pub fn quiet_notice(text: &str, style: Style, width: usize) -> String {
    let lk = uifmt::look::Look::new(style);
    let flat = uifmt::strip_ansi(text).split_whitespace().collect::<Vec<_>>().join(" ");
    let room = uifmt::look::prose_width(width).saturating_sub(4);
    format!("\n  {} {}\n\n", lk.faint("\u{b7}"), lk.secondary(&uifmt::truncate_to_width(&flat, room)))
}

/// A hint as one yellow line that fits the terminal: a long command or message is cut with `…`
/// instead of filling the screen (the tool row above it already shows the whole call).
pub(super) fn hint_line(text: &str, style: Style, width: usize) -> String {
    if is_info_hint(text) {
        return quiet_notice(text, style, width);
    }
    let flat = uifmt::strip_ansi(text).split_whitespace().collect::<Vec<_>>().join(" ");
    for (prefix, short) in [("\u{2713} auto-allowed ", "auto-allowed"), ("\u{2713} allowed (remembered) ", "allowed (remembered)")] {
        if flat.starts_with(prefix) {
            return format!("    {}", style.dim(&format!("\u{2713} {short}")));
        }
    }
    format!("  {}", uifmt::look::Look::new(style).decide(&uifmt::truncate_to_width(&flat, width.saturating_sub(2))))
}
