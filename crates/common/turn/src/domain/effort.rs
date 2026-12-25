//! Reasoning effort: `/effort default|auto|low|medium|high`, and what each provider's CLI does
//! with it. The levels and their CLI encoding are in [`kael_backend::domain::effort`].
//!
//! Gemini exposes no such control through the way Kael drives it, so for it the setting is
//! accepted and has no effect (`/effort` says so). Grok takes `--reasoning-effort` headless and
//! the `reasoning_effort` session option over ACP.
//!
//! `auto`, the setting a new install starts with, picks the level from the work, not from
//! the model ([`automatic`]): a quick edit thinks little even on a top model, a hard bug
//! thinks hard even on an everyday one, a plain "go on" keeps the level of the turn it
//! continues, and a model that stands in for a stronger one is given more to make up for it
//! ([`EffortFacts::lift`]). `/effort default` passes nothing, so each CLI keeps its own setting.

use std::fmt;
use std::str::FromStr;

use kael_backend::domain::effort::Effort;
use kael_catalog::domain::model_table as catalog;
use kael_catalog::domain::model_table::{TaskType, Tier};
use kael_shared::ProviderId;

/// What the person asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum EffortSetting {
    /// Nothing is passed: every CLI keeps its own default.
    Default,
    /// Each turn's effort follows the work ([`automatic`]).
    #[default]
    Auto,
    Fixed(Effort),
}

/// What a turn is, as far as the effort it deserves goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EffortFacts {
    /// The tier of the model that takes the turn: the fallback when nothing judged the turn.
    pub tier: Tier,
    /// The kind of work, when Jev or the local rules judged the turn.
    pub task: Option<TaskType>,
    /// The judgment says the work is very hard.
    pub very_hard: bool,
    /// A plain continuation ("ok", "go on"): it keeps the level of the turn it continues.
    pub follow_up: bool,
    /// Levels added on top, stopping at high: the model takes work a stronger model was
    /// meant for, or moved up after its work was rejected.
    pub lift: u8,
    /// The level the previous turn ran at, when it had one.
    pub previous: Option<Effort>,
}

impl EffortFacts {
    /// A turn nothing is known about but the model's tier.
    pub fn of_tier(tier: Tier) -> Self {
        Self { tier, task: None, very_hard: false, follow_up: false, lift: 0, previous: None }
    }
}

/// The levels a routing adjustment adds: a model that takes work a stronger one was meant
/// for goes to high whatever the work is, and a model moved up after rejected work gets one
/// level more than the work alone would.
pub fn lift_for(adjustment: kael_routing::domain::decide::Adjustment) -> u8 {
    use kael_routing::domain::decide::Adjustment;
    match adjustment {
        Adjustment::None => 0,
        Adjustment::MovedUp => 1,
        Adjustment::UpgradeWaiting => 2,
    }
}

/// The level for a model of `tier` when nothing judged the turn: light models think little,
/// top models think hard.
fn by_tier(tier: Tier) -> Effort {
    match tier {
        Tier::Light => Effort::Low,
        Tier::Everyday => Effort::Medium,
        Tier::Top => Effort::High,
    }
}

/// The level a kind of work needs, whichever model does it.
fn by_task(task: TaskType) -> Effort {
    match task {
        TaskType::Security | TaskType::HardDebug | TaskType::Review => Effort::High,
        TaskType::Feature | TaskType::Frontend | TaskType::Explain | TaskType::Unclear => Effort::Medium,
        TaskType::SimpleEdit | TaskType::Docs | TaskType::CurrentInfo => Effort::Low,
    }
}

/// `effort` raised `by` levels, stopping at high.
fn raised(effort: Effort, by: u8) -> Effort {
    let at = Effort::ALL.iter().position(|e| *e == effort).unwrap_or(0);
    Effort::ALL[(at + usize::from(by)).min(Effort::ALL.len() - 1)]
}

