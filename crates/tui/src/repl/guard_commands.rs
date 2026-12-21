//! The session commands that show and change the guards: `/budget`, `/privacy`, `/failover`
//! and `/scoreboard`. Parsing is pure; running one changes the [`Guards`] and says what happened.

use std::path::Path;

use kael_turn::domain::{budget, budget_report};
use kael_turn::domain::budget::Cap;
use kael_turn::application::guards::Guards;
use kael_shared::infrastructure::system_host::SystemHost;

use crate::render::look::{menu_top, Look};

#[derive(Debug, Clone, PartialEq)]
pub enum GuardCmd {
    /// `/budget`: the meter and the cap.
    BudgetShow,
    /// `/budget usd 5 | tokens 2m`.
    BudgetSet(Cap),
    /// `/budget off`.
    BudgetClear,
    /// `/budget daily usd 20 | tokens 5m | off`: the paid cap of one day over every session.
    BudgetDaily(Option<Cap>),
    /// `/budget allowance 5m | off`: the soft subscription allowance per provider and session.
    BudgetAllowance(Option<u64>),
    /// `/privacy`: the policy, the rules and the problems found in them.
    PrivacyShow,
    /// `/privacy local-only on|off`, for this session.
    LocalOnly(bool),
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
            Self::BudgetShow => Some("budget"),
            Self::PrivacyShow => Some("privacy"),
            Self::Audit => Some("privacy audit"),
            Self::FailoverShow => Some("failover"),
            Self::Health => Some("scoreboard"),
            _ => None,
        }
    }
}

/// A `/budget` the cap parser refused: its own reason when it has one (`the amount must be a
/// positive number`), otherwise every subcommand, as `/help` lists them.
fn budget_usage(why: String) -> String {
    if !why.starts_with("usage:") {
        return why;
    }
    crate::command_table::command_usage("/budget").map_or(why, |all| format!("usage: {all} (like `usd 5`, `tokens 2m` or `daily 3`)"))
}

impl GuardCmd {
    /// `head` is the command word, `args` the rest of the line.
    pub fn parse(head: &str, args: &str) -> Result<Self, String> {
        let args = args.trim();
        let words: Vec<&str> = args.split_whitespace().collect();
        match (head, words.as_slice()) {
            ("/budget", []) => Ok(Self::BudgetShow),
            ("/budget", ["off" | "none"]) => Ok(Self::BudgetClear),
            ("/budget", ["daily", "off" | "none"]) => Ok(Self::BudgetDaily(None)),
            ("/budget", ["daily", amount]) if amount.trim_start_matches('$').parse::<f64>().is_ok() => Cap::parse(&format!("usd {}", amount.trim_start_matches('$'))).map(|cap| Self::BudgetDaily(Some(cap))),
            ("/budget", ["daily", rest @ ..]) => Cap::parse(&rest.join(" ")).map(|cap| Self::BudgetDaily(Some(cap))).map_err(budget_usage),
            ("/budget", ["allowance", "off" | "none"]) => Ok(Self::BudgetAllowance(None)),
            ("/budget", ["allowance", amount]) => budget::parse_tokens(amount).map(|t| Self::BudgetAllowance(Some(t))).ok_or_else(|| "usage: /budget allowance <tokens, like 5m> | off".to_string()),
            ("/budget", _) => Cap::parse(args).map(Self::BudgetSet).map_err(budget_usage),
            ("/privacy", []) => Ok(Self::PrivacyShow),
            ("/privacy", ["audit"]) => Ok(Self::Audit),
            ("/privacy", ["local-only", "on"]) => Ok(Self::LocalOnly(true)),
            ("/privacy", ["local-only", "off"]) => Ok(Self::LocalOnly(false)),
            ("/privacy", _) => Err("usage: /privacy [audit | local-only on|off]".into()),
            ("/failover", []) => Ok(Self::FailoverShow),
            ("/failover", [key, value]) => Ok(Self::FailoverSet { key: (*key).into(), value: (*value).into() }),
            ("/failover", _) => Err("usage: /failover [max-attempts all|<n> | paid-fallback on|off]".into()),
            ("/scoreboard", []) => Ok(Self::Health),
            _ => Err(format!("usage: {head}")),
        }
    }
}

