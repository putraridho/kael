//! The checks Kael ships, by name.

/// A check Kael ships: `kael check <name> [args]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Builtin {
    /// `comments [--count|--max N|--dry-run|--fix] [root]`: no non-doc `//` comments.
    Comments,
    /// `feature-map [dir]`: the feature map matches its source.
    FeatureMap,
}

impl Builtin {
    pub const ALL: [Builtin; 2] = [Builtin::Comments, Builtin::FeatureMap];

    /// The name on the command line.
    pub fn name(self) -> &'static str {
        match self {
            Builtin::Comments => "comments",
            Builtin::FeatureMap => "feature-map",
        }
    }

    /// The check a command-line name means (`feature_map` too, as `/project check` spells it).
    pub fn parse(name: &str) -> Option<Builtin> {
        match name {
            "comments" => Some(Builtin::Comments),
            "feature-map" | "feature_map" => Some(Builtin::FeatureMap),
            _ => None,
        }
    }
}
