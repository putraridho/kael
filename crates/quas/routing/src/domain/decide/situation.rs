//! Situations a turn can be in beyond its task type: a video attached, or reading over a long
//! context. Which models are best placed for them is measured evidence (LVBench and native
//! video input; GraphWalks), ranked by the catalog; this module only tells when one applies.

use kael_catalog::domain::evidence::Situation;
use kael_catalog::domain::model_table::TaskType;

/// Session context, in tokens, from which a reading turn counts as long-context work.
pub const LONG_CONTEXT_TOKENS: u64 = 200_000;

/// File extensions read as video.
const VIDEO_EXTENSIONS: [&str; 8] = ["mp4", "mov", "webm", "mkv", "avi", "m4v", "mpeg", "mpg"];

/// The prompt names a video file (a dropped or attached path ending in a video extension).
pub fn mentions_video(prompt: &str) -> bool {
    prompt.split_whitespace().any(|word| {
        let word = word.trim_matches(|c: char| matches!(c, '"' | '\'' | '`' | '(' | ')' | '[' | ']' | ',' | ';'));
        let Some((stem, ext)) = word.rsplit_once('.') else { return false };
        !stem.is_empty() && VIDEO_EXTENSIONS.iter().any(|v| ext.eq_ignore_ascii_case(v))
    })
}

/// Kinds of work that mostly read, where reading a long context well matters.
fn reads(task: TaskType) -> bool {
    matches!(task, TaskType::Review | TaskType::Explain | TaskType::CurrentInfo | TaskType::Docs | TaskType::Unclear)
}

/// The situation this turn is in, if any: a video wins over a long context.
pub fn situation(task: TaskType, context_tokens: u64, video: bool) -> Option<Situation> {
    if video {
        Some(Situation::Video)
    } else if reads(task) && context_tokens >= LONG_CONTEXT_TOKENS {
        Some(Situation::LongContext)
    } else {
        None
    }
}
