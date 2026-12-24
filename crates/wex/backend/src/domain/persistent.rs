//! Persistent mode: a model keeps working on one request for hours, sometimes more than a
//! day, instead of answering within minutes. Codex has it (`model_reasoning_effort =
//! "persistent"`, with GPT-6.3 Astra); no other provider's CLI does yet.
//!
//! A persistent turn can go quiet for a long time while the model waits on a long command or
//! on its clock, so the idle watchdog that catches a hung CLI must not cut it off.

use std::time::Duration;

/// How long one persistent turn may run. OpenAI's persistent reasoning takes a 24-hour
/// deadline, the only value it supports, and Codex ends the turn itself once it passes.
pub const PERSISTENT_TURN_BUDGET: Duration = Duration::from_secs(24 * 60 * 60);

/// The longest silence a turn may have before it counts as stalled: `usual` (the idle
/// timeout) for an ordinary turn, and the whole [`PERSISTENT_TURN_BUDGET`] for a persistent
/// one, unless `usual` is longer still.
pub fn longest_silence(usual: Duration, persistent: bool) -> Duration {
    if persistent {
        usual.max(PERSISTENT_TURN_BUDGET)
    } else {
        usual
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_ordinary_turn_keeps_the_idle_timeout() {
        assert_eq!(longest_silence(Duration::from_secs(900), false), Duration::from_secs(900));
    }

    #[test]
    fn a_persistent_turn_may_stay_quiet_for_its_whole_budget() {
        assert_eq!(longest_silence(Duration::from_secs(900), true), PERSISTENT_TURN_BUDGET);
        let longer = PERSISTENT_TURN_BUDGET * 2;
        assert_eq!(longest_silence(longer, true), longer, "a longer idle timeout still wins");
    }
}
