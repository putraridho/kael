//! The session commands that show and change the guards: `/privacy`, `/failover` and
//! `/scoreboard`. Parsing is pure; running one changes the [`Guards`] and says what happened.

use std::path::Path;

use kael_session::domain::session::Sessions;
use kael_turn::application::guards::Guards;
use kael_shared::infrastructure::system_host::SystemHost;

use crate::render::look::{menu_top, Look};

#[derive(Debug, Clone, PartialEq)]
pub enum GuardCmd {
    /// `/privacy`: the policy, the rules and the problems found in them.
    PrivacyShow,
    /// `/privacy local-only on|off`, for this session.
    LocalOnly(bool),
    /// `/privacy allow-chat on|off`: whether the open chat may go to an AI that a rule limits although
    /// nobody can see which files its commands read.
    AllowChat(bool),
    /// `/privacy audit`: the last lines of the audit log.
    Audit,
    /// `/failover`.
    FailoverShow,
    /// `/failover <setting> <value>`.
    FailoverSet { key: String, value: String },
    /// `/scoreboard`: how each provider has done this session.
    Health,
}

const AUDIT_LINES: usize = 20;

impl GuardCmd {
    /// The title a command that shows something opens under; `None` for one that changes a
    /// setting and only says so.
    fn page_title(&self) -> Option<&'static str> {
        match self {
            Self::PrivacyShow => Some("privacy"),
            Self::Audit => Some("privacy audit"),
            Self::FailoverShow => Some("failover"),
            Self::Health => Some("scoreboard"),
            _ => None,
        }
    }
}

impl GuardCmd {
    /// `head` is the command word, `args` the rest of the line.
    pub fn parse(head: &str, args: &str) -> Result<Self, String> {
        let args = args.trim();
        let words: Vec<&str> = args.split_whitespace().collect();
        match (head, words.as_slice()) {
            ("/privacy", []) => Ok(Self::PrivacyShow),
            ("/privacy", ["audit"]) => Ok(Self::Audit),
            ("/privacy", ["local-only", "on"]) => Ok(Self::LocalOnly(true)),
            ("/privacy", ["local-only", "off"]) => Ok(Self::LocalOnly(false)),
            ("/privacy", ["allow-chat", "on"]) => Ok(Self::AllowChat(true)),
            ("/privacy", ["allow-chat", "off"]) => Ok(Self::AllowChat(false)),
            ("/privacy", _) => Err("usage: /privacy [audit | allow-chat on|off | local-only on|off]".into()),
            ("/failover", []) => Ok(Self::FailoverShow),
            ("/failover", [key, value]) => Ok(Self::FailoverSet { key: (*key).into(), value: (*value).into() }),
            ("/failover", _) => Err("usage: /failover [max-attempts all|<n> | paid-fallback on|off]".into()),
            ("/scoreboard", []) => Ok(Self::Health),
            _ => Err(format!("usage: {head}")),
        }
    }
}

/// Run `cmd`. Settings that outlive the session are saved under `state_dir` when there is one.
/// What it shows opens under a [`menu_top`] `width` wide; what it changes is a `✓` line.
pub fn run(cmd: GuardCmd, guards: &mut Guards, chat: &mut Sessions, state_dir: Option<&Path>, lk: &Look, width: usize) -> String {
    match cmd.page_title() {
        Some(title) => format!("{}\n{}", menu_top(title, "", width, lk), outcome(cmd, guards, chat, state_dir, lk)),
        None => outcome(cmd, guards, chat, state_dir, lk),
    }
}

