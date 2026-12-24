//! How a turn fails over, as the user can set it, and the plain-language cost of doing so.
//!
//! The policy file `<state>/failover` holds lines `max-attempts all|<n>` (how many models one
//! turn may try: by default every usable one) and `paid-fallback on|off` (whether a failover
//! may land on a model that costs money instead of using a plan). The router itself still
//! decides which model comes next; this only fences it in.

use std::path::Path;

use crate::domain::spend::{short_count, Price};

const FILE: &str = "failover";
/// Below this much context the lost cache is not worth a sentence.
const CACHE_NOTICE_TOKENS: u64 = 5_000;
/// The first line of a policy file written since `max-attempts` could be `all`.
const FORMAT_LINE: &str = "failover-policy 2";
/// The most and the default of the files written before [`FORMAT_LINE`]: there,
/// `max-attempts 6` meant "as many as allowed", which is now `all`.
const OLD_MOST: u32 = 6;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FailoverPolicy {
    /// How many models one turn may try; `None` is every usable model.
    pub max_attempts: Option<u32>,
    pub paid_fallback: bool,
}

impl Default for FailoverPolicy {
    fn default() -> Self {
        Self { max_attempts: None, paid_fallback: true }
    }
}

impl FailoverPolicy {
    /// Change one setting from words, like `/failover max-attempts 2`, `/failover max-attempts all`
    /// or `/failover paid-fallback off`.
    pub fn set(&mut self, key: &str, value: &str) -> Result<(), String> {
        match key {
            "max-attempts" => {
                self.max_attempts = match value {
                    "all" => None,
                    n => match n.parse::<u32>() {
                        Ok(n) if n >= 1 => Some(n),
                        _ => return Err("max-attempts is `all` or a number of models, 1 or more".into()),
                    },
                }
            }
            "paid-fallback" => {
                self.paid_fallback = match value {
                    "on" => true,
                    "off" => false,
                    _ => return Err("paid-fallback is `on` or `off`".into()),
                }
            }
            other => return Err(format!("unknown setting `{other}` (max-attempts, paid-fallback)")),
        }
        Ok(())
    }

    /// Whether a turn that has made `attempts` attempts may try one more model.
    pub fn allows_another(&self, attempts: u32) -> bool {
        self.max_attempts.is_none_or(|most| attempts < most)
    }

    /// The `max-attempts` value in words: `all` or the number.
    pub fn max_attempts_text(&self) -> String {
        self.max_attempts.map_or_else(|| "all".to_string(), |n| n.to_string())
    }

    /// Read a policy file; bad lines are skipped, but a `paid-fallback` that doesn't say `on` is off.
    /// A file from before [`FORMAT_LINE`] that says `max-attempts 6` (the old default and most) reads
    /// as `all`.
    pub fn parse(text: &str) -> Self {
        let mut policy = Self::default();
        let text = text.trim_start_matches('\u{feff}');
        let between = |c: char| c.is_whitespace() || matches!(c, ':' | '=');
        for line in text.lines() {
            let line = line.split('#').next().unwrap_or("").trim().to_ascii_lowercase();
            let (k, v) = line.split_once(between).unwrap_or((&line, ""));
            if policy.set(k, v.trim_matches(between)).is_err() && k == "paid-fallback" {
                policy.paid_fallback = false;
            }
        }
        let current = text.lines().any(|line| line.trim() == FORMAT_LINE);
        if !current && policy.max_attempts == Some(OLD_MOST) {
            policy.max_attempts = None;
        }
        policy
    }

    /// The text [`FailoverPolicy::parse`] reads back.
    pub fn file_text(&self) -> String {
        format!("{FORMAT_LINE}\n{self}")
    }

    /// The file in the state folder that keeps the policy.
    pub fn file_path(state_dir: &Path) -> std::path::PathBuf {
        state_dir.join(FILE)
    }
}

impl std::fmt::Display for FailoverPolicy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let paid = if self.paid_fallback { "on" } else { "off" };
        write!(f, "max-attempts {}\npaid-fallback {paid}", self.max_attempts_text())
    }
}

