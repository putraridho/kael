//! DeepSeek Harness error wording on top of the shared classification rules.

use crate::{classify_common, has_any, ErrorKind};

/// dsh reports a missing API key as "no API key for provider route \"deepseek-official\" …"
/// with the code `MISSING_CREDENTIAL`; the shared rules cover the rest (a "401", "invalid api
/// key", and "unknown model …" for a model the route cannot use).
pub(super) fn classify(message: &str) -> ErrorKind {
    if let Some(kind) = classify_common(message) {
        return kind;
    }
    let lower = message.to_lowercase();
    if has_any(&lower, &["no api key", "missing_credential", "missing credential"]) {
        ErrorKind::Auth
    } else {
        crate::classify_fallback(message)
    }
}
