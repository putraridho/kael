//! Owns the session header and the lines offering the previous session, plus the one-time
//! first-run hint and the word on spending caps saved by an older version. Must not decide
//! when to print them.

use std::path::Path;

use kael_doctor::domain::diagnose as doctor;
use kael_providers::domain::availability::Availability;
use kael_session::domain::saved_session::SessionInfo;
use crate::render as uifmt;
use crate::render::look::Look;
use crate::render::{AvailRow, ProviderStatus, Style};

/// `dir` with the home directory shown as `~`.
pub fn display_path(dir: &Path, home: Option<&str>) -> String {
    let full = dir.to_string_lossy();
    match home.map(|h| h.trim_end_matches('/')).filter(|h| !h.is_empty()) {
        Some(h) if full == h => "~".to_string(),
        Some(h) => full.strip_prefix(&format!("{h}/")).map_or_else(|| full.to_string(), |rest| format!("~/{rest}")),
        None => full.to_string(),
    }
}

/// The session header, one line: `Kael 0.2.0 · claude, codex ready · ~/proj`. Providers
/// are named in words (no symbol to learn); the full table lives behind `/providers`, and
/// with nothing ready the line says where to look.
pub fn banner(dir: &Path, home: Option<&str>, routing_on: bool, rows: &[AvailRow], style: Style, width: usize) -> String {
    let width = width.max(uifmt::MIN_WIDTH);
    let ready: Vec<&str> = rows.iter().filter(|r| r.usable()).map(|r| r.provider.as_str()).collect();
    let cooling: Vec<&str> = rows.iter().filter(|r| r.status == ProviderStatus::Ready && r.cooldown.is_some() && !r.off).map(|r| r.provider.as_str()).collect();
    let off: Vec<&str> = rows.iter().filter(|r| r.off && r.status == ProviderStatus::Ready).map(|r| r.provider.as_str()).collect();
    let lk = Look::new(style);
    let mut providers = if ready.is_empty() { lk.decide("no provider ready · /doctor") } else { lk.secondary(&format!("{} ready", ready.join(", "))) };
    if !cooling.is_empty() {
        providers.push_str(&lk.faint(&format!(" · {} cooling down", cooling.join(", "))));
    }
    if !off.is_empty() {
        providers.push_str(&lk.faint(&format!(" · {} off", off.join(", "))));
    }
    let routing = if routing_on { String::new() } else { format!(" {} {}", lk.faint("·"), lk.decide("by tier")) };
    let brand = format!("{} {}", lk.strong("Kael"), lk.faint(env!("CARGO_PKG_VERSION")));
    let sep = lk.faint("·");
    let head = format!("{brand} {sep} {providers}{routing} {sep} ");
    let room = width.saturating_sub(uifmt::display_width(&head));
    uifmt::truncate_to_width(&format!("{head}{}", lk.link(&keep_tail(&display_path(dir, home), room))), width)
}

/// `path` cut from the front to `width` columns, `…/project/src`: the end of a path is the part
/// that names the folder, so that is what stays. Cut at a `/` when the last folder fits whole.
pub fn keep_tail(path: &str, width: usize) -> String {
    if uifmt::display_width(path) <= width {
        return path.to_string();
    }
    let mut tail = Vec::new();
    let mut used = 1; // the `…`
    for c in path.chars().rev() {
        used += uifmt::char_width(c);
        if used > width {
            break;
        }
        tail.push(c);
    }
    let tail: String = tail.into_iter().rev().collect();
    let tail = match tail.find('/') {
        Some(i) if i > 0 => &tail[i..],
        _ => tail.as_str(),
    };
    format!("…{tail}")
}

/// "just now", "5m ago", "2h ago", "3d ago".
pub fn human_ago(ms: u64) -> String {
    const MIN: u64 = 60_000;
    match ms / MIN {
        0 => "just now".to_string(),
        m @ 1..=59 => format!("{m}m ago"),
        m if m < 48 * 60 => format!("{}h ago", m / 60),
        m => format!("{}d ago", m / (24 * 60)),
    }
}

