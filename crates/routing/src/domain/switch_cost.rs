//! Cache economics in relative cost units, using the measured Claude Code rates from the
//! routing experiment, not a claim about today's API price. Unknown pairs keep MAX_HOLD.

use kael_catalog::domain::model_table::{ModelSpec, MODEL_MID, MODEL_STRONG};
use kael_shared::ProviderId;
use super::warm_cache::WarmCache;
use kael_judgment::domain::thresholds::MAX_HOLD;

/// The Opus and Sonnet versions routed side by side. 5.6 kept 5.5's prices, so every pair of
/// them has the same 2x ratio.
const OPUS: [&str; 2] = [MODEL_STRONG, "claude-opus-5-5"];
const SONNET: [&str; 2] = [MODEL_MID, "claude-sonnet-5-5"];

/// Break-even easier turns: rebuilding costs cached tokens at the lower model's write
/// price, less the read it replaces. Holding pays a premium on eight cached reads, 14k
/// fresh input tokens and 2k output tokens per turn. These are explicit priors until more
/// per-request measurements exist. A 2x price ratio replaces the old 5x assumption.
pub fn break_even(tokens: u64, ratio: f64) -> Option<f64> {
    if tokens == 0 || !ratio.is_finite() || ratio <= 1.0 { return None; }
    let context = tokens as f64;
    let rebuild = context * (4.02 - 0.117);
    let premium = (ratio - 1.0) * (8.0 * context * 0.117 + 14_000.0 * 4.02 + 2_000.0 * 10.0);
    Some(rebuild / premium)
}

/// The easier turn on which to step down. Only the measured Opus/Sonnet pairs use these
/// economics. A known cold cache buys no hold; an absent measurement keeps the prior.
pub fn downgrade_after(warm: Option<&WarmCache>, current: &ModelSpec, target: &ModelSpec, now_ms: u64) -> u32 {
    let Some(warm) = warm.filter(|w| w.is_of(current.provider, current.id)) else { return MAX_HOLD };
    if !warm.is_warm(now_ms) || warm.unreliable() || warm.tokens == 0 { return 1; }
    if current.provider == ProviderId::Claude && OPUS.contains(&current.id) && target.provider == ProviderId::Claude && SONNET.contains(&target.id) {
        return break_even(warm.tokens, 2.0).map_or(MAX_HOLD, |turns| turns.ceil().clamp(1.0, 6.0) as u32);
    }
    MAX_HOLD
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_twofold_premium_justifies_a_longer_hold_than_fivefold() {
        assert!(break_even(150_000, 2.0).unwrap() > break_even(150_000, 5.0).unwrap());
        assert!(break_even(270_000, 2.0).unwrap() > break_even(14_000, 2.0).unwrap());
        assert_eq!(break_even(0, 2.0), None);
        assert_eq!(break_even(1, f64::NAN), None);
    }
}
