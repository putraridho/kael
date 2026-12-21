//! jev-code's changelog, read for Settings' "What's new": each released version and the
//! one-line summary under its heading. Nothing here is written by hand for Turnout.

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

#[cfg(test)]
mod tests {
    use super::*;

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
