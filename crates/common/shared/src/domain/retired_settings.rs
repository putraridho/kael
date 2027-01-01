//! Settings Kael once read and no longer does, with what replaces each, so a file or
//! shell that still sets one is told rather than quietly ignored.

use crate::domain::kbd::{text, word};

/// Each retired name and what to use instead.
pub const RETIRED_SETTINGS: [(&str, &str); 5] = [
    ("JEV_PROVIDERS", "/provider on|off in a session, which is kept"),
    ("JEV_ORCHESTRATE", "/agents on|off in a session, which is kept"),
    ("JEV_VERIFY", "/verify off|auto|<command> in a session, which is kept"),
    ("CODE_PERMISSION_MODE", text!("/mode or ", word::SHIFT_TAB, " in a session, which is kept, or --mode")),
    ("JEV_ALLOW_CREDITS", "nothing: Fable is used on a Claude Max or Ultra plan, which include it"),
];

/// What replaces `key`, when it is a retired setting.
pub fn replacement(key: &str) -> Option<&'static str> {
    RETIRED_SETTINGS.iter().find(|(name, _)| *name == key).map(|(_, instead)| *instead)
}

/// The retired settings `is_set` reports as set, with what replaces each, in list order.
pub fn still_set(is_set: impl Fn(&str) -> bool) -> Vec<(&'static str, &'static str)> {
    RETIRED_SETTINGS.iter().copied().filter(|(name, _)| is_set(name)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_retired_name_has_a_replacement_and_others_have_none() {
        assert!(replacement("JEV_PROVIDERS").is_some_and(|r| r.contains("/provider")));
        assert!(replacement("JEV_ALLOW_CREDITS").is_some_and(|r| r.contains("Max or Ultra")));
        assert_eq!(replacement("JEV_BELL"), None);
    }

    #[test]
    fn still_set_keeps_the_list_order() {
        let set = still_set(|name| matches!(name, "JEV_VERIFY" | "JEV_PROVIDERS"));
        assert_eq!(set.iter().map(|(name, _)| *name).collect::<Vec<_>>(), ["JEV_PROVIDERS", "JEV_VERIFY"]);
        assert!(still_set(|_| false).is_empty());
    }
}
