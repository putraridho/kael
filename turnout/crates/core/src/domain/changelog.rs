//! The two changelogs, read for Settings' "What's new": of Kael's each released version and the
//! one-line summary under its heading, of Turnout's own every change too. Nothing here is written
//! by hand for the window.

/// One released version.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    /// "1.52.1".
    pub version: String,
    /// The summary line under the heading.
    pub summary: String,
}

/// The released versions in `text`, newest first, at most `limit`. "Unreleased" is skipped,
/// and a version with no summary line is left out.
pub fn releases(text: &str, limit: usize) -> Vec<Release> {
    let lines: Vec<&str> = text.lines().collect();
    let mut out = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        let Some(version) = line.strip_prefix("## ").map(str::trim) else {
            continue;
        };
        if !version.starts_with(|c: char| c.is_ascii_digit()) {
            continue;
        }
        let summary = lines[i + 1..]
            .iter()
            .take_while(|l| !l.starts_with("## "))
            .map(|l| l.trim())
            .find(|l| !l.is_empty() && !l.starts_with('-') && !l.starts_with('#'))
            .unwrap_or_default();
        if !summary.is_empty() {
            out.push(Release {
                version: version.to_owned(),
                summary: summary.to_owned(),
            });
        }
        if out.len() >= limit {
            break;
        }
    }
    out
}

/// One change, as its bullet has it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    /// The words in bold it starts with, or all of it.
    pub title: String,
    /// What follows them.
    pub about: String,
}

/// A part of a changelog under one heading.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    /// "0.1.0"; none for what no version has yet.
    pub version: Option<String>,
    pub changes: Vec<Change>,
}

/// Every part of `text` that lists a change, newest first.
pub fn parts(text: &str) -> Vec<Part> {
    let mut parts: Vec<Part> = Vec::new();
    let mut open = false;
    for line in text.lines() {
        if let Some(heading) = line.strip_prefix("## ") {
            let heading = heading.trim();
            let version = heading.starts_with(|c: char| c.is_ascii_digit()).then(|| heading.to_owned());
            parts.push(Part { version, changes: Vec::new() });
            open = false;
            continue;
        }
        let Some(part) = parts.last_mut() else {
            continue;
        };
        if let Some(words) = line.strip_prefix("- ") {
            part.changes.push(Change { title: String::new(), about: words.trim().to_owned() });
            open = true;
        } else if line.trim().is_empty() || !line.starts_with(' ') {
            open = false;
        } else if let Some(change) = part.changes.last_mut().filter(|_| open) {
            change.about.push(' ');
            change.about.push_str(line.trim());
        }
    }
    for change in parts.iter_mut().flat_map(|p| p.changes.iter_mut()) {
        *change = split(&change.about);
    }
    parts.retain(|p| !p.changes.is_empty());
    parts
}

/// A bullet's bold start, and the rest.
fn split(bullet: &str) -> Change {
    let bold = bullet.strip_prefix("**").and_then(|b| b.split_once("**"));
    let (title, about) = bold.unwrap_or((bullet, ""));
    Change { title: title.trim().to_owned(), about: about.trim().to_owned() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_every_change_with_its_lines_joined() {
        let text = "# Log\n\n## Unreleased\n\n- **A thing.** It does\n  more than `b`.\n- Plain.\n\n## 0.2.0\n\nWords.\n\n## 0.1.0\n\nThe first.\n\n- **C** d\n";
        let got = parts(text);
        let versions: Vec<Option<&str>> = got.iter().map(|p| p.version.as_deref()).collect();
        assert_eq!(versions, [None, Some("0.1.0")], "one that lists nothing is left out");
        assert_eq!(got[0].changes[0], Change { title: "A thing.".into(), about: "It does more than `b`.".into() });
        assert_eq!(got[0].changes[1], Change { title: "Plain.".into(), about: String::new() });
        assert_eq!(got[1].changes.len(), 1);
    }

    #[test]
    fn reads_versions_and_their_summaries() {
        let text = "# Changelog\n\n## Unreleased\n\n## 1.2.0\n\nFaster routing.\n\n- **A.** b\n\n## 1.1.0\n\n- only bullets\n\n## 1.0.0\n\nFirst.\n";
        let got = releases(text, 5);
        assert_eq!(got.len(), 2);
        assert_eq!(
            got[0],
            Release {
                version: "1.2.0".into(),
                summary: "Faster routing.".into()
            }
        );
        assert_eq!(got[1].version, "1.0.0");
        assert_eq!(releases(text, 1).len(), 1);
    }
}
