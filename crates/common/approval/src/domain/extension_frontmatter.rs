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

/// What the header of a plugin's skill or command says, as Claude Code reads it. A `mode` is
/// nothing to that, and so is left alone here.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OfPlugin {
    /// The last part of what one types for it.
    pub name: Option<String>,
    /// What the text calls the arguments.
    pub arguments: Vec<String>,
    /// Only an AI is to use it.
    pub is_hidden: bool,
}

/// Split `text` into its header and body. A file with no header is all body. A header that is
/// opened and never closed, or names a mode that does not exist, is an error with a reason.
pub fn parse(text: &str) -> Result<Document, String> {
    let mut meta = Meta::default();
    let body = read(text, false, |key, value| {
        match key {
            "description" => meta.description = value,
            "hint" | "argument-hint" => meta.hint = value,
            "mode" => meta.mode = Some(value.parse().map_err(|e: crate::domain::mode::UnknownMode| e.to_string())?),
            _ => {}
        }
        Ok(())
    })?;
    Ok(Document { meta, body })
}

/// [`parse`] for the skill or command of a plugin. A header that is never closed is none, so all of
/// the file is the text.
/// FOUND with claude 2.1.358 (2026-12-25), as is what counts as a no and as a name of an argument.
pub fn parse_of_plugin(text: &str) -> (Document, OfPlugin) {
    let (mut meta, mut more) = (Meta::default(), OfPlugin::default());
    let plain = |value: &str| value.split(" #").next().unwrap_or_default().trim().to_string();
    let body = read(text, true, |key, value| {
        match key {
            "description" => meta.description = value,
            "argument-hint" => meta.hint = value,
            "name" => more.name = Some(plain(&value)).filter(|name| !name.is_empty()),
            "arguments" => more.arguments = names_of_arguments(&plain(&value)),
            "user-invocable" => more.is_hidden = ["false", "no", "off", "0"].contains(&unquote(&plain(&value)).to_lowercase().as_str()),
            _ => {}
        }
        Ok(())
    });
    match body {
        Ok(body) => (Document { meta, body }, more),
        Err(_) => (Document { meta: Meta::default(), body: text.strip_prefix('\u{feff}').unwrap_or(text).trim().to_string() }, OfPlugin::default()),
    }
}

/// The names in `[a, b]`, in a list of one a line, or in `a b`. A number is none.
fn names_of_arguments(value: &str) -> Vec<String> {
    let names: Vec<&str> = match value.strip_prefix('[') {
        Some(list) => list.trim_end_matches(']').split(',').collect(),
        None if value.starts_with("- ") => value.split("- ").collect(),
        None => value.split_whitespace().collect(),
    };
    names.into_iter().map(unquote).filter(|name| !name.is_empty() && !name.chars().all(|c| c.is_ascii_digit())).map(str::to_string).collect()
}

/// Give `each` every key of the header of `text` with its value, and return the body. In one of a
/// plugin all lines further in belong to a description, which may start below its key.
fn read(text: &str, is_of_a_plugin: bool, mut each: impl FnMut(&str, String) -> Result<(), String>) -> Result<String, String> {
    let Some(rest) = opened(text) else {
        return Ok(text.strip_prefix('\u{feff}').unwrap_or(text).trim().to_string());
    };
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
        let has_all_below = is_of_a_plugin && key.trim() == "description";
        if (!value.is_empty() || has_all_below) && key.trim() != "mode" {
            let is_marked = matches!(value.as_str(), ">" | ">-" | ">+" | "|" | "|-" | "|+");
            let block = is_marked || has_all_below;
            let mut text = vec![if is_marked { "" } else { value.as_str() }];
            let goes_on = |l: &str| l.trim().is_empty() || (indent(l) > indent(line) && (block || !l.contains(':') && !l.trim_start().starts_with('#')));
            while let Some(more) = lines.next_if(|l| goes_on(l)) {
                consumed += more.len();
                text.push(more.trim());
            }
            value = text.into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join(" ");
        }
        while value.is_empty() || value.starts_with("- ") {
            let Some(item) = lines.next_if(|line| line.trim_start().starts_with("- ")) else { break };
            consumed += item.len();
            value = format!("{value} {}", item.trim()).trim().to_string();
        }
        each(key.trim(), unquote(&value).to_string())?;
    }
    if !closed {
        return Err("the header opened with --- is never closed".to_string());
    }
    Ok(rest[consumed..].trim().to_string())
}

