//! Commands Kael no longer has: what to say to a person who still types one. A custom command
//! of the same name (`.kael/commands/commit.md`) runs instead, like any other.

/// Each removed command and what does its job now.
const RETIRED: [(&str, &str); 3] = [
    ("/commit", "ask for it in a message, like \"commit this\""),
    ("/pr", "ask for it in a message, like \"open a pull request\""),
    ("/budget", "Kael no longer caps spending, so set a limit with your API provider; /cost shows what this session used"),
];

/// What to do instead of the removed command `typed`; `None` for any other word.
pub fn instead_of(typed: &str) -> Option<&'static str> {
    RETIRED.iter().find(|(name, _)| typed.eq_ignore_ascii_case(name)).map(|(_, instead)| *instead)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::{parse, Command};

    #[test]
    fn a_removed_command_says_what_does_its_job_and_other_words_do_not() {
        for typed in ["/commit", "/PR", "/budget"] {
            assert!(instead_of(typed).is_some(), "{typed}");
        }
        for typed in ["/commits", "/p", "commit", "/cost", ""] {
            assert_eq!(instead_of(typed), None, "{typed}");
        }
    }

    #[test]
    fn a_removed_command_is_no_command_any_more_so_a_custom_one_can_take_its_name() {
        for (name, _) in RETIRED {
            assert!(matches!(parse(&format!("{name} now")), Command::Unknown { typed, args, .. } if typed == name && args == "now"), "{name}");
        }
    }
}
