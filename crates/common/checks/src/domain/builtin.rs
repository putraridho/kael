//! The checks Kael ships, by name.

/// A check Kael ships: `kael check <name> [args]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Builtin {
    /// `comments [--count|--max N|--dry-run|--fix] [root]`: no non-doc `//` comments.
    Comments,
    /// `feature-map [dir]`: the feature map matches its source.
    FeatureMap,
    /// `diff-slop [dir]`: scan `git diff HEAD` for slop tells, test weakening, and duplicate helpers.
    DiffSlop,
}

impl Builtin {
    pub const ALL: [Builtin; 3] = [Builtin::Comments, Builtin::FeatureMap, Builtin::DiffSlop];

    /// The name on the command line.
    pub fn name(self) -> &'static str {
        match self {
            Builtin::Comments => "comments",
            Builtin::FeatureMap => "feature-map",
            Builtin::DiffSlop => "diff-slop",
        }
    }

    /// The check a command-line name means (`feature_map` too, as `/project check` spells it).
    pub fn parse(name: &str) -> Option<Builtin> {
        match name {
            "comments" => Some(Builtin::Comments),
            "feature-map" | "feature_map" => Some(Builtin::FeatureMap),
            "diff-slop" | "diff_slop" => Some(Builtin::DiffSlop),
            _ => None,
        }
    }
}