/// The level `auto` gives a turn: high for very hard work, the previous level for a plain
/// continuation, else what the kind of work needs (or the model's tier when nothing judged
/// the turn), then raised by [`EffortFacts::lift`].
pub fn automatic(facts: &EffortFacts) -> Effort {
    let base = match (facts.very_hard, facts.follow_up, facts.previous) {
        (true, _, _) => Effort::High,
        (false, true, Some(previous)) => previous,
        _ => facts.task.map_or_else(|| by_tier(facts.tier), by_task),
    };
    let base = facts.previous.filter(|_| facts.lift > 0).map_or(base, |previous| {
        Effort::ALL.into_iter().rev().find(|e| *e == base || *e == previous).unwrap_or(base)
    });
    raised(base, facts.lift)
}

impl EffortSetting {
    /// The effort for a turn. `None` leaves the CLI's default alone.
    pub fn resolve(self, facts: &EffortFacts) -> Option<Effort> {
        match self {
            Self::Default => None,
            Self::Fixed(e) => Some(e),
            Self::Auto => Some(automatic(facts)),
        }
    }
}

impl fmt::Display for EffortSetting {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Default => f.write_str("default"),
            Self::Auto => f.write_str("auto"),
            Self::Fixed(e) => f.write_str(e.name()),
        }
    }
}

impl FromStr for EffortSetting {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, String> {
        let word = s.trim().to_ascii_lowercase();
        match word.as_str() {
            "auto" => return Ok(Self::Auto),
            "default" | "off" => return Ok(Self::Default),
            _ => {}
        }
        Effort::ALL
            .into_iter()
            .find(|e| e.name() == word)
            .map(Self::Fixed)
            .ok_or_else(|| "usage: /effort [default|auto|low|medium|high]".to_string())
    }
}

/// What the effort becomes for one provider, in words for `/effort`.
pub fn effect(provider: ProviderId, effort: Effort) -> String {
    match provider {
        ProviderId::Claude => format!("thinking budget {} tokens", effort.thinking_tokens()),
        ProviderId::DeepSeek => format!("reasoning effort {}", effort.deepseek_name()),
        ProviderId::Codex | ProviderId::Grok => format!("reasoning effort {}", effort.name()),
        ProviderId::Gemini => format!("thinking level {} when agy offers one", effort.name()),
        ProviderId::OpenCodeGo => format!("thinking budget {} tokens when the model honours it", effort.thinking_tokens()),
        ProviderId::Oathbreaker | ProviderId::NanoGpt | ProviderId::Uncensored => format!("thinking budget {} tokens when the host honours it", effort.thinking_tokens()),
    }
}

/// The `/effort` screen: the setting (under `auto`, with the level the last turn ran at),
/// what it means per provider, and the context windows.
pub fn effort_text(setting: EffortSetting, last: Option<Effort>, ready: &[ProviderId]) -> String {
    let last = last.filter(|_| setting == EffortSetting::Auto).map(|e| format!("  (last turn: {})", e.name())).unwrap_or_default();
    let mut lines = vec![format!("  effort: {setting}{last}")];
    for p in ready {
        let shown = match setting {
            EffortSetting::Default => "the CLI's own default".to_string(),
            EffortSetting::Fixed(e) => effect(*p, e),
            EffortSetting::Auto => AUTO_EXAMPLES
                .iter()
                .map(|(words, task)| format!("{words} {}", effect_short(*p, by_task(*task))))
                .collect::<Vec<_>>()
                .join(", "),
        };
        let window = catalog::models().iter().filter(|m| m.provider == *p).map(|m| m.context_tokens).max();
        let window = window.map(|w| format!("  (context up to {})", kael_shared::domain::wording::human_count(w))).unwrap_or_default();
        lines.push(format!("    {:<9} {shown}{window}", p.as_str()));
    }
    lines.join("\n")
}