/// What the header of a plugin's skill or command says of `word` (`hooks`, `allowed-tools`), as it is
/// written. A header that writes its keys in another way than one a line is told whole.
pub fn in_header(text: &str, word: &str) -> Option<String> {
    let header: Vec<&str> = opened(text)?.lines().take_while(|line| line.trim_end() != "---").collect();
    let is_odd = |line: &str| {
        let (line, key) = (line.trim_start(), line.split_once(':').map_or("", |(key, _)| key));
        ["{", "? ", "<<"].iter().any(|start| line.starts_with(start)) || line.starts_with(['"', '!', '&']) && (key.contains('\\') || !line.starts_with('"') && key.contains(word))
    };
    if header.iter().any(|line| is_odd(line)) {
        return Some(header.join("\n"));
    }
    let is_it = |line: &&str| line.trim_start().trim_start_matches(['"', '\'']).strip_prefix(word).is_some_and(|rest| rest.trim_start_matches(['"', '\'']).trim_start().starts_with(':'));
    let at = header.iter().position(is_it)?;
    let goes_on = |line: &&&str| line.trim().is_empty() || indent(line) > indent(header[at]) || line.trim_start().starts_with(['-', '#', '}', ']']);
    let first = header[at].split_once(':')?.1.trim();
    let said = std::iter::once(first).chain(header[at + 1..].iter().take_while(goes_on).copied()).filter(|line| !line.trim().is_empty()).collect::<Vec<_>>().join("\n");
    (!said.is_empty()).then_some(said)
}

/// What comes after the line that opens the header, when there is one.
fn opened(text: &str) -> Option<&str> {
    let (first, rest) = text.strip_prefix('\u{feff}').unwrap_or(text).split_once('\n')?;
    (first.trim_end() == "---").then_some(rest)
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
        let tools = |header: &str| in_header(&format!("---\n{header}\nname: x\n---\n"), "allowed-tools");
        assert_eq!((tools("allowed-tools: Bash(git:*), Read").as_deref(), tools("allowed-tools:\n- Bash").as_deref(), tools("description: x")), (Some("Bash(git:*), Read"), Some("- Bash"), None));
        let hooks = in_header("---\nname: x\nhooks:\n  Stop:\n    - command: ./x.sh\nmodel: y\n---\nhooks: no", "hooks");
        assert_eq!(hooks.as_deref(), Some("  Stop:\n    - command: ./x.sh"));
        assert_eq!(in_header("---\n\"hooks\": {Stop: []}\n---\n", "hooks").as_deref(), Some("{Stop: []}"));
        assert_eq!(in_header("---\ndescription: |\n  <example>\n  * a: b\n  \"c\\d\n---\n", "hooks"), None);
        assert_eq!((in_header("---\nname: hooks\n---\nhooks: x", "hooks"), in_header("hooks: x", "hooks")), (None, None));
        for header in ["--- \n hooks:\n   Stop: x\n name: y", "---\n{name: s, hooks: {Stop: x}}", "---\n\"\\x68ooks\":\n  Stop: x", "---\n<<: {hooks: {Stop: x}}", "---\n? hooks\n: {Stop: x}", "---\n!!str hooks: {Stop: x}", "\u{feff}---\r\nhooks:\r\n- Stop: x"] {
            assert!(in_header(&format!("{header}\n---\nbody"), "hooks").is_some_and(|hooks| hooks.contains("Stop: x")), "{header}");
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
    fn the_header_of_a_plugins_skill_is_read_as_claude_code_does() {
        let (doc, more) = parse_of_plugin("---\nname: kit:go\nmode: fast\narguments:\n  - issue\n  - 'kind'\nargument-hint: [n]\nuser-invocable: false\n---\nGo.");
        assert_eq!((doc.meta.hint.as_str(), doc.meta.mode, doc.body.as_str()), ("[n]", None, "Go."));
        assert_eq!(more, OfPlugin { name: Some("kit:go".into()), arguments: vec!["issue".into(), "kind".into()], is_hidden: true });
        let of = |header: &str| parse_of_plugin(&format!("---\n{header}\n---\nx"));
        for (header, names) in [("[a, \"b\"]", &["a", "b"][..]), ("a b", &["a", "b"]), ("a, b", &["a,", "b"]), ("[1, a]", &["a"]), ("issue # its number", &["issue"])] {
            assert_eq!(of(&format!("arguments: {header}")).1.arguments, names, "{header}");
        }
        for no in ["false", "False", "\"false\"", "no", "off", "0", "false # for the AI"] {
            assert!(of(&format!("user-invocable: {no}")).1.is_hidden, "{no}");
        }
        assert!(!of("user-invocable: true").1.is_hidden);
        assert_eq!(of("description:\n  \"Two: a\n  lines\"\nargument-hint: b").0.meta, Meta { description: "Two: a lines".into(), hint: "b".into(), mode: None });
        assert_eq!(parse_of_plugin("---\ndescription: x\nbody").0, Document { body: "---\ndescription: x\nbody".into(), ..Document::default() });
    }

    #[test]
    fn bad_headers_say_why() {
        assert!(parse("---\ndescription: x\nno end").unwrap_err().contains("never closed"));
        assert!(parse("---\nmode: yolo\n---\nx").unwrap_err().contains("ask, edit, plan or auto"));
    }
}
