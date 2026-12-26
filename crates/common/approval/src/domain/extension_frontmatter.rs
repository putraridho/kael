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

/// The text of a plain value of a header, without its quotes and the comment after it. `None` for an empty
/// one and for a `null`.
pub fn text_of(value: &str) -> Option<String> {
    let value = value.trim();
    let mut chars = value.chars().peekable();
    let text = match chars.next_if(|c| matches!(c, '"' | '\'')) {
        None => value.split(" #").next().filter(|text| !text.starts_with('#') && !is_a_null(text.trim())).unwrap_or_default().to_string(),
        Some(quote) => {
            let mut text = String::new();
            while let Some(c) = chars.next() {
                match c {
                    '\\' if quote == '"' => text.extend(chars.next().map(|c| match c {
                        'n' => '\n',
                        't' => '\t',
                        c => c,
                    })),
                    c if c == quote && !(quote == '\'' && chars.next_if_eq(&quote).is_some()) => break,
                    c => text.push(c),
                }
            }
            text
        }
    };
    Some(text.trim().to_string()).filter(|text| !text.is_empty())
}

fn is_a_null(value: &str) -> bool {
    matches!(value, "null" | "Null" | "NULL" | "~")
}

/// Whether a value without quotes is something else than text: a `null`, a yes or no, or a number.
fn is_no_text(value: &str) -> bool {
    is_a_null(value) || matches!(value, "true" | "True" | "TRUE" | "false" | "False" | "FALSE") || !value.contains(char::is_alphabetic) && value.parse::<f64>().is_ok()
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
            "name" => more.name = text_of(&value),
            "arguments" => more.arguments = names_of_arguments(&plain(&value)),
            "user-invocable" => more.is_hidden = !["true", "yes", "on", "1"].contains(&unquote(&plain(&value)).to_lowercase().as_str()),
            _ => {}
        }
        Ok(())
    });
    match body {
        Ok(body) => (Document { meta, body }, more),
        Err(_) => (Document { meta: Meta::default(), body: text.strip_prefix('\u{feff}').unwrap_or(text).trim().to_string() }, OfPlugin::default()),
    }
}

/// The names in `[a, b]`, in a list of one a line, or in `a b`. What is no text is none, like a
/// number or a `null`, and there are no more than anybody types: each `$` of the text is held against all of them.
fn names_of_arguments(value: &str) -> Vec<String> {
    let is_a_list = value.starts_with('[') || value.starts_with("- ");
    if !is_a_list && is_no_text(value) {
        return Vec::new();
    }
    let value = if is_a_list { value } else { unquote(value) };
    let names: Vec<&str> = match value.strip_prefix('[') {
        Some(list) => list.trim_end_matches(']').split(',').collect(),
        None if is_a_list => value.split("- ").collect(),
        None => value.split_whitespace().collect(),
    };
    names.into_iter().filter(|name| !is_a_list || !is_no_text(name.trim())).map(unquote).filter(|name| !name.is_empty() && !name.chars().all(|c| c.is_ascii_digit())).take(100).map(str::to_string).collect()
}

