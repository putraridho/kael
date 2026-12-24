//! The Jitera AI Controller can serve a different model than the one Kael asked for, and
//! says so in the reply: `AI Controller switched to **<served>** (requested <requested>).`
//! This reads that notice, so Kael can show the model that really answered and stop
//! routing the next turns to a backend that ignores the model it was given.

/// A model the backend served instead of the one requested.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelSwap {
    pub served: String,
    pub requested: String,
}

/// The marker the controller's notice always opens with, as rendered into the answer.
const MARK: &str = "AI Controller switched to **";

/// Find the controller's switch notice in a chunk of answer text and read both names.
/// Tolerant of the markdown it is wrapped in (backticks around either name).
pub fn parse_model_swap(text: &str) -> Option<ModelSwap> {
    let rest = text.find(MARK).map(|i| &text[i + MARK.len()..])?;
    let (served, after) = rest.split_once("**")?;
    let requested = after.find("(requested ").map(|i| &after[i + "(requested ".len()..])?;
    let requested = requested.split_once(')').map(|(r, _)| r)?;
    let clean = |s: &str| s.trim().trim_matches('`').trim().to_string();
    let (served, requested) = (clean(served), clean(requested));
    if served.is_empty() || requested.is_empty() {
        return None;
    }
    Some(ModelSwap { served, requested })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_served_and_requested_models() {
        let swap = parse_model_swap("AI Controller switched to **gpt-6-luna** (requested gpt-6.1-sol).").unwrap();
        assert_eq!(swap, ModelSwap { served: "gpt-6-luna".into(), requested: "gpt-6.1-sol".into() });
    }

    #[test]
    fn finds_the_notice_inside_a_longer_reply() {
        let text = "Here is the fix.\n\nAI Controller switched to **gpt-6-luna** (requested gpt-6.1-sol).\n\nThe patch follows.";
        let swap = parse_model_swap(text).unwrap();
        assert_eq!(swap.served, "gpt-6-luna");
        assert_eq!(swap.requested, "gpt-6.1-sol");
    }

    #[test]
    fn tolerates_backticks_around_either_name() {
        let swap = parse_model_swap("AI Controller switched to **`gpt-6-luna`** (requested `gpt-6.1-sol`).").unwrap();
        assert_eq!(swap.served, "gpt-6-luna");
        assert_eq!(swap.requested, "gpt-6.1-sol");
    }

    #[test]
    fn no_notice_is_no_swap() {
        assert_eq!(parse_model_swap("just an answer"), None);
        assert_eq!(parse_model_swap(""), None);
    }

    #[test]
    fn a_notice_without_a_requested_model_is_not_a_swap() {
        assert_eq!(parse_model_swap("AI Controller switched to **gpt-6-luna**."), None);
    }
}