/// Run `cmd`; `plans` are the subscriptions' use of their limits. Settings that outlive the
/// session are saved under `state_dir` when there is one. What it shows opens under a
/// [`menu_top`] `width` wide; what it changes is a `✓` line.
pub fn run(cmd: GuardCmd, guards: &mut Guards, state_dir: Option<&Path>, plans: &[(String, f64)], lk: &Look, width: usize) -> String {
    match cmd.page_title() {
        Some(title) => format!("{}\n{}", menu_top(title, "", width, lk), outcome(cmd, guards, state_dir, plans, lk)),
        None => outcome(cmd, guards, state_dir, plans, lk),
    }
}

fn outcome(cmd: GuardCmd, guards: &mut Guards, state_dir: Option<&Path>, plans: &[(String, f64)], lk: &Look) -> String {
    match cmd {
        GuardCmd::BudgetShow => {
            let total = guards.total_meter();
            let overview = guards.overview();
            let limits = budget_report::limits_text(&guards.budget, &total, &overview.session_reserved, &overview.day);
            format!("{}\n{limits}", budget::meter_text(&total, &guards.budget, plans))
        }
        GuardCmd::BudgetSet(cap) => {
            guards.budget.cap = Some(cap);
            saved(lk, state_dir, |d| kael_turn::application::guard_store::save_budget(&SystemHost, &guards.budget, d), "Paid models stop being picked once the cap is used up.")
        }
        GuardCmd::BudgetDaily(cap) => {
            guards.budget.daily = cap;
            let done = if cap.is_some() { "Paid models stop being admitted once the day's paid use over every session reaches the cap." } else { "No daily cap on paid use." };
            saved(lk, state_dir, |d| kael_turn::application::guard_store::save_budget(&SystemHost, &guards.budget, d), done)
        }
        GuardCmd::BudgetAllowance(tokens) => {
            guards.budget.allowance = tokens.map(|tokens| budget::Allowance { tokens });
            let done = if tokens.is_some() { "A subscription provider past the allowance is warned about; it is never refused." } else { "No subscription allowance." };
            saved(lk, state_dir, |d| kael_turn::application::guard_store::save_budget(&SystemHost, &guards.budget, d), done)
        }
        GuardCmd::BudgetClear => {
            guards.budget.cap = None;
            saved(lk, state_dir, |d| kael_turn::application::guard_store::save_budget(&SystemHost, &guards.budget, d), "No cap on paid use.")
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

/// A setting that was changed: `✓ No cap on paid use.`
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
    use crate::render::{ColorDepth, Style};

    fn plain() -> Look {
        Look::with(Style::off(), ColorDepth::TrueColor, crate::render::look::DARK)
    }

    #[test]
    fn pages_open_under_a_titled_rule_and_changes_say_done() {
        let mut g = Guards::default();
        let shown = run(GuardCmd::FailoverShow, &mut g, None, &[], &plain(), 40);
        let rows: Vec<&str> = shown.lines().collect();
        assert_eq!(rows[0], "━━ FAILOVER ────────────────────────────");
        assert!(rows[1].starts_with("  max-attempts   all   how many models one turn may try (all: every usable one)"), "{shown}");
        assert!(rows[2].starts_with("  paid-fallback  "), "{shown}");
        let privacy = run(GuardCmd::PrivacyShow, &mut g, None, &[], &plain(), 40);
        assert!(privacy.starts_with("━━ PRIVACY ─") && privacy.contains("  local-only     off") && privacy.ends_with("/privacy audit shows what was sent"), "{privacy}");
        assert_eq!(run(GuardCmd::BudgetClear, &mut g, None, &[], &plain(), 40), "✓ No cap on paid use.");
        assert!(run(GuardCmd::Health, &mut g, None, &[], &plain(), 40).starts_with("━━ SCOREBOARD ─"));
    }

    #[test]
    fn parses_each_spelling() {
        assert_eq!(GuardCmd::parse("/budget", ""), Ok(GuardCmd::BudgetShow));
        assert_eq!(GuardCmd::parse("/budget", "off"), Ok(GuardCmd::BudgetClear));
        assert_eq!(GuardCmd::parse("/budget", "usd 5"), Ok(GuardCmd::BudgetSet(Cap::Usd(5.0))));
        assert!(GuardCmd::parse("/budget", "lots").is_err());
        assert_eq!(GuardCmd::parse("/budget", "daily usd 20"), Ok(GuardCmd::BudgetDaily(Some(Cap::Usd(20.0)))));
        assert_eq!(GuardCmd::parse("/budget", "daily off"), Ok(GuardCmd::BudgetDaily(None)));
        assert_eq!(GuardCmd::parse("/budget", "allowance 5m"), Ok(GuardCmd::BudgetAllowance(Some(5_000_000))));
        assert_eq!(GuardCmd::parse("/budget", "allowance off"), Ok(GuardCmd::BudgetAllowance(None)));
        assert!(GuardCmd::parse("/budget", "allowance lots").is_err());
        assert!(GuardCmd::parse("/budget", "daily lots").is_err());
        assert_eq!(GuardCmd::parse("/budget", "daily 3"), Ok(GuardCmd::BudgetDaily(Some(Cap::Usd(3.0)))));
        assert_eq!(GuardCmd::parse("/budget", "daily $2.5"), Ok(GuardCmd::BudgetDaily(Some(Cap::Usd(2.5)))));
        assert_eq!(GuardCmd::parse("/budget", "daily tokens 2m"), Ok(GuardCmd::BudgetDaily(Some(Cap::Tokens(2_000_000)))));
        let refused = GuardCmd::parse("/budget", "nonsense").unwrap_err();
        assert!(["usd <n>", "tokens <n>", "daily <cap>", "allowance <n>", "off"].iter().all(|w| refused.contains(w)), "{refused}");
        assert_eq!(GuardCmd::parse("/budget", "usd -1").unwrap_err(), "the amount must be a positive number");
        assert_eq!(GuardCmd::parse("/privacy", "local-only on"), Ok(GuardCmd::LocalOnly(true)));
        assert_eq!(GuardCmd::parse("/privacy", "audit"), Ok(GuardCmd::Audit));
        assert!(GuardCmd::parse("/privacy", "x y z").is_err());
        assert_eq!(GuardCmd::parse("/failover", "max-attempts 2"), Ok(GuardCmd::FailoverSet { key: "max-attempts".into(), value: "2".into() }));
        assert_eq!(GuardCmd::parse("/failover", "max-attempts all"), Ok(GuardCmd::FailoverSet { key: "max-attempts".into(), value: "all".into() }));
        assert!(GuardCmd::parse("/failover", "max-attempts").unwrap_err().contains("max-attempts all|<n>"));
        assert_eq!(GuardCmd::parse("/scoreboard", ""), Ok(GuardCmd::Health));
    }

    #[test]
    fn a_cap_is_kept_and_cleared_on_disk() {
        let dir = std::env::temp_dir().join(format!("jev-guardcmd-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut g = Guards::default();
        run(GuardCmd::BudgetSet(Cap::Usd(3.0)), &mut g, Some(&dir), &[], &plain(), 60);
        assert_eq!(Guards::load(&SystemHost, std::sync::Arc::new(kael_turn::infrastructure::privacy_audit::FilePrivacyAudit), Some(&dir), &dir).budget.cap, Some(Cap::Usd(3.0)));
        run(GuardCmd::BudgetClear, &mut g, Some(&dir), &[], &plain(), 60);
        assert_eq!(Guards::load(&SystemHost, std::sync::Arc::new(kael_turn::infrastructure::privacy_audit::FilePrivacyAudit), Some(&dir), &dir).budget.cap, None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn local_only_toggles_and_failover_rejects_bad_values() {
        let mut g = Guards::default();
        run(GuardCmd::LocalOnly(true), &mut g, None, &[], &plain(), 60);
        assert!(g.privacy.local_only());
        run(GuardCmd::LocalOnly(false), &mut g, None, &[], &plain(), 60);
        assert!(!g.privacy.local_only());
        let said = run(GuardCmd::FailoverSet { key: "max-attempts".into(), value: "0".into() }, &mut g, None, &[], &plain(), 60);
        assert!(said.contains("`all` or a number of models"), "{said}");
        run(GuardCmd::FailoverSet { key: "max-attempts".into(), value: "8".into() }, &mut g, None, &[], &plain(), 60);
        assert_eq!(g.failover.max_attempts, Some(8));
        assert!(run(GuardCmd::FailoverShow, &mut g, None, &[], &plain(), 60).contains("  max-attempts   8   "));
        run(GuardCmd::FailoverSet { key: "max-attempts".into(), value: "all".into() }, &mut g, None, &[], &plain(), 60);
        assert_eq!(g.failover.max_attempts, None);
        run(GuardCmd::FailoverSet { key: "paid-fallback".into(), value: "off".into() }, &mut g, None, &[], &plain(), 60);
        assert!(!g.failover.paid_fallback);
    }
}
