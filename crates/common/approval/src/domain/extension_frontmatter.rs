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
//! A value may go on in the lines after it that stand further in, also after `description: >-`,
//! as many skills on skills.sh write it. Outside such a block a line with a key or a comment is
//! never text, so that a `mode` cannot get lost. Only these keys are read; others are ignored so files written for other tools still load.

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

fn indent(line: &str) -> usize {
    line.len() - line.trim_start().len()
}

/// Split `text` into its header and body. A file with no header is all body. A header that is
/// opened and never closed, or names a mode that does not exist, is an error with a reason.
pub fn parse(text: &str) -> Result<Document, String> {
    let Some(rest) = opened(text) else {
        return Ok(Document { meta: Meta::default(), body: text.strip_prefix('\u{feff}').unwrap_or(text).trim().to_string() });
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
        let Some((key, value)) = line.split_once(':') else { continue };
        let mut value = value.trim().to_string();
        if !value.is_empty() && key.trim() != "mode" {
            let block = matches!(value.as_str(), ">" | ">-" | ">+" | "|" | "|-" | "|+");
            let mut text = vec![if block { "" } else { value.as_str() }];
            let goes_on = |l: &str| l.trim().is_empty() || (indent(l) > indent(line) && (block || !l.contains(':') && !l.trim_start().starts_with('#')));
            while let Some(more) = lines.next_if(|l| goes_on(l)) {
                consumed += more.len();
                text.push(more.trim());
            }
            value = text.into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join(" ");
        }
        let value = unquote(&value).to_string();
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

/// What the header of a plugin's skill or command says of each of `words` (`hooks`,
/// `allowed-tools`), as it is written. `Err` has the whole header, where nobody can tell that from
/// its lines alone.
pub fn in_header<const N: usize>(text: &str, words: [&str; N]) -> Result<[Option<String>; N], String> {
    let Some(rest) = opened(text) else { return Ok([const { None }; N]) };
    let header: Vec<&str> = rest.lines().take_while(|line| line.trim_end() != "---").collect();
    let says = |line: &str, word: &str| line.trim_start().trim_start_matches(['"', '\'']).strip_prefix(word).is_some_and(|rest| rest.trim_start_matches(['"', '\'']).trim_start().starts_with(':'));
    let is_odd = |line: &&str| {
        let (line, key) = (line.trim_start(), line.split_once(':').map_or("", |(key, _)| key));
        let names_one = || words.iter().any(|word| key.contains(word));
        line.contains(['\r', '\u{85}', '\u{2028}', '\u{2029}'])
            || ["{", "? ", "<<"].iter().any(|start| line.starts_with(start))
            || line.starts_with(['"', '!', '&']) && (key.contains('\\') || !line.starts_with('"') && names_one())
    };
    let is_twice = |word: &str| header.iter().filter(|line| says(line, word)).count() > 1;
    if header.iter().any(is_odd) || words.iter().any(|word| is_twice(word)) || has_an_alias(&header) {
        return Err(header.join("\n"));
    }
    Ok(words.map(|word| {
        let at = header.iter().position(|line| says(line, word))?;
        let goes_on = |line: &&&str| line.trim().is_empty() || indent(line) > indent(header[at]) || line.trim_start().starts_with(['-', '#', '}', ']']);
        let first = header[at].split_once(':')?.1.trim();
        let said = std::iter::once(first).chain(header[at + 1..].iter().take_while(goes_on).copied()).filter(|line| !line.trim().is_empty()).collect::<Vec<_>>().join("\n");
        (!said.is_empty()).then_some(said)
    }))
}

/// Whether a header gives something a name (`&it`) and says that name elsewhere (`*it`), so that a
/// key or what it says stands somewhere else.
fn has_an_alias(header: &[&str]) -> bool {
    let named = |mark: char| -> std::collections::BTreeSet<&str> {
        let after = header.iter().flat_map(|line| line.match_indices(mark).map(|(at, _)| &line[at + 1..]));
        after.filter_map(|name| name.split(|c: char| c.is_whitespace() || ",[]{}:".contains(c)).next()).filter(|name| !name.is_empty()).collect()
    };
    !named('&').is_disjoint(&named('*'))
}

/// What comes after the line that opens the header, when there is one.
fn opened(text: &str) -> Option<&str> {
    let (first, rest) = text.strip_prefix('\u{feff}').unwrap_or(text).split_once('\n')?;
    (first.trim_end_matches(super::plugin_text::is_space) == "---").then_some(rest)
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
    fn hooks_in_a_header_are_told_as_they_are_written() {
        let tools = |header: &str| in_header(&format!("---\n{header}\nname: x\n---\n"), ["allowed-tools"]).unwrap().into_iter().next().flatten();
        assert_eq!((tools("allowed-tools: Bash(git:*), Read").as_deref(), tools("allowed-tools:\n- Bash").as_deref(), tools("description: x")), (Some("Bash(git:*), Read"), Some("- Bash"), None));
        let hooks = |text: &str| in_header(text, ["hooks"]).map(|[hooks]| hooks);
        let says = |text: &str| Ok(Some(text.to_string()));
        assert_eq!(hooks("---\nname: x\nhooks:\n  Stop:\n    - command: ./x.sh\nmodel: y\n---\nhooks: no"), says("  Stop:\n    - command: ./x.sh"));
        assert_eq!(hooks("---\n\"hooks\": {Stop: []}\n---\n"), says("{Stop: []}"));
        for plain in ["---\ndescription: |\n  <example>\n  * a: b, *this* & *that*\n  \"c\\d\n---\n", "---\nname: hooks\n---\nhooks: x\nhooks: x", "hooks: x"] {
            assert_eq!(hooks(plain), Ok(None), "{plain}");
        }
        for header in ["--- \n hooks:\n   Stop: x\n name: y", "---\n{name: s, hooks: {Stop: x}}", "---\n\"\\x68ooks\":\n  Stop: x", "---\n<<: {hooks: {Stop: x}}", "---\n? hooks\n: {Stop: x}", "---\n!!str hooks: {Stop: x}", "\u{feff}---\r\nhooks:\r\n- Stop: x", "---\u{feff}\nhooks: {Stop: x}",
            "---\nmetadata: &k hooks\n*k :\n  Stop: x", "---\nmetadata: &h\n  Stop: x\nhooks: *h", "---\nmetadata: {\"a\":&h {Stop: x}}\nhooks: *h", "---\nmetadata:\n  hooks: none\nhooks:\n  Stop: x", "---\nhooks: {}\nhooks: {Stop: x}", "---\nname: y\rhooks: {Stop: x}"] {
            let said = hooks(&format!("{header}\n---\nbody"));
            assert!(said.clone().unwrap_or_else(Some).is_some_and(|hooks| hooks.contains("Stop: x")), "{header}: {said:?}");
        }
    }

    #[test]
    fn a_folded_description_is_read_from_the_lines_after_it() {
        let d = parse("---\ndescription: >-\n  Merge PDF files.\n  Use it for: PDFs.\nmode: plan\n---\nDo it.").unwrap();
        assert_eq!((d.meta.description.as_str(), d.meta.mode, d.body.as_str()), ("Merge PDF files. Use it for: PDFs.", Some(Mode::Plan), "Do it."));
        let d = parse("---\r\ndescription: |\r\n  One.\r\n\r\n  Two.\r\n---\r\nDo it.").unwrap();
        assert_eq!((d.meta.description.as_str(), d.body.as_str()), ("One. Two.", "Do it."));
        assert_eq!(parse("---\ndescription: >\n---\nDo it.").unwrap().body, "Do it.");
        let d = parse("---\ndescription: \"Merge PDFs\n  and split them.\"\nhint: [file]\n---\nDo it.").unwrap();
        assert_eq!((d.meta.description.as_str(), d.meta.hint.as_str()), ("Merge PDFs and split them.", "[file]"));
    }

    #[test]
    fn a_mode_is_read_wherever_it_stands_in_the_header() {
        for header in ["  description: Look\n  mode: plan", "# note\n  description: Look\n  mode: plan", "description: Look\n mode: plan", "mode: plan\n  # read only\ndescription: Look", "hint:\n  mode: plan\ndescription: Look", "mode: plan\n  more\ndescription: Look"] {
            let d = parse(&format!("---\n{header}\n---\nLook only.")).unwrap();
            assert_eq!((d.meta.description.as_str(), d.meta.mode), ("Look", Some(Mode::Plan)), "{header}");
        }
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
