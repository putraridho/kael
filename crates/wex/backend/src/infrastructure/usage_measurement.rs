use serde_json::Value;

use crate::{Measurement, Usage};

/// What two requests of one turn used together. The context is the later one's, or the earlier's
/// when that says nothing. When one of them was not reported the sum is not either: half of it
/// would understate the turn.
pub(super) fn add(earlier: Usage, later: Usage) -> Usage {
    let both = |a: Option<u32>, b: Option<u32>| a.or(b).map(|_| a.unwrap_or(0).saturating_add(b.unwrap_or(0)));
    let reported = earlier.measurement == Measurement::Reported && later.measurement == Measurement::Reported;
    Usage {
        measurement: if reported { Measurement::Reported } else { Measurement::Unavailable },
        input_tokens: earlier.input_tokens.saturating_add(later.input_tokens),
        cached_input_tokens: earlier.cached_input_tokens.saturating_add(later.cached_input_tokens),
        output_tokens: earlier.output_tokens.saturating_add(later.output_tokens),
        context_tokens: later.context_tokens.or(earlier.context_tokens),
        cache_written_tokens: both(earlier.cache_written_tokens, later.cache_written_tokens),
        cache_written_1h_tokens: both(earlier.cache_written_1h_tokens, later.cache_written_1h_tokens),
        window_tokens: later.window_tokens.or(earlier.window_tokens),
    }
}

pub(super) fn measurement_of(usage: &Value) -> Measurement {
    if ["input_tokens", "output_tokens"].iter().all(|key| usage[*key].as_u64().is_some()) {
        Measurement::Reported
    } else {
        Measurement::Unavailable
    }
}

#[cfg(test)]
pub(super) fn test_cases() -> Vec<(Option<Value>, Measurement)> {
    use serde_json::json;

    vec![
        (None, Measurement::Unavailable),
        (Some(Value::Null), Measurement::Unavailable),
        (Some(json!({})), Measurement::Unavailable),
        (Some(json!({"input_tokens":0})), Measurement::Unavailable),
        (Some(json!({"output_tokens":0})), Measurement::Unavailable),
        (Some(json!({"input_tokens":null,"output_tokens":0})), Measurement::Unavailable),
        (Some(json!({"input_tokens":0,"output_tokens":null})), Measurement::Unavailable),
        (Some(json!({"input_tokens":"0","output_tokens":0})), Measurement::Unavailable),
        (Some(json!({"input_tokens":0,"output_tokens":"0"})), Measurement::Unavailable),
        (Some(json!({"input_tokens":-1,"output_tokens":0})), Measurement::Unavailable),
        (Some(json!({"input_tokens":0,"output_tokens":-1})), Measurement::Unavailable),
        (Some(json!({"input_tokens":0.0,"output_tokens":0})), Measurement::Unavailable),
        (Some(json!({"input_tokens":0,"output_tokens":0.0})), Measurement::Unavailable),
        (Some(json!({"input_tokens":0,"output_tokens":0})), Measurement::Reported),
    ]
}