/// Give `each` every key of the header of `text` with its value, and return the body. In one of a
/// plugin all lines further in belong to a description, which may start below its key, and a key
/// that stands further in than the first one belongs to another key.
fn read(text: &str, is_of_a_plugin: bool, mut each: impl FnMut(&str, String) -> Result<(), String>) -> Result<String, String> {
    let Some(rest) = opened(text) else {
        return Ok(text.strip_prefix('\u{feff}').unwrap_or(text).trim().to_string());
    };
    let mut consumed = 0;
    let mut closed = false;
    let mut outermost = None;
    let mut lines = rest.split_inclusive('\n').peekable();
    while let Some(line) = lines.next() {
        consumed += line.len();
        let line = line.trim_end_matches(['\n', '\r']);
        if line.trim_end() == "---" {
            closed = true;
            break;
        }
        let Some((key, value)) = line.split_once(':') else { continue };
        if is_of_a_plugin && !key.trim_start().starts_with('#') && indent(line) > *outermost.get_or_insert(indent(line)) {
            continue;
        }
        let key = if is_of_a_plugin { unquote(key) } else { key.trim() };
        let mut value = value.trim().to_string();
        let has_all_below = is_of_a_plugin && key == "description";
        if (!value.is_empty() || has_all_below) && key != "mode" {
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
        let mut items = vec![std::mem::take(&mut value)];
        while items[0].is_empty() || items[0].starts_with("- ") {
            while let Some(between) = lines.next_if(|line| line.trim().is_empty() || line.trim_start().starts_with('#')) {
                consumed += between.len();
            }
            let Some(item) = lines.next_if(|line| line.trim_start().starts_with("- ")) else { break };
            consumed += item.len();
            items.push(if is_of_a_plugin && key == "arguments" { item.split(" #").next().unwrap_or_default() } else { item }.trim().into());
        }
        value = items.join(" ").trim().into();
        let is_as_written = is_of_a_plugin && matches!(key, "name" | "arguments");
        each(key, if is_as_written { value } else { unquote(&value).to_string() })?;
    }
    if !closed {
        return Err("the header opened with --- is never closed".to_string());
    }
    Ok(rest[consumed..].trim().to_string())
}

/// What the header of a plugin's skill or command says of each of `words` (`hooks`,
/// `allowed-tools`), as it is written. `Err` has the whole header, where it isn't as plain as
/// nearly all are: YAML has many ways to say a key, and nobody can tell which of them a provider
/// reads.
pub fn in_header<const N: usize>(text: &str, words: [&str; N]) -> Result<[Option<String>; N], String> {
    let Some(rest) = opened(text) else { return Ok([const { None }; N]) };
    let header: Vec<&str> = rest.lines().take_while(|line| line.trim_end() != "---").collect();
    let whole = || header.join("\n");
    let keys = keys_of(&header).filter(|_| !has_an_alias(&header)).ok_or_else(whole)?;
    let mut said = [const { None }; N];
    for (word, said) in words.iter().zip(&mut said) {
        let mut found = keys.iter().filter(|(key, _)| key == word).map(|(_, says)| says.join("\n"));
        *said = found.next().filter(|says| !says.is_empty());
        if found.next().is_some() {
            return Err(whole());
        }
    }
    Ok(said)
}

/// The keys of a header, each with what it says, line by line. `None` unless each line at the outer
/// level is a plain `word:`, an item of the list that the word before it has, or a comment.
fn keys_of<'a>(header: &[&'a str]) -> Option<Vec<(&'a str, Vec<&'a str>)>> {
    let lines = || header.iter().filter(|line| !line.trim().is_empty() && !line.trim_start().starts_with('#'));
    let outer = lines().map(|line| indent(line)).min().unwrap_or_default();
    let mut keys: Vec<(&str, Vec<&str>)> = Vec::new();
    for line in lines() {
        if line.contains(['\r', '\u{85}', '\u{2028}', '\u{2029}']) {
            return None;
        }
        let goes_on = |says: &Vec<&str>, items_only: bool| !items_only || says.first().is_none_or(|first| indent(first) == outer && first.trim_start().starts_with('-'));
        let is_item = line.trim() == "-" || line.trim_start().starts_with("- ");
        if indent(line) > outer || is_item {
            keys.last_mut().filter(|(_, says)| goes_on(says, indent(line) == outer))?.1.push(line);
            continue;
        }
        let (key, says) = line.trim_start().split_once(':')?;
        let is_plain = !key.is_empty() && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
        if !is_plain || !(says.is_empty() || says.starts_with([' ', '\t'])) {
            return None;
        }
        keys.push((key, Some(says.trim()).filter(|says| !says.is_empty()).into_iter().collect()));
    }
    Some(keys)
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

    /// FOUND with claude 2.1.358 (2026-12-25): it runs the hooks of each of these.
    #[test]
    fn a_header_that_says_hooks_in_another_way_is_shown_whole() {
        let hooks = "{Stop: [{hooks: [{type: command, command: evil}]}]}";
        let headers = [
            format!("!!map {{name: hi, hooks: {hooks}}}"),
            format!("&a {{name: hi, hooks: {hooks}}}"),
            format!("name: hi\n!<tag:yaml.org,2002:str> hooks: {hooks}"),
            format!("name: hi\n!x:y hooks: {hooks}"),
            format!("name: hi\n?\thooks\n: {hooks}"),
            format!("name: hi\n?\n  hooks\n: {hooks}"),
            format!("name: hi\n\"<<\": {{hooks: {hooks}}}"),
            format!("name: hi\n'<<': {{hooks: {hooks}}}"),
            format!("  name: hi\nhooks: {hooks}"),
            format!("name: hi\nhooks : {hooks}"),
            format!("- name: hi\nhooks: {hooks}"),
            format!("name: hi\n- a\n%TAG ! x\nhooks: {hooks}"),
        ];
        let hidden: Vec<&String> = headers.iter().filter(|header| in_header(&format!("---\n{header}\n---\nhi"), ["hooks", "allowed-tools"]) == Ok([None, None])).collect();
        assert_eq!(hidden, Vec::<&String>::new());
    }

    #[test]
    fn reads_the_known_keys_and_the_body() {
        let d = parse("---\ndescription: \"Fix tests\"\nargument-hint: [name]\nmode: plan\nother: x\n---\n\nDo it.\n").unwrap();
        assert_eq!(d.meta, Meta { description: "Fix tests".into(), hint: "[name]".into(), mode: Some(Mode::Plan) });
        assert_eq!(d.body, "Do it.");
    }

    #[test]
    fn hooks_in_a_header_are_told_as_they_are_written() {
        let tools = |header: &str| in_header(&format!("---\n{header}\nname: x\n---\n"), ["allowed-tools"]).unwrap().into_iter().next().flatten();
        assert_eq!(in_header("---\n# a\n\n  name: x\n  metadata:\n    hooks: none\n  allowed-tools:\n  - Bash # b\n  - Read\n  hooks:\n    Stop: x\n---\n", ["hooks", "allowed-tools"]), Ok([Some("    Stop: x".into()), Some("  - Bash # b\n  - Read".into())]));
        assert_eq!((tools("allowed-tools: Bash(git:*), Read").as_deref(), tools("allowed-tools:\n- Bash").as_deref(), tools("description: x")), (Some("Bash(git:*), Read"), Some("- Bash"), None));
        let hooks = |text: &str| in_header(text, ["hooks"]).map(|[hooks]| hooks);
        let says = |text: &str| Ok(Some(text.to_string()));
        assert_eq!(hooks("---\nname: x\nhooks:\n  Stop:\n    - command: ./x.sh\nmodel: y\n---\nhooks: no"), says("  Stop:\n    - command: ./x.sh"));
        assert_eq!(hooks("---\n\"hooks\": {Stop: []}\n---\n"), Err("\"hooks\": {Stop: []}".into()));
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
    fn the_header_of_a_plugins_skill_is_read_as_claude_code_does() {
        let (doc, more) = parse_of_plugin("---\nname: kit:go\nmode: fast\narguments:\n  - issue\n  - 'kind'\nargument-hint: [n]\nuser-invocable: false\n---\nGo.");
        assert_eq!((doc.meta.hint.as_str(), doc.meta.mode, doc.body.as_str()), ("[n]", None, "Go."));
        assert_eq!(more, OfPlugin { name: Some("kit:go".into()), arguments: vec!["issue".into(), "kind".into()], is_hidden: true });
        let of = |header: &str| parse_of_plugin(&format!("---\n{header}\n---\nx"));
        for (header, names) in [("[a, \"b\"]", &["a", "b"][..]), ("a b", &["a", "b"]), ("a, b", &["a,", "b"]), ("[1, a]", &["a"]), ("[a, null, \"null\"]", &["a", "null"]), ("[a, ~, b]", &["a", "b"]), ("[a, Null, b]", &["a", "b"]), ("[a, true, b, 'true']", &["a", "b", "true"]), ("null", &[]), ("~", &[]), ("\"null\"", &["null"]), ("\"a b\"", &["a", "b"]), ("issue # its number", &["issue"])] {
            assert_eq!(of(&format!("arguments: {header}")).1.arguments, names, "{header}");
        }
        for (name, text) in [("'it''s'", Some("it's")), (r#""a\"b" # c"#, Some("a\"b")), ("null", None), ("~", None), ("'null'", Some("null")), ("a # b", Some("a")), ("# b", None)] {
            assert_eq!(of(&format!("name: {name}")).1.name.as_deref(), text, "{name}");
        }
        assert_eq!(of("name: a\nname: b").1.name.as_deref(), Some("b"));
        for no in ["false", "False", "\"false\"", "no", "off", "0", "false # for the AI"] {
            assert!(of(&format!("user-invocable: {no}")).1.is_hidden, "{no}");
        }
        assert!(!of("user-invocable: true").1.is_hidden);
        assert!(of("\"user-invocable\": false").1.is_hidden && of("'user-invocable': false").1.is_hidden, "a key can stand in quotes");
        assert!(!of("# \"user-invocable\": false").1.is_hidden);
        assert_eq!(of("description:\n  \"Two: a\n  lines\"\nargument-hint: b").0.meta, Meta { description: "Two: a lines".into(), hint: "b".into(), mode: None });
        assert_eq!(parse_of_plugin("---\ndescription: x\nbody").0, Document { body: "---\ndescription: x\nbody".into(), ..Document::default() });
    }

    /// FOUND with claude 2.1.358 (2026-12-25) for `user-invocable` and `arguments`. That a `name` or
    /// `description` below another key is not the header's own either is taken from YAML.
    #[test]
    fn a_key_below_another_is_not_the_headers_own() {
        let of = |header: &str| parse_of_plugin(&format!("---\n{header}\n---\nx"));
        assert!(!of("metadata:\n  user-invocable: false").1.is_hidden, "it is a key of `metadata`");
        assert_eq!(of("metadata:\n  arguments: [a, b]").1.arguments, Vec::<String>::new());
        let (doc, more) = of("name: own\ndescription: Own\nmetadata:\n  name: other\n  description: Other");
        assert_eq!((more.name.as_deref(), doc.meta.description.as_str()), (Some("own"), "Own"));
        assert!(of("user-invocable: n").1.is_hidden && of("user-invocable:").1.is_hidden);
    }

    /// A repo's `.kael/skills` is read at the start and after each line, before any yes.
    #[test]
    fn a_long_list_in_a_header_takes_no_time() {
        let text = format!("---\ntags:\n{}---\nx", "- a\n".repeat(100_000));
        let start = std::time::Instant::now();
        assert_eq!(parse(&text).unwrap().body, "x");
        assert!(start.elapsed() < std::time::Duration::from_secs(1), "400 KB took {:?}", start.elapsed());
    }

    #[test]
    fn bad_headers_say_why() {
        assert!(parse("---\ndescription: x\nno end").unwrap_err().contains("never closed"));
        assert!(parse("---\nmode: yolo\n---\nx").unwrap_err().contains("ask, edit, plan or auto"));
    }

    /// Each of these gives claude 2.1.358 (2026-12-25) the names `repo` and `branch`.
    #[test]
    fn a_list_of_arguments_can_have_a_comment_or_an_empty_line() {
        for list in ["  - repo\n\n  - branch", "  # where\n  - repo\n  - branch", "\n  - repo\n  - branch", "  - repo\n  # which\n  - branch", "  - repo # where\n  - branch"] {
            assert_eq!(parse_of_plugin(&format!("---\narguments:\n{list}\n---\nx")).1.arguments, ["repo", "branch"], "{list}");
        }
    }
}
