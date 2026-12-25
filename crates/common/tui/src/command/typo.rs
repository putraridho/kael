//! The spelling helper behind the parser: "did you mean" for a mistyped command.

use crate::render as uifmt;

/// Levenshtein distance between two short words, in characters.
pub fn edit_distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut row: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut diag = row[0];
        row[0] = i + 1;
        for (j, cb) in b.iter().enumerate() {
            let above = row[j + 1];
            row[j + 1] = (diag + usize::from(ca != *cb)).min(above + 1).min(row[j] + 1);
            diag = above;
        }
    }
    row[b.len()]
}

/// The command a mistyped one most likely meant: one that starts with what was typed
/// (`/mod` is `/model`), else the nearest by edit distance when it is close enough to be
/// a typo and not a different word (`/provders` is `/providers`, `/xyz` is nothing). An old name
/// that still works counts too, as the command it opens now (`/memry` is `/init`).
pub fn closest_command(typed: &str) -> Option<&'static str> {
    let typed = typed.to_ascii_lowercase();
    let names = uifmt::command_names();
    if typed.len() > 2 {
        if let Some(prefixed) = names.iter().find(|n| n.starts_with(&typed)) {
            return Some(prefixed);
        }
    }
    if let Some(now) = super::retired::now_called(&typed) {
        return Some(now);
    }
    names
        .into_iter()
        .map(|n| (n, n))
        .chain(super::retired::old_names())
        .map(|(name, now)| (edit_distance(&typed, name), now))
        .filter(|(d, _)| *d <= 2 && *d < typed.chars().count())
        .min_by_key(|(d, _)| *d)
        .map(|(_, n)| n)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edit_distance_counts_single_character_edits() {
        assert_eq!(edit_distance("", ""), 0);
        assert_eq!(edit_distance("abc", "abc"), 0);
        assert_eq!(edit_distance("", "abc"), 3);
        assert_eq!(edit_distance("kitten", "sitting"), 3);
        assert_eq!(edit_distance("/provders", "/providers"), 1);
        assert_eq!(edit_distance("/hlep", "/help"), 2);
    }

    #[test]
    fn the_closest_command_is_a_prefix_or_a_near_typo_and_never_a_stretch() {
        for (typed, want) in [
            ("/mod", Some("/model")),
            ("/prov", Some("/provider")),
            ("/provders", Some("/providers")),
            ("/hlep", Some("/help")),
            ("/dif", Some("/diff")),
            ("/staus", Some("/status")),
            ("/Model", Some("/model")),
            ("/work", Some("/agents")),
            ("/orch", Some("/agents")),
            ("/wrkers", Some("/agents")),
            ("/memry", Some("/init")),
            ("/memroy", Some("/init")),
            ("/xyzzy", None),
            ("/", None),
            ("/q", None),
        ] {
            assert_eq!(closest_command(typed), want, "{typed}");
        }
    }
}
