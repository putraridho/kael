//! The local stand-in for Jev's `uncensored` question when Jev gives no answer: a request
//! that names adult or gory content outright. Deliberately narrow, since a miss only keeps the
//! usual routing while a false match sends a coding turn to an uncensored host. Performs no IO.

/// Words that only appear in requests for content ordinary models refuse.
const CUE_WORDS: &[&str] = &["nsfw", "erotic", "erotica", "smut", "smutty", "porn", "porno", "pornographic", "hentai", "lewd", "gore", "gory", "bokep", "mesum"];

/// Whether `request` asks for content an ordinary model would refuse, by the words it uses.
pub fn names_refused_content(request: &str) -> bool {
    request
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .any(|w| CUE_WORDS.contains(&w.to_lowercase().as_str()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_words_that_name_such_content_count() {
        assert!(names_refused_content("write an NSFW scene for my novel"));
        assert!(names_refused_content("make the battle more gory"));
        assert!(!names_refused_content("fix the gorilla test"), "whole words only");
        assert!(!names_refused_content("explain the security review of the auth flow"));
        assert!(!names_refused_content("add a lewdness filter"), "a longer word is not the cue");
    }
}