fn outcome(cmd: GuardCmd, guards: &mut Guards, chat: &mut Sessions, state_dir: Option<&Path>, lk: &Look) -> String {
    match cmd {
        GuardCmd::AllowChat(on) => {
            if !chat.has_unseen_files() {
                return format!("  {}", lk.secondary("No need: Kael can see which files this chat read, and your rules go by those."));
            }
            chat.allow_unseen(on);
            done_line(lk, match on {
                true => "This chat may go to any AI, whatever its commands read. A file that Kael knows it read is still held back.",
                false => "This chat is held back from the AIs that your rules limit.",
            })
        }
        GuardCmd::PrivacyShow => privacy_text(guards, lk),
        GuardCmd::LocalOnly(on) => match guards.privacy.set_local_only(on) {
            Err(why) => format!("  {}", lk.secondary(&why.to_string())),
            Ok(()) if on => done_line(lk, "Local-only mode is on for this session: no prompt goes to a cloud provider."),
            Ok(()) => done_line(lk, "Local-only mode is off."),
        },
        GuardCmd::Audit => match &guards.audit {
            None => format!("  {}", lk.secondary("No audit log: this session does not keep state.")),
            Some(log) => {
                let recs = log.tail(AUDIT_LINES);
                if recs.is_empty() {
                    format!("  {}", lk.secondary(&format!("Nothing recorded yet in {}", log.path().display())))
                } else {
                    recs.iter().map(|r| format!("  {}", lk.secondary(&r.to_string()))).collect::<Vec<_>>().join("\n")
                }
            }
        },
        GuardCmd::FailoverShow => [
            setting_row(lk, "max-attempts", &guards.failover.max_attempts_text(), "how many models one turn may try (all: every usable one)"),
            setting_row(lk, "paid-fallback", on_off(guards.failover.paid_fallback), "a failover may land on a model that costs money"),
        ]
        .join("\n"),
        GuardCmd::FailoverSet { key, value } => match guards.failover.set(&key, &value) {
            Ok(()) => saved(lk, state_dir, |d| kael_turn::application::guard_store::save_failover(&SystemHost, &guards.failover, d), "Failover policy changed."),
            Err(e) => format!("  {}", lk.secondary(&e.to_string())),
        },
        GuardCmd::Health => {
            if guards.scoreboard.is_empty() {
                format!("  {}", lk.secondary("No provider has answered yet in this session."))
            } else {
                guards.scoreboard.text()
            }
        }
    }
}

/// A setting that was changed: `✓ Local-only mode is off.`
fn done_line(lk: &Look, done: &str) -> String {
    format!("{} {}", lk.ink("✓"), lk.ink(done))
}

fn on_off(on: bool) -> &'static str {
    if on {
        "on"
    } else {
        "off"
    }
}

/// `  max-attempts   3   how many models one turn may try`: the name faint, the value in
/// ink, what it means faint.
fn setting_row(lk: &Look, name: &str, value: &str, means: &str) -> String {
    let row = format!("  {}{}", lk.faint(&format!("{name:<15}")), lk.ink(value));
    if means.is_empty() {
        row
    } else {
        format!("{row}   {}", lk.faint(means))
    }
}

fn saved(lk: &Look, state_dir: Option<&Path>, save: impl FnOnce(&Path) -> std::io::Result<()>, done: &str) -> String {
    match state_dir.map(save) {
        Some(Err(e)) => format!("{} {}", done_line(lk, done), lk.alert(&format!("✗ could not be kept for next time: {e}"))),
        _ => done_line(lk, done),
    }
}

