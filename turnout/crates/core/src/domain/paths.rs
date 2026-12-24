//! Paths as Turnout shows them: relative to the session's folder wherever they sit inside it.

use std::path::{Component, Path, PathBuf};

/// `path` relative to `folder` when it sits inside it; any other path, and the folder itself,
/// come back as they are.
pub fn relative(folder: &str, path: &str) -> String {
    Path::new(path)
        .strip_prefix(folder)
        .ok()
        .filter(|p| !p.as_os_str().is_empty())
        .map_or_else(|| path.to_owned(), |p| p.to_string_lossy().into_owned())
}

/// `path`, which may be relative to `folder`, in full and without "." and "..", so that two ways
/// to name one file compare as the same. Links on the way stay as they are.
pub fn in_full(folder: &str, path: &str) -> PathBuf {
    let mut full = PathBuf::new();
    for part in Path::new(folder).join(path).components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                full.pop();
            }
            part => full.push(part),
        }
    }
    full
}

/// A step's label with every path inside `folder` made relative to it: "Read
/// /work/app/src/lib.rs" reads "Read src/lib.rs", and "Bash cat /work/app/a.txt" reads "Bash
/// cat a.txt". A path only counts where it starts a word, so "/work/application/x" stays whole
/// for the folder "/work/app".
pub fn relative_label(folder: &str, label: &str) -> String {
    let folder = folder.trim_end_matches('/');
    if folder.is_empty() {
        return label.to_owned();
    }
    let prefix = format!("{folder}/");
    let mut out = String::with_capacity(label.len());
    let mut rest = label;
    while let Some(at) = rest.find(&prefix) {
        let (before, from) = rest.split_at(at);
        out.push_str(before);
        let starts_word = out.chars().next_back().is_none_or(|c| {
            c.is_whitespace() || matches!(c, '\'' | '"' | '`' | '=' | '(' | '[' | ':' | ',')
        });
        if !starts_word || from.len() == prefix.len() {
            out.push_str(&prefix);
        }
        rest = &from[prefix.len()..];
    }
    out.push_str(rest);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_inside_the_folder_become_relative() {
        assert_eq!(relative("/p/parser", "/p/parser/src/x.rs"), "src/x.rs");
        assert_eq!(relative("/p/parser/", "/p/parser/src/x.rs"), "src/x.rs");
        assert_eq!(relative("/p/parser", "src/x.rs"), "src/x.rs");
        assert_eq!(relative("/p/parser", "/other/x.rs"), "/other/x.rs");
        assert_eq!(relative("/p/parser", "/p/parser"), "/p/parser");
    }

    #[test]
    fn one_file_has_one_full_path() {
        for named in ["src/x.rs", "./src/x.rs", "/p/parser/src/x.rs", "../parser/src/x.rs", "/p/other/../parser/src/x.rs"] {
            assert_eq!(in_full("/p/parser", named), Path::new("/p/parser/src/x.rs"), "{named}");
        }
        assert_eq!(in_full("/p/parser/src", "../x.rs"), Path::new("/p/parser/x.rs"));
    }

    #[test]
    fn step_labels_name_paths_from_the_folder() {
        let f = "/tmp/w/repo";
        assert_eq!(relative_label(f, "Read /tmp/w/repo/src/main.rs"), "Read src/main.rs");
        assert_eq!(relative_label("/tmp/w/repo/", "Edit /tmp/w/repo/a.txt"), "Edit a.txt");
        assert_eq!(
            relative_label(f, "Bash diff /tmp/w/repo/a.txt \"/tmp/w/repo/b c.txt\""),
            "Bash diff a.txt \"b c.txt\""
        );
        assert_eq!(relative_label(f, "Bash cargo test"), "Bash cargo test");
        assert_eq!(relative_label(f, "Read /etc/hosts"), "Read /etc/hosts");
    }

    #[test]
    fn a_path_that_only_contains_the_folder_stays_whole() {
        let f = "/tmp/w/repo";
        assert_eq!(relative_label(f, "Read /x/tmp/w/repo/a.rs"), "Read /x/tmp/w/repo/a.rs");
        assert_eq!(relative_label(f, "Read /tmp/w/repository/a.rs"), "Read /tmp/w/repository/a.rs");
        assert_eq!(relative_label(f, "Look in /tmp/w/repo/"), "Look in /tmp/w/repo/");
        assert_eq!(relative_label("", "Read /a.rs"), "Read /a.rs");
    }
}
