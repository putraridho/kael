//! What an attached file is, read from its name, and how its size reads.

/// The kind of an attached file, which decides how it is shown.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// A picture: shown as a tile, and as itself in the preview.
    Image,
    /// A video: a tile with a play mark.
    Video,
    /// Text, a log or code: the preview shows its lines.
    Text,
    /// A folder, sent as one path.
    Folder,
    /// Anything else: a chip with its name.
    Other,
}

const IMAGES: [&str; 6] = ["png", "jpg", "jpeg", "gif", "webp", "bmp"];
const VIDEOS: [&str; 4] = ["mp4", "mov", "webm", "mkv"];
const TEXT: [&str; 24] = [
    "txt", "log", "md", "rs", "toml", "json", "yaml", "yml", "ts", "tsx", "js", "jsx", "py", "go",
    "c", "h", "cpp", "java", "kt", "swift", "sh", "css", "html", "csv",
];

impl Kind {
    /// Pictures and videos show as tiles; the rest as chips.
    pub fn is_tile(self) -> bool {
        matches!(self, Kind::Image | Kind::Video)
    }
}

/// The last part of a path.
pub fn name(path: &str) -> &str {
    path.trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(path)
}

/// The kind of `path`, from its name alone.
pub fn kind_of(path: &str) -> Kind {
    if path.ends_with('/') || path.ends_with('\\') {
        return Kind::Folder;
    }
    let ext = name(path)
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    if IMAGES.contains(&ext.as_str()) {
        Kind::Image
    } else if VIDEOS.contains(&ext.as_str()) {
        Kind::Video
    } else if TEXT.contains(&ext.as_str()) {
        Kind::Text
    } else {
        Kind::Other
    }
}

/// "214 KB" or "3.4 MB".
pub fn size_label(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes >= 1_048_576 {
        format!("{:.1} MB", bytes as f64 / 1_048_576.0)
    } else if bytes >= 10 * 1024 {
        format!("{} KB", bytes / 1024)
    } else {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    }
}

/// The part of `path` inside `folder`, when it is inside it.
pub fn inside<'a>(path: &'a str, folder: &str) -> Option<&'a str> {
    let folder = folder.trim_end_matches(['/', '\\']);
    if folder.is_empty() {
        return None;
    }
    let rest = path.strip_prefix(folder)?;
    rest.strip_prefix(['/', '\\']).filter(|r| !r.is_empty())
}

/// How a sent file is named: from the session's folder when it's inside it, else by its name.
pub fn label<'a>(path: &'a str, folder: &str) -> &'a str {
    inside(path, folder).unwrap_or_else(|| name(path))
}

/// Pictures and videos first, then the rest, each keeping the order they were sent in.
pub fn tiles_first(paths: &[String]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..paths.len())
        .filter(|&i| kind_of(&paths[i]).is_tile())
        .collect();
    order.extend((0..paths.len()).filter(|&i| !kind_of(&paths[i]).is_tile()));
    order
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_come_from_the_name() {
        assert_eq!(kind_of("/a/Screenshot 4.38 PM.png"), Kind::Image);
        assert_eq!(kind_of("bug-repro.MOV"), Kind::Video);
        assert_eq!(kind_of("src/lexer.rs"), Kind::Text);
        assert_eq!(kind_of("fixtures/"), Kind::Folder);
        assert_eq!(kind_of("notes.pages"), Kind::Other);
        assert_eq!(name("fixtures/"), "fixtures");
        assert_eq!(
            label("/p/parser/src/lexer.rs", "/p/parser/"),
            "src/lexer.rs"
        );
        assert_eq!(label("/tmp/a.log", "/p/parser"), "a.log");
        assert_eq!(label("/p/parserx/a.rs", "/p/parser"), "a.rs");
    }

    #[test]
    fn sizes_read_short() {
        assert_eq!(size_label(16), "16 B");
        assert_eq!(size_label(2150), "2.1 KB");
        assert_eq!(size_label(219_136), "214 KB");
        assert_eq!(size_label(3_565_158), "3.4 MB");
    }

    #[test]
    fn pictures_come_first() {
        let paths: Vec<String> = ["a.log", "b.png", "c.rs", "d.mov"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert_eq!(tiles_first(&paths), vec![1, 3, 0, 2]);
    }
}
