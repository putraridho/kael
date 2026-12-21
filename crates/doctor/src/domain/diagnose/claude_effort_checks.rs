//! Claude Code's own effort limits: a managed `lockedEffortLevel`, or a `maxEffortLevel` cap
//! in any settings file, overrides the effort Kael passes with `--effort`.

use super::{check, steps, Check, Severity};

/// Claude Code's effort levels, lowest first. `max` sets no cap.
const LEVELS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];
/// The highest effort Kael ever asks Claude for; a cap at or above it changes nothing.
const JEV_HIGHEST: &str = "high";

/// The effort keys one Claude Code settings file sets, as found on disk.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ClaudeEffortSettings {
    /// Where they were read, for the person: a path.
    pub source: String,
    /// `maxEffortLevel`.
    pub max: Option<String>,
    /// `lockedEffortLevel`, honoured only from managed settings.
    pub locked: Option<String>,
    pub managed: bool,
}

fn rank(level: &str) -> Option<usize> {
    LEVELS.iter().position(|l| *l == level)
}

/// A lock in managed settings wins; otherwise the lowest cap below what Kael may ask for.
pub(super) fn claude_effort_check(files: &[ClaudeEffortSettings]) -> Option<Check> {
    if let Some((file, level)) = files.iter().filter(|f| f.managed).find_map(|f| f.locked.as_deref().filter(|l| rank(l).is_some()).map(|l| (f, l))) {
        return Some(check(
            "claude-effort",
            format!("Claude Code's effort is locked at {level}"),
            Severity::Warn,
            format!("Your organization's settings ({}) lock it, so the effort Kael picks (/effort, auto) does not reach Claude turns.", file.source),
            steps(&["ask your Claude Code admin to lift lockedEffortLevel if you need another level"]),
        ));
    }
    let (file, level) = files
        .iter()
        .filter_map(|f| f.max.as_deref().and_then(|l| rank(l).map(|r| (r, f, l))))
        .min_by_key(|(r, _, _)| *r)
        .filter(|(r, _, _)| Some(*r) < rank(JEV_HIGHEST))
        .map(|(_, f, l)| (f, l))?;
    let fix = if file.managed { steps(&["ask your Claude Code admin to raise maxEffortLevel"]) } else { vec![format!("remove maxEffortLevel from {} or raise it", file.source)] };
    Some(check(
        "claude-effort",
        format!("Claude Code caps effort at {level}"),
        Severity::Info,
        format!("{} sets maxEffortLevel, so Claude turns Kael asks to think harder run at {level}.", file.source),
        fix,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(source: &str, max: Option<&str>, locked: Option<&str>, managed: bool) -> ClaudeEffortSettings {
        ClaudeEffortSettings { source: source.into(), max: max.map(Into::into), locked: locked.map(Into::into), managed }
    }

    #[test]
    fn a_managed_lock_is_a_warning_and_wins_over_any_cap() {
        let c = claude_effort_check(&[file("~/.claude/settings.json", Some("low"), None, false), file("/etc/claude-code/managed-settings.json", None, Some("medium"), true)]).unwrap();
        assert_eq!((c.severity, c.title.as_str()), (Severity::Warn, "Claude Code's effort is locked at medium"));
        assert!(c.detail.contains("/etc/claude-code/managed-settings.json"), "{}", c.detail);
    }

    #[test]
    fn a_lock_outside_managed_settings_is_ignored_as_claude_code_ignores_it() {
        assert_eq!(claude_effort_check(&[file("~/.claude/settings.json", None, Some("low"), false)]), None);
    }

    #[test]
    fn the_lowest_cap_below_high_is_reported_and_higher_caps_say_nothing() {
        let c = claude_effort_check(&[file("a", Some("medium"), None, false), file("b", Some("low"), None, false), file("c", Some("max"), None, true)]).unwrap();
        assert_eq!((c.severity, c.title.as_str()), (Severity::Info, "Claude Code caps effort at low"));
        assert_eq!(c.fix, vec!["remove maxEffortLevel from b or raise it".to_string()]);
        for high in ["high", "xhigh", "max", "nonsense"] {
            assert_eq!(claude_effort_check(&[file("a", Some(high), None, false)]), None, "{high}");
        }
        assert_eq!(claude_effort_check(&[]), None);
    }
}
