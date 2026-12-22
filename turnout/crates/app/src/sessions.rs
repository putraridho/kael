//! Words for a session's folder. The panel that lists the sessions is in [`crate::panel`].

/// The last part of a folder path.
pub fn folder_name(folder: &str) -> &str {
    folder
        .trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(folder)
}

/// A path with the home folder shown as `~`.
pub fn tilde(path: &str) -> String {
    match std::env::var("HOME") {
        Ok(home) if !home.is_empty() && path.starts_with(&home) => {
            format!("~{}", &path[home.len()..])
        }
        _ => path.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_read_by_their_last_part() {
        assert_eq!(folder_name("/home/r/proj/parser/"), "parser");
        assert_eq!(folder_name("C:\\code\\app"), "app");
    }
}
