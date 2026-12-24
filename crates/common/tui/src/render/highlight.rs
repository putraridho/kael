//! Small hand-rolled syntax colouring for fenced code blocks. It is a line scanner, not
//! a parser: it finds keywords, strings, comments and numbers, and leaves the rest
//! plain. The text of a line is never changed, only wrapped in colour, so a look with colour
//! off gives back exactly the line it was given.
//!
//! The colours are the look's roles, so code reads on a light terminal as on a dark one:
//! keywords in bold ink, strings in secondary, comments faint, the rest plain. A diff keeps
//! its meaning colours: added lines green, removed rust.

use crate::render::look::Look;
use scanner::tokenize;
use spec::spec_of;

mod scanner;
mod spec;
#[cfg(test)]
mod tests;


/// A language the highlighter knows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Lang {
    Rust,
    Python,
    JavaScript,
    Go,
    Shell,
    Json,
    Toml,
    Yaml,
    C,
    Java,
    Sql,
    Diff,
}

impl Lang {
    /// The language named by the info string of a fence (`rust`, `py`, `tsx`...), if known.
    pub(super) fn from_info(info: &str) -> Option<Lang> {
        let lang = match info.to_ascii_lowercase().as_str() {
            "rust" | "rs" => Lang::Rust,
            "python" | "py" => Lang::Python,
            "js" | "javascript" | "jsx" | "mjs" | "cjs" | "ts" | "typescript" | "tsx" => Lang::JavaScript,
            "go" | "golang" => Lang::Go,
            "sh" | "bash" | "zsh" | "shell" => Lang::Shell,
            "json" | "jsonc" => Lang::Json,
            "toml" => Lang::Toml,
            "yaml" | "yml" => Lang::Yaml,
            "c" | "h" | "cpp" | "c++" | "cc" | "hpp" => Lang::C,
            "java" => Lang::Java,
            "sql" => Lang::Sql,
            "diff" | "patch" => Lang::Diff,
            _ => return None,
        };
        Some(lang)
    }
}

/// What a line scanner carries from one line of a block to the next.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum LineState {
    #[default]
    Normal,
    InBlockComment,
}

/// What a run of code is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Plain,
    Keyword,
    Str,
    Comment,
    Number,
}

fn paint(lk: &Look, kind: Kind, text: &str) -> String {
    match kind {
        Kind::Plain | Kind::Number => text.to_string(),
        Kind::Keyword => lk.strong(text),
        Kind::Str => lk.secondary(text),
        Kind::Comment => lk.faint(text),
    }
}

/// A diff line: `+` added, `-` alert, `@@` secondary, anything else faint.
fn diff_line(line: &str, lk: &Look) -> String {
    if line.starts_with('+') {
        lk.added(line)
    } else if line.starts_with('-') {
        lk.alert(line)
    } else if line.starts_with("@@") {
        lk.secondary(line)
    } else {
        lk.faint(line)
    }
}

/// One line of a code block in `lang`, coloured. `state` carries an open block comment
/// to the next line. The text of the line is not changed.
pub(super) fn highlight_line(lang: Lang, line: &str, state: &mut LineState, lk: &Look) -> String {
    if lang == Lang::Diff {
        return diff_line(line, lk);
    }
    let (runs, next) = tokenize(&spec_of(lang), line, *state);
    *state = next;
    runs.iter().map(|(kind, text)| paint(lk, *kind, text)).collect()
}
