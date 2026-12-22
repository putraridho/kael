use super::*;

#[test]
fn oathbreaker_tool_count_rejection_skips_the_provider_for_the_turn() {
    let oathbreaker = ClaudeBackend { provider: ProviderId::Oathbreaker, ..backend() };
    let message = "API Error: 400 Provide between 1 and 128 function tools.";
    assert_eq!(oathbreaker.classify_error(message), ErrorKind::Unsupported);

    let claude = backend();
    assert_eq!(claude.classify_error(message), ErrorKind::Other);
}

#[test]
fn oathbreaker_other_errors_keep_the_shared_classification() {
    let oathbreaker = ClaudeBackend { provider: ProviderId::Oathbreaker, ..backend() };
    assert_eq!(oathbreaker.classify_error("HTTP 429 Too Many Requests"), ErrorKind::Quota { resets_at: None });
}