/// The `/persistent` line: whether Codex's persistent mode is on and what that means. It is
/// a Codex reasoning effort that replaces the `/effort` level on Codex turns only.
pub fn persistent_text(on: bool) -> String {
    let hours = kael_backend::PERSISTENT_TURN_BUDGET.as_secs() / 3600;
    if on {
        format!("  persistent: on  (Codex turns may work for up to {hours} hours and replace /effort's level; other providers are unaffected)")
    } else {
        "  persistent: off  (Codex answers each turn as usual; /persistent on lets it work for hours)".to_string()
    }
}

/// One kind of work per level, in the words the `/effort` screen shows for `auto`.
const AUTO_EXAMPLES: [(&str, TaskType); 3] = [("quick edits", TaskType::SimpleEdit), ("features", TaskType::Feature), ("hard bugs and reviews", TaskType::HardDebug)];

fn effect_short(provider: ProviderId, effort: Effort) -> String {
    match provider {
        ProviderId::Claude => format!("{}K", effort.thinking_tokens().div_ceil(1000)),
        ProviderId::DeepSeek => effort.deepseek_name().to_string(),
        _ => effort.name().to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_every_spelling_and_rejects_the_rest() {
        assert_eq!("auto".parse(), Ok(EffortSetting::Auto));
        assert_eq!("HIGH".parse(), Ok(EffortSetting::Fixed(Effort::High)));
        assert_eq!("low".parse(), Ok(EffortSetting::Fixed(Effort::Low)));
        assert!("max".parse::<EffortSetting>().is_err());
    }

    fn judged(tier: Tier, task: TaskType) -> EffortFacts {
        EffortFacts { task: Some(task), ..EffortFacts::of_tier(tier) }
    }

    #[test]
    fn auto_is_the_setting_a_new_install_starts_with() {
        assert_eq!(EffortSetting::default(), EffortSetting::Auto);
        assert_eq!("default".parse(), Ok(EffortSetting::Default), "and `/effort default` turns it off");
    }

    #[test]
    fn auto_follows_the_work_not_the_model() {
        let auto = |facts: EffortFacts| EffortSetting::Auto.resolve(&facts);
        assert_eq!(auto(judged(Tier::Top, TaskType::SimpleEdit)), Some(Effort::Low), "a quick edit thinks little even on a top model");
        assert_eq!(auto(judged(Tier::Top, TaskType::Feature)), Some(Effort::Medium));
        assert_eq!(auto(judged(Tier::Everyday, TaskType::HardDebug)), Some(Effort::High), "a hard bug thinks hard even on an everyday model");
        assert_eq!(auto(judged(Tier::Light, TaskType::Security)), Some(Effort::High));
        for task in [TaskType::Docs, TaskType::CurrentInfo] {
            assert_eq!(auto(judged(Tier::Everyday, task)), Some(Effort::Low), "{task}");
        }
        for task in [TaskType::Frontend, TaskType::Explain, TaskType::Unclear] {
            assert_eq!(auto(judged(Tier::Everyday, task)), Some(Effort::Medium), "{task}");
        }
        assert_eq!(auto(EffortFacts { very_hard: true, ..judged(Tier::Everyday, TaskType::Docs) }), Some(Effort::High), "very hard wins over the kind of work");
    }

    #[test]
    fn a_turn_nothing_judged_follows_the_tier() {
        let auto = |tier| EffortSetting::Auto.resolve(&EffortFacts::of_tier(tier));
        assert_eq!((auto(Tier::Light), auto(Tier::Everyday), auto(Tier::Top)), (Some(Effort::Low), Some(Effort::Medium), Some(Effort::High)));
    }

    #[test]
    fn a_plain_follow_up_keeps_the_level_of_the_turn_it_continues() {
        let go_on = |previous| automatic(&EffortFacts { follow_up: true, previous, ..judged(Tier::Everyday, TaskType::Unclear) });
        assert_eq!(go_on(Some(Effort::High)), Effort::High, "\"go on\" after a hard debugging turn stays high");
        assert_eq!(go_on(Some(Effort::Low)), Effort::Low);
        assert_eq!(go_on(None), Effort::Medium, "nothing to continue: the kind of work decides");
        let new_work = EffortFacts { previous: Some(Effort::High), ..judged(Tier::Everyday, TaskType::Docs) };
        assert_eq!(automatic(&new_work), Effort::Low, "only a follow-up inherits");
    }

    #[test]
    fn a_lift_raises_the_level_and_stops_at_high() {
        let lifted = |lift, task| automatic(&EffortFacts { lift, ..judged(Tier::Everyday, task) });
        assert_eq!(lifted(1, TaskType::SimpleEdit), Effort::Medium);
        assert_eq!(lifted(1, TaskType::Feature), Effort::High);
        assert_eq!(lifted(2, TaskType::SimpleEdit), Effort::High);
        assert_eq!(lifted(2, TaskType::HardDebug), Effort::High, "never past high");
        assert_eq!(automatic(&EffortFacts { previous: Some(Effort::Medium), lift: 1, ..judged(Tier::Everyday, TaskType::SimpleEdit) }), Effort::High, "a correction raises the previous effort even when the new task label is easier");
    }

    #[test]
    fn a_model_standing_in_for_a_stronger_one_goes_to_high_and_one_moved_up_gets_a_level_more() {
        use kael_routing::domain::decide::Adjustment;
        let with = |adjustment, task| automatic(&EffortFacts { lift: lift_for(adjustment), ..judged(Tier::Everyday, task) });
        assert_eq!(with(Adjustment::UpgradeWaiting, TaskType::SimpleEdit), Effort::High);
        assert_eq!(with(Adjustment::MovedUp, TaskType::SimpleEdit), Effort::Medium);
        assert_eq!(with(Adjustment::MovedUp, TaskType::Feature), Effort::High);
        assert_eq!(with(Adjustment::None, TaskType::Feature), Effort::Medium);
    }

    #[test]
    fn a_fixed_level_and_default_ignore_the_work() {
        let hard = EffortFacts { very_hard: true, lift: 2, ..judged(Tier::Top, TaskType::HardDebug) };
        assert_eq!(EffortSetting::Fixed(Effort::Low).resolve(&hard), Some(Effort::Low));
        assert_eq!(EffortSetting::Default.resolve(&hard), None, "default passes nothing");
    }

    #[test]
    fn budgets_grow_with_effort() {
        let b: Vec<u32> = Effort::ALL.iter().map(|e| e.thinking_tokens()).collect();
        assert!(b.windows(2).all(|w| w[0] < w[1]));
    }

    #[test]
    fn the_screen_says_what_each_provider_does() {
        let text = effort_text(EffortSetting::Fixed(Effort::High), None, &[ProviderId::Claude, ProviderId::Codex, ProviderId::Gemini]);
        assert!(text.contains("effort: high") && text.contains("thinking budget 31999 tokens"), "{text}");
        assert!(text.contains("reasoning effort high") && text.contains("thinking level high when agy offers one"), "{text}");
        let auto = effort_text(EffortSetting::Auto, Some(Effort::High), &[ProviderId::Claude]);
        assert!(auto.contains("quick edits 4K") && auto.contains("features 10K") && auto.contains("hard bugs and reviews 32K"), "{auto}");
        assert!(auto.contains("effort: auto  (last turn: high)"), "{auto}");
    }

    #[test]
    fn the_persistent_line_says_the_budget_and_that_only_codex_changes() {
        let on = persistent_text(true);
        assert!(on.contains("persistent: on") && on.contains("24 hours") && on.contains("Codex"), "{on}");
        assert!(persistent_text(false).contains("persistent: off"));
    }

    #[test]
    fn grok_follows_the_effort() {
        let text = effort_text(EffortSetting::Fixed(Effort::Low), Some(Effort::High), &[ProviderId::Grok]);
        assert!(text.contains("reasoning effort low") && !text.contains("no effort control"), "{text}");
        assert!(!text.contains("last turn"), "a fixed level needs no reminder: {text}");
        let auto = effort_text(EffortSetting::Auto, None, &[ProviderId::Grok]);
        assert!(auto.contains("quick edits low") && auto.contains("hard bugs and reviews high"), "{auto}");
    }
}
