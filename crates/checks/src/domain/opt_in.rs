//! Which shipped checks a project keeps: the names listed in its `.kael/checks` file (one per
//! line, `#` starts a comment), which `/init` writes. A project from before the rename keeps
//! its `.jev/checks`.

use crate::domain::builtin::Builtin;

/// The file, relative to the project, that lists the checks it keeps.
pub const FILE: &str = ".kael/checks";
/// The same file in a project from before the rename to Kael, still read there.
pub const OLD_FILE: &str = ".jev/checks";

/// The file's text when `/init` writes it: every shipped check.
pub fn initial_text() -> String {
    let names: String = Builtin::ALL.iter().map(|c| format!("{}\n", c.name())).collect();
    format!("# The checks Kael ships that this project keeps: `kael check <name>`, run by workers and /project check.\n{names}")
}

/// The checks `text` lists; unknown names are skipped.
pub fn listed(text: &str) -> Vec<Builtin> {
    text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')).filter_map(Builtin::parse).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_initial_file_lists_every_check() {
        assert_eq!(listed(&initial_text()), Builtin::ALL);
    }

    #[test]
    fn comments_blank_lines_and_unknown_names_are_skipped() {
        assert_eq!(listed("# x\n\n  feature_map \nspelling\n"), [Builtin::FeatureMap]);
    }
}
