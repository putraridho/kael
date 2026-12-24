//! The kael-orchestrate brief a mod attaches to a prompt that triggered orchestration.
//! The gateway only reads it; it never edits the request.

/// The tag of the context block the kael-orchestrate mod attaches to a prompt that triggered
/// orchestration, then the tag the jev-orchestrate mod of older installs uses.
pub const ORCH_TAGS: [&str; 2] = ["kael-orchestrate", "jev-orchestrate"];

/// Whether `text` holds the start of an orchestration brief, under either tag.
pub fn has_orchestrate_block(text: &str) -> bool {
    ORCH_TAGS.iter().any(|tag| text.contains(&format!("<{tag}>")))
}

/// The prompt without the orchestration brief, for the decision log.
pub fn strip_orchestrate_block(prompt: &str) -> String {
    for tag in ORCH_TAGS {
        let (open, close) = (format!("<{tag}>"), format!("</{tag}>"));
        if let Some(i) = prompt.find(&open) {
            let end = prompt[i..].find(&close).map(|e| i + e + close.len()).unwrap_or(prompt.len());
            return format!("{}{}", &prompt[..i], &prompt[end..]).trim().to_string();
        }
    }
    prompt.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_brief_is_left_out_of_the_logged_prompt() {
        assert_eq!(strip_orchestrate_block("build X\n<kael-orchestrate>plan</kael-orchestrate>"), "build X");
        assert_eq!(strip_orchestrate_block("build X\n<jev-orchestrate>plan</jev-orchestrate>"), "build X", "an older mod's brief");
        assert_eq!(strip_orchestrate_block("build X"), "build X");
        assert!(has_orchestrate_block("x <kael-orchestrate>") && has_orchestrate_block("x <jev-orchestrate>") && !has_orchestrate_block("x"));
    }
}