/// The dim line offering the saved session: `previous session: 12 turns, 2h ago · /resume`.
pub fn previous_session_line(info: &SessionInfo, now_ms: u64, style: Style) -> String {
    let turns = if info.turns == 1 { "1 turn".to_string() } else { format!("{} turns", info.turns) };
    let ago = human_ago(now_ms.saturating_sub(info.last_used_ms));
    Look::new(style).faint(&format!("previous session: {turns}, {ago} · /resume"))
}

/// What `/resume` (or `-c`) says after loading a session.
pub fn resumed_line(info: &SessionInfo, now_ms: u64, style: Style) -> String {
    let turns = if info.turns == 1 { "1 turn".to_string() } else { format!("{} turns", info.turns) };
    let last = info.current.as_ref().map_or(String::new(), |(p, m)| format!(", last on {p} · {m}"));
    let ago = human_ago(now_ms.saturating_sub(info.last_used_ms));
    let lk = Look::new(style);
    format!("{} {} {}", lk.ink("✓"), lk.secondary("resumed"), lk.faint(&format!("{turns}{last}, {ago}")))
}

/// The marker file whose presence means the first-run hint was shown on this machine.
pub use kael_turn::infrastructure::preferences::FIRST_RUN_MARKER;

/// The first-run hint, once per machine: the text when there is something to say and it was
/// not shown before, and the marker is written so it is never shown again. A machine where
/// the marker cannot be written gets no hint rather than a hint on every start. `/doctor`
/// always has the full story.
pub fn first_run_hint_once(avail: &[Availability], state_dir: Option<&Path>) -> Option<String> {
    let dir = state_dir?;
    let marker = dir.join(FIRST_RUN_MARKER);
    if marker.exists() {
        return None;
    }
    let hint = doctor::startup_hint::first_run_hint(avail)?;
    std::fs::write(&marker, "shown\n").ok()?;
    Some(hint)
}

/// Where versions up to 1.67 kept the caps set with `/budget`, one a line (`usd 5`,
/// `daily usd 20`, `allowance tokens 5000000`).
const OLD_CAPS: &str = "budget";

/// What to say to a person whose spending caps, set in an older version, no longer hold: a
/// person counting on a cap must not find out from a bill. Once a person has `seen` it (it is
/// printed to a terminal) the file that kept the caps goes, so it is said once; a run from cron
/// or a script says it each time.
pub fn saved_caps_notice(state_dir: Option<&Path>, seen: bool) -> Option<String> {
    let file = state_dir?.join(OLD_CAPS);
    let caps: Vec<String> = std::fs::read_to_string(&file).ok()?.lines().map(|l| uifmt::clean(l.trim()).into_owned()).filter(|l| !l.is_empty()).collect();
    if seen {
        let _ = std::fs::remove_file(&file);
    }
    (!caps.is_empty()).then(|| format!("Kael no longer caps spending, so your saved limit ({}) is gone. Set one with your API provider", caps.join(", ")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn caps_saved_by_an_older_version_are_named_until_seen_and_no_caps_say_nothing() {
        let dir = std::env::temp_dir().join(format!("jev-old-caps-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(saved_caps_notice(None, true), None);
        assert_eq!(saved_caps_notice(Some(&dir), true), None);
        std::fs::write(dir.join(OLD_CAPS), "usd 5\ndaily usd 20\n").unwrap();
        let said = saved_caps_notice(Some(&dir), false).unwrap();
        assert!(said.contains("(usd 5, daily usd 20) is gone"), "{said}");
        assert_eq!(saved_caps_notice(Some(&dir), true), Some(said), "nobody saw it the first time");
        assert_eq!(saved_caps_notice(Some(&dir), true), None, "said once to a person");
        std::fs::write(dir.join(OLD_CAPS), "\n").unwrap();
        assert_eq!(saved_caps_notice(Some(&dir), true), None);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