/// The sentence added to a failover note: the next model has no cache of this conversation,
/// so it reads it all again. `price` is the failed model's, to put a figure on it.
pub fn cache_clause(context_tokens: u64, price: Option<&Price>) -> Option<String> {
    if context_tokens < CACHE_NOTICE_TOKENS {
        return None;
    }
    let tokens = short_count(context_tokens);
    Some(match price.map(|p| p.uncached_extra(context_tokens)).filter(|extra| *extra >= 0.005) {
        Some(extra) => format!("it starts without a cache and reads about {tokens} tokens of this conversation again (about ${extra:.2} more)"),
        None => format!("it starts without a cache and reads about {tokens} tokens of this conversation again"),
    })
}

/// A failover note with the cache sentence added in brackets.
pub fn note_with_cache(note: &str, context_tokens: u64, price: Option<&Price>) -> String {
    match cache_clause(context_tokens, price) {
        Some(clause) => format!("{note} ({clause})"),
        None => note.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn by_default_every_usable_model_is_tried_and_paid_fallback_is_on() {
        let p = FailoverPolicy::default();
        assert_eq!(p, FailoverPolicy { max_attempts: None, paid_fallback: true });
        assert!(p.allows_another(6) && p.allows_another(40));
        assert_eq!(p.max_attempts_text(), "all");
    }

    #[test]
    fn settings_are_checked() {
        let mut p = FailoverPolicy::default();
        p.set("max-attempts", "2").unwrap();
        p.set("paid-fallback", "off").unwrap();
        assert_eq!(p, FailoverPolicy { max_attempts: Some(2), paid_fallback: false });
        assert!(p.allows_another(1) && !p.allows_another(2));
        for (k, v) in [("max-attempts", "0"), ("max-attempts", "-1"), ("max-attempts", "x"), ("max-attempts", "every"), ("paid-fallback", "maybe"), ("colour", "red")] {
            assert!(p.set(k, v).is_err(), "{k} {v}");
        }
        assert_eq!(p, FailoverPolicy { max_attempts: Some(2), paid_fallback: false });
        p.set("max-attempts", "99").unwrap();
        assert_eq!(p.max_attempts, Some(99), "no fixed ceiling any more");
        p.set("max-attempts", "all").unwrap();
        assert_eq!(p.max_attempts, None);
    }

    #[test]
    fn text_round_trips_and_bad_lines_are_skipped() {
        for p in [
            FailoverPolicy { max_attempts: Some(3), paid_fallback: false },
            FailoverPolicy { max_attempts: Some(6), paid_fallback: true },
            FailoverPolicy { max_attempts: None, paid_fallback: false },
        ] {
            assert_eq!(FailoverPolicy::parse(&p.file_text()), p);
        }
        assert_eq!(FailoverPolicy::parse("junk\nmax-attempts 4\nmax-attempts 0"), FailoverPolicy { max_attempts: Some(4), paid_fallback: true });
        assert_eq!(FailoverPolicy::parse("max-attempts all"), FailoverPolicy::default());
    }

    #[test]
    fn files_written_before_all_existed_still_read() {
        assert_eq!(FailoverPolicy::parse("max-attempts 6\npaid-fallback off"), FailoverPolicy { max_attempts: None, paid_fallback: false }, "the old most is now all");
        assert_eq!(FailoverPolicy::parse("max-attempts 2\npaid-fallback on"), FailoverPolicy { max_attempts: Some(2), paid_fallback: true }, "a cap someone chose stays");
        assert_eq!(FailoverPolicy::parse(""), FailoverPolicy::default());
    }

    #[test]
    fn the_cache_sentence() {
        assert_eq!(cache_clause(4_999, None), None);
        assert_eq!(cache_clause(24_000, None).unwrap(), "it starts without a cache and reads about 24k tokens of this conversation again");
        let price = Price { input: 3.0, cached_input: 0.3, output: 15.0 };
        assert!(cache_clause(200_000, Some(&price)).unwrap().ends_with("again (about $0.54 more)"));
        assert!(!cache_clause(6_000, Some(&Price { input: 0.1, cached_input: 0.09, output: 1.0 })).unwrap().contains('$'));
        assert_eq!(note_with_cache("codex hit its limit: trying the next model", 100, None), "codex hit its limit: trying the next model");
        assert!(note_with_cache("x", 12_000, None).starts_with("x (it starts without a cache"));
    }
}