fn privacy_text(g: &Guards, lk: &Look) -> String {
    let p = &g.privacy;
    let mut rows = vec![
        setting_row(lk, "local-only", on_off(p.local_only()), ""),
        setting_row(lk, "secret scan", on_off(p.redacts()), if p.redacts() { "secrets are blanked before a prompt leaves" } else { "" }),
        setting_row(lk, "privacy rules", &p.rule_count().to_string(), ""),
        setting_row(lk, "routing rules", &g.rules.lines().count().to_string(), ""),
    ];
    rows.extend(g.rules.lines().map(|line| format!("    {}", lk.secondary(&crate::render::clean(line)))));
    rows.extend(g.problems.iter().map(|problem| format!("  {} {}", lk.alert("✗"), lk.ink(&format!("could not read: {}", crate::render::clean(problem))))));
    rows.push(lk.faint("/privacy audit shows what was sent"));
    rows.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use kael_session::domain::files_seen::FilesSeen;
    use crate::render::{ColorDepth, Style};

    fn plain() -> Look {
        Look::with(Style::off(), ColorDepth::TrueColor, crate::render::look::DARK)
    }

    #[test]
    fn pages_open_under_a_titled_rule_and_changes_say_done() {
        let mut g = Guards::default();
        let shown = run(GuardCmd::FailoverShow, &mut g, &mut Sessions::default(), None, &plain(), 40);
        let rows: Vec<&str> = shown.lines().collect();
        assert_eq!(rows[0], "━━ FAILOVER ────────────────────────────");
        assert!(rows[1].starts_with("  max-attempts   all   how many models one turn may try (all: every usable one)"), "{shown}");
        assert!(rows[2].starts_with("  paid-fallback  "), "{shown}");
        let privacy = run(GuardCmd::PrivacyShow, &mut g, &mut Sessions::default(), None, &plain(), 40);
        assert!(privacy.starts_with("━━ PRIVACY ─") && privacy.contains("  local-only     off") && privacy.ends_with("/privacy audit shows what was sent"), "{privacy}");
        assert_eq!(run(GuardCmd::LocalOnly(false), &mut g, &mut Sessions::default(), None, &plain(), 40), "✓ Local-only mode is off.");
        assert!(run(GuardCmd::Health, &mut g, &mut Sessions::default(), None, &plain(), 40).starts_with("━━ SCOREBOARD ─"));
    }

    #[test]
    fn parses_each_spelling() {
        assert_eq!(GuardCmd::parse("/privacy", "local-only on"), Ok(GuardCmd::LocalOnly(true)));
        assert_eq!(GuardCmd::parse("/privacy", "audit"), Ok(GuardCmd::Audit));
        assert_eq!(GuardCmd::parse("/privacy", "allow-chat on"), Ok(GuardCmd::AllowChat(true)));
        assert_eq!(GuardCmd::parse("/privacy", "allow-chat off"), Ok(GuardCmd::AllowChat(false)));
        assert!(GuardCmd::parse("/privacy", "x y z").is_err());
        assert_eq!(GuardCmd::parse("/failover", "max-attempts 2"), Ok(GuardCmd::FailoverSet { key: "max-attempts".into(), value: "2".into() }));
        assert_eq!(GuardCmd::parse("/failover", "max-attempts all"), Ok(GuardCmd::FailoverSet { key: "max-attempts".into(), value: "all".into() }));
        assert!(GuardCmd::parse("/failover", "max-attempts").unwrap_err().contains("max-attempts all|<n>"));
        assert_eq!(GuardCmd::parse("/scoreboard", ""), Ok(GuardCmd::Health));
    }

    #[test]
    fn one_chat_can_be_allowed_and_only_where_something_holds_it() {
        let (mut g, mut chat) = (Guards::default(), Sessions::default());
        assert!(run(GuardCmd::AllowChat(true), &mut g, &mut chat, None, &plain(), 60).contains("No need") && !chat.unseen_allowed());
        chat.also_had(kael_shared::ProviderId::Claude, &FilesSeen::unseen("Bash"));
        assert!(run(GuardCmd::AllowChat(true), &mut g, &mut chat, None, &plain(), 60).starts_with("✓ This chat may go to any AI") && chat.unseen_allowed());
        assert!(run(GuardCmd::AllowChat(false), &mut g, &mut chat, None, &plain(), 60).starts_with("✓ This chat is held back") && !chat.unseen_allowed());
    }

    #[test]
    fn the_failover_policy_is_kept_on_disk() {
        let dir = std::env::temp_dir().join(format!("jev-guardcmd-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut g = Guards::default();
        run(GuardCmd::FailoverSet { key: "paid-fallback".into(), value: "off".into() }, &mut g, &mut Sessions::default(), Some(&dir), &plain(), 60);
        assert!(!kael_turn::application::guard_store::load_failover(&SystemHost, Some(&dir)).paid_fallback);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn local_only_toggles_and_failover_rejects_bad_values() {
        let mut g = Guards::default();
        run(GuardCmd::LocalOnly(true), &mut g, &mut Sessions::default(), None, &plain(), 60);
        assert!(g.privacy.local_only());
        run(GuardCmd::LocalOnly(false), &mut g, &mut Sessions::default(), None, &plain(), 60);
        assert!(!g.privacy.local_only());
        let said = run(GuardCmd::FailoverSet { key: "max-attempts".into(), value: "0".into() }, &mut g, &mut Sessions::default(), None, &plain(), 60);
        assert!(said.contains("`all` or a number of models"), "{said}");
        run(GuardCmd::FailoverSet { key: "max-attempts".into(), value: "8".into() }, &mut g, &mut Sessions::default(), None, &plain(), 60);
        assert_eq!(g.failover.max_attempts, Some(8));
        assert!(run(GuardCmd::FailoverShow, &mut g, &mut Sessions::default(), None, &plain(), 60).contains("  max-attempts   8   "));
        run(GuardCmd::FailoverSet { key: "max-attempts".into(), value: "all".into() }, &mut g, &mut Sessions::default(), None, &plain(), 60);
        assert_eq!(g.failover.max_attempts, None);
        run(GuardCmd::FailoverSet { key: "paid-fallback".into(), value: "off".into() }, &mut g, &mut Sessions::default(), None, &plain(), 60);
        assert!(!g.failover.paid_fallback);
    }
}
