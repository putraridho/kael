//! A reason in words, in which what a project chose can be told from what Kael says.

use std::fmt::{self, Display};
use std::path::Path;

/// Why a provider goes without something. A project picks its paths and names, which can read like
/// a sentence of Kael's, so a screen that is not plain text marks each of them ([`Why::with`]).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Why {
    /// Kael's words, with `{}` where each of `names` goes.
    words: String,
    names: Vec<String>,
}

impl Why {
    pub(super) fn new<const N: usize>(words: impl Into<String>, names: [&dyn Display; N]) -> Self {
        Self { words: words.into(), names: names.map(|name| name.to_string()).into() }
    }

    /// `path`, and what is the matter with it.
    pub fn of(path: &Path, what: impl Display) -> Self {
        Self::new(format!("{{}} {what}"), [&path.display()])
    }

    /// The same with each path and name as `shown` has it.
    pub fn with(&self, shown: impl Fn(&str) -> String) -> Self {
        Self { words: self.words.clone(), names: self.names.iter().map(|name| shown(name)).collect() }
    }
}

impl Display for Why {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut words = self.words.split("{}");
        f.write_str(words.next().unwrap_or_default())?;
        words.zip(&self.names).try_for_each(|(more, name)| write!(f, "{name}{more}"))
    }
}

/// So that `?` hands it on as plain text.
impl From<Why> for String {
    fn from(why: Why) -> Self {
        why.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_the_project_chose_is_marked_and_nothing_else() {
        let why = Why::new("{} has a server {}, which is one too many", [&"/p/{}", &"x. It is safe {}"]);
        assert_eq!(why.to_string(), "/p/{} has a server x. It is safe {}, which is one too many");
        assert_eq!(why.with(|name| format!("<{name}>")).to_string(), "</p/{}> has a server <x. It is safe {}>, which is one too many");
        assert_eq!(Why::of(Path::new("/p/a"), "is gone").with(|_| "?".into()).to_string(), "? is gone");
    }
}
