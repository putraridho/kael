//! The small header markdown extension files may start with:
//!
//! ```text
//! ---
//! description: Fix the failing tests
//! hint: [test name]
//! mode: edit
//! ---
//! the body
//! ```
//!
//! A value may also stand on the indented lines after `description: >-`, as many skills on
//! skills.sh write it. Only these keys are read; others are ignored so files written for other tools still load.

use crate::domain::mode::Mode;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Meta {
    pub description: String,
    /// What the argument is, shown after the name in listings.
    pub hint: String,
    /// The permission mode the entry runs under (then put back).
    pub mode: Option<Mode>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Document {
    pub meta: Meta,
    pub body: String,
}

fn unquote(value: &str) -> &str {
    let v = value.trim();
    v.strip_prefix('"')
        .and_then(|s| s.strip_suffix('"'))
        .or_else(|| v.strip_prefix('\'').and_then(|s| s.strip_suffix('\'')))
        .unwrap_or(v)
}

/// Split `text` into its header and body. A file with no header is all body. A header that is
/// opened and never closed, or names a mode that does not exist, is an error with a reason.
pub fn parse(text: &str) -> Result<Document, String> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let Some(rest) = text.strip_prefix("---\n").or_else(|| text.strip_prefix("---\r\n")) else {
        return Ok(Document { meta: Meta::default(), body: text.trim().to_string() });
    };
    let mut meta = Meta::default();
    let mut consumed = 0;
    let mut closed = false;
    let mut lines = rest.split_inclusive('\n').peekable();
    while let Some(line) = lines.next() {
        consumed += line.len();
        let line = line.trim_end_matches(['\n', '\r']);
        if line.trim_end() == "---" {
            closed = true;
            break;
        }
        // An indented line belongs to the key above it (`metadata:`), which is not one of these.
        let Some((key, value)) = line.split_once(':').filter(|_| !line.starts_with([' ', '\t'])) else { continue };
        let mut value = unquote(value).to_string();
        if matches!(value.as_str(), ">" | ">-" | ">+" | "|" | "|-" | "|+") {
            let mut folded: Vec<&str> = Vec::new();
            while let Some(more) = lines.next_if(|l| l.starts_with([' ', '\t']) || l.trim().is_empty()) {
                consumed += more.len();
                folded.push(more.trim());
            }
            value = folded.join(" ").trim().to_string();
        }
        match key.trim() {
            "description" => meta.description = value,
            "hint" | "argument-hint" => meta.hint = value,
            "mode" => meta.mode = Some(value.parse().map_err(|e: crate::domain::mode::UnknownMode| e.to_string())?),
            _ => {}
        }
    }
    if !closed {
        return Err("the header opened with --- is never closed".to_string());
    }
    Ok(Document { meta, body: rest[consumed..].trim().to_string() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_known_keys_and_the_body() {
        let d = parse("---\ndescription: \"Fix tests\"\nargument-hint: [name]\nmode: plan\nother: x\n---\n\nDo it.\n").unwrap();
        assert_eq!(d.meta, Meta { description: "Fix tests".into(), hint: "[name]".into(), mode: Some(Mode::Plan) });
        assert_eq!(d.body, "Do it.");
    }

    #[test]
    fn a_folded_description_is_read_from_the_lines_after_it() {
        let d = parse("---\ndescription: >-\n  Merge PDF files.\n  Use it for: PDFs.\nmode: plan\n---\nDo it.").unwrap();
        assert_eq!((d.meta.description.as_str(), d.meta.mode, d.body.as_str()), ("Merge PDF files. Use it for: PDFs.", Some(Mode::Plan), "Do it."));
        let d = parse("---\r\ndescription: |\r\n  One.\r\n\r\n  Two.\r\n---\r\nDo it.").unwrap();
        assert_eq!((d.meta.description.as_str(), d.body.as_str()), ("One.  Two.", "Do it."));
        assert_eq!(parse("---\ndescription: >\n---\nDo it.").unwrap().body, "Do it.");
        let d = parse("---\ndescription: Mine\nmetadata:\n  description: other\n  mode: fast\n---\nDo it.").unwrap();
        assert_eq!(d.meta, Meta { description: "Mine".into(), ..Meta::default() });
    }

    #[test]
    fn no_header_is_all_body() {
        let d = parse("just a prompt\n").unwrap();
        assert_eq!((d.meta, d.body.as_str()), (Meta::default(), "just a prompt"));
        assert_eq!(parse("--- not a header\nx").unwrap().body, "--- not a header\nx");
    }

    #[test]
    fn bad_headers_say_why() {
        assert!(parse("---\ndescription: x\nno end").unwrap_err().contains("never closed"));
        assert!(parse("---\nmode: yolo\n---\nx").unwrap_err().contains("ask, edit, plan or auto"));
    }
}
