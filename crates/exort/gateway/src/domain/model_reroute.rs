//! Which model a routed request moves to when the model the gateway chose cannot serve it.
//!
//! Only before anything is streamed: the request reached Anthropic, was refused as a whole
//! and did no work, so sending it to another model repeats nothing. Claude Code runs every
//! tool itself, so no side effect happens on this side of the gateway.

use kael_catalog::domain::model_table::{MODEL_CHEAP, MODEL_MID, MODEL_STRONG};

use super::haiku_adaptation::haiku_declined;

/// The model cannot serve right now and another one may: a rate limit on this model (429),
/// a server error or an overload (500, 502, 503, 504, 529).
pub fn model_unavailable(status: u16) -> bool {
    matches!(status, 429 | 500 | 502 | 503 | 504 | 529)
}

/// The model to send a request to after `model` answered `status`, once per request.
/// Haiku moves to Sonnet as before, now also when it is overloaded; a main turn on Sonnet
/// moves to Opus and one on Opus to Sonnet. A one-shot auxiliary request (a title, a
/// summary) never moves up to Opus.
pub fn reroute_to(model: &str, status: u16, auxiliary: bool) -> Option<&'static str> {
    let to = match model {
        MODEL_CHEAP if haiku_declined(status) || model_unavailable(status) => MODEL_MID,
        MODEL_MID if !auxiliary && model_unavailable(status) => MODEL_STRONG,
        MODEL_STRONG if model_unavailable(status) => MODEL_MID,
        _ => return None,
    };
    Some(to)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn haiku_still_falls_back_to_sonnet_and_now_on_overload_too() {
        for s in [400, 413, 422, 429, 500, 529] {
            assert_eq!(reroute_to(MODEL_CHEAP, s, true), Some(MODEL_MID), "{s}");
            assert_eq!(reroute_to(MODEL_CHEAP, s, false), Some(MODEL_MID), "{s}");
        }
        for s in [200, 401, 403, 404] {
            assert_eq!(reroute_to(MODEL_CHEAP, s, false), None, "{s}");
        }
    }

    #[test]
    fn a_main_turn_moves_between_sonnet_and_opus_when_one_cannot_serve() {
        for s in [429, 500, 502, 503, 504, 529] {
            assert_eq!(reroute_to(MODEL_MID, s, false), Some(MODEL_STRONG), "{s}");
            assert_eq!(reroute_to(MODEL_STRONG, s, false), Some(MODEL_MID), "{s}");
        }
        for s in [200, 400, 401, 403, 404, 413] {
            assert_eq!(reroute_to(MODEL_MID, s, false), None, "a request error would fail on any model: {s}");
            assert_eq!(reroute_to(MODEL_STRONG, s, false), None, "{s}");
        }
    }

    #[test]
    fn auxiliary_requests_never_move_up_to_opus_and_other_models_stay() {
        assert_eq!(reroute_to(MODEL_MID, 429, true), None);
        assert_eq!(reroute_to("claude-some-other", 529, false), None);
    }
}
