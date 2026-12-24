use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

/// How far out a layer is: domain 0, application 1, infrastructure and interface 2. A file
/// may import its own layer and anything nearer the middle; infrastructure and interface
/// files may import any layer. The `tui` folder is the delivery layer and has none of these.
fn layer_rank(name: &str) -> Option<u8> {
    match name { "domain" => Some(0), "application" => Some(1), "infrastructure" | "interface" => Some(2), _ => None }
}

/// Codebase-only crate groups under `crates/`: Quas (router), Wex (workers), Exort (bridges),
/// and common (shared across the three). Every crate under `crates/` must sit in one of these.
const GROUPS: &[&str] = &["quas", "wex", "exort", "common"];

const EDGES: &[(&str, &[&str])] = &[
    ("shared", &[]), ("checks", &[]), ("catalog", &["shared"]), ("approval", &["shared"]),
    ("changes", &["shared"]), ("judgment", &["catalog", "shared"]),
    ("backend", &["approval", "shared"]), ("routing", &["judgment", "catalog", "shared"]),
    ("providers", &["backend", "catalog", "shared"]), ("session", &["backend", "shared"]),
    ("orchestration", &["backend", "providers", "catalog", "checks", "judgment", "shared"]),
    ("doctor", &["providers", "judgment", "shared"]),
    ("chat", &["judgment", "catalog", "shared"]),
    ("turn", &["shared", "catalog", "approval", "changes", "judgment", "backend", "routing", "providers", "session", "orchestration"]),
    ("gateway", &["orchestration", "routing", "judgment", "catalog", "shared"]),
    ("tui", &["turn", "doctor", "providers", "backend", "approval", "changes", "checks", "session", "routing", "judgment", "catalog", "orchestration", "shared"]),
    ("embed", &["turn", "providers", "backend", "approval", "routing", "changes", "session", "shared"]),
    ("acp", &["embed"]),
    ("cli", &["tui", "gateway", "orchestration", "backend", "chat", "acp", "shared"]),
];

#[derive(Clone, Debug, PartialEq, Eq)]
struct Token { text: String, line: usize }

fn lex(source: &str) -> Vec<Token> {
    let bytes = source.as_bytes();
    let mut tokens = Vec::new();
    let (mut pos, mut line) = (0, 1);
    while pos < bytes.len() {
        let start = pos;
        let start_line = line;
        if bytes[pos].is_ascii_whitespace() { pos += 1; }
        else if bytes[pos..].starts_with(b"//") {
            pos += 2;
            while pos < bytes.len() && bytes[pos] != b'\n' { pos += 1; }
        } else if bytes[pos..].starts_with(b"/*") {
            pos += 2;
            let mut depth = 1;
            while pos < bytes.len() && depth > 0 {
                if bytes[pos..].starts_with(b"/*") { depth += 1; pos += 2; }
                else if bytes[pos..].starts_with(b"*/") { depth -= 1; pos += 2; }
                else { pos += 1; }
            }
        } else {
            let raw_start = if bytes[pos..].starts_with(b"br") { Some(pos + 2) }
                else if bytes[pos] == b'r' { Some(pos + 1) } else { None };
            let raw = raw_start.and_then(|mut end| {
                while end < bytes.len() && bytes[end] == b'#' { end += 1; }
                (end < bytes.len() && bytes[end] == b'"').then_some(end)
            });
            if let Some(quote) = raw {
                let hashes = quote - raw_start.unwrap();
                pos = quote + 1;
                while pos < bytes.len() {
                    if bytes[pos] == b'"' && bytes.get(pos + 1..pos + 1 + hashes).is_some_and(|tail| tail.iter().all(|byte| *byte == b'#')) {
                        pos += 1 + hashes; break;
                    }
                    pos += 1;
                }
            } else {
                let quote = if bytes[pos] == b'"' { Some(pos) }
                    else if bytes[pos] == b'b' && bytes.get(pos + 1).is_some_and(|byte| *byte == b'"' || *byte == b'\'') { Some(pos + 1) }
                    else if bytes[pos] == b'\'' { Some(pos) } else { None };
                let literal_end = quote.and_then(|quote| {
                    if bytes[quote] == b'\'' {
                        let first = *bytes.get(quote + 1)?;
                        let mut end = quote + 1;
                        if first == b'\\' {
                            end += 2;
                            if bytes.get(end - 1) == Some(&b'u') && bytes.get(end) == Some(&b'{') {
                                while end < bytes.len() && bytes[end] != b'}' { end += 1; }
                                end += 1;
                            } else if bytes.get(end - 1) == Some(&b'x') { end += 2; }
                        } else {
                            end += source.get(end..)?.chars().next()?.len_utf8();
                        }
                        return (bytes.get(end) == Some(&b'\'')).then_some(end + 1);
                    }
                    let mut end = quote + 1;
                    while end < bytes.len() && bytes[end] != b'\n' {
                        if bytes[end] == b'\\' { end += 2; continue; }
                        if bytes[end] == bytes[quote] { return Some(end + 1); }
                        end += 1;
                    }
                    None
                });
                if let Some(end) = literal_end { pos = end; }
                else if bytes[pos].is_ascii_alphanumeric() || bytes[pos] == b'_' {
                    pos += 1;
                    while pos < bytes.len() && (bytes[pos].is_ascii_alphanumeric() || bytes[pos] == b'_') { pos += 1; }
                    tokens.push(Token { text: source[start..pos].into(), line: start_line });
                } else {
                    pos += if bytes[pos..].starts_with(b"::") { 2 } else { 1 };
                    if source.is_char_boundary(start) && source.is_char_boundary(pos) {
                        tokens.push(Token { text: source[start..pos].into(), line: start_line });
                    }
                }
            }
        }
        line += bytes[start..pos].iter().filter(|byte| **byte == b'\n').count();
    }
    tokens
}

fn matching(tokens: &[Token], start: usize, open: &str, close: &str) -> usize {
    let mut depth = 0;
    for (index, token) in tokens.iter().enumerate().skip(start) {
        if token.text == open { depth += 1; }
        if token.text == close { depth -= 1; if depth == 0 { return index; } }
    }
    panic!("unmatched {open} on line {}", tokens[start].line);
}

fn is_test_cfg(tokens: &[Token]) -> bool {
    let attr: Vec<&str> = tokens.iter().map(|token| token.text.as_str()).collect();
    if attr.starts_with(&["cfg", "(", "test", ")"]) { return true; }
    if !attr.starts_with(&["cfg", "(", "any", "("]) { return false; }
    let mut depth = 0;
    for token in &attr[4..] {
        match *token {
            "(" => depth += 1,
            ")" if depth == 0 => break,
            ")" => depth -= 1,
            "test" if depth == 0 => return true,
            _ => {}
        }
    }
    false
}

fn without_tests(tokens: &[Token]) -> Vec<Token> {
    let mut result = Vec::new();
    let mut index = 0;
    while index < tokens.len() {
        if tokens[index].text == "#" && tokens.get(index + 1).is_some_and(|token| token.text == "[") {
            let end = matching(tokens, index + 1, "[", "]");
            if is_test_cfg(&tokens[index + 2..end]) {
                index = end + 1;
                let mut parens = 0;
                let mut brackets = 0;
                while index < tokens.len() {
                    match tokens[index].text.as_str() {
                        "(" => parens += 1, ")" => parens -= 1,
                        "[" => brackets += 1, "]" => brackets -= 1,
                        ";" if parens == 0 && brackets == 0 => { index += 1; break; }
                        "{" if parens == 0 && brackets == 0 => { index = matching(tokens, index, "{", "}") + 1; break; }
                        _ => {}
                    }
                    index += 1;
                }
                continue;
            }
        }
        if tokens[index].text == "mod" && tokens.get(index + 1).is_some_and(|token| matches!(token.text.as_str(), "testing" | "testkit")) {
            if tokens.get(index + 2).is_some_and(|token| token.text == "{") {
                index = matching(tokens, index + 2, "{", "}") + 1;
            } else { index += 3; }
            continue;
        }
        result.push(tokens[index].clone()); index += 1;
    }
    result
}

type UsePath = (Vec<String>, Option<String>);

fn expand_use(tokens: &[Token], index: &mut usize, prefix: &[String], out: &mut Vec<UsePath>) {
    let mut path = prefix.to_vec();
    while *index < tokens.len() {
        match tokens[*index].text.as_str() {
            "{" => {
                *index += 1;
                while *index < tokens.len() && tokens[*index].text != "}" {
                    if tokens[*index].text == "," { *index += 1; continue; }
                    expand_use(tokens, index, &path, out);
                }
                *index += 1; return;
            }
            "," | "}" | ";" => { if !path.is_empty() { out.push((path, None)); } return; }
            "as" => {
                *index += 1;
                let alias = tokens.get(*index).map(|token| token.text.clone());
                if *index < tokens.len() { *index += 1; }
                if !path.is_empty() { out.push((path, alias)); }
                return;
            }
            "::" => *index += 1,
            name => { path.push(name.to_owned()); *index += 1; }
        }
    }
    if !path.is_empty() { out.push((path, None)); }
}

fn paths(tokens: &[Token], module: &[String]) -> Vec<(String, usize)> {
    let mut result = Vec::new();
    let mut imported = BTreeMap::new();
    let mut scopes: Vec<Option<String>> = Vec::new();
    let mut index = 0;
    while index < tokens.len() {
        let token = &tokens[index];
        if token.text == "use" {
            let line = token.line;
            let mut groups = Vec::new();
            index += 1;
            expand_use(tokens, &mut index, &[], &mut groups);
            for (path, alias) in groups {
                let mut found = Vec::new();
                record_path(&path, line, module, &scopes, &mut found);
                if let Some((target, _)) = found.first().filter(|(target, _)| !target.trim_start_matches("crate::").contains("::")) {
                    let target_name = target.trim_start_matches("crate::");
                    let module_only = path.last().is_some_and(|name| name == "self" || name == target_name);
                    if module_only {
                        let name = alias.unwrap_or_else(|| target.trim_start_matches("crate::").to_owned());
                        imported.insert(name, target.clone());
                    }
                }
                result.extend(found);
            }
            continue;
        }
        if token.text == "crate" || token.text == "super" {
            let mut path = vec![token.text.clone()];
            let mut end = index + 1;
            while end + 1 < tokens.len() && tokens[end].text == "::" {
                path.push(tokens[end + 1].text.clone()); end += 2;
            }
            record_path(&path, token.line, module, &scopes, &mut result);
            index = end; continue;
        }
        if tokens.get(index + 1).is_some_and(|next| next.text == "::") {
            if let Some(target) = imported.get(&token.text) { result.push((target.clone(), token.line)); }
        }
        if token.text == "{" {
            let name = if index >= 2 && tokens[index - 2].text == "mod" { Some(tokens[index - 1].text.clone()) } else { None };
            scopes.push(name);
        } else if token.text == "}" { scopes.pop(); }
        index += 1;
    }
    result
}

fn record_path(path: &[String], line: usize, module: &[String], scopes: &[Option<String>], out: &mut Vec<(String, usize)>) {
    let mut resolved = if path.first().is_some_and(|part| part == "crate") { Vec::new() }
        else if path.first().is_some_and(|part| part == "super") {
            let mut current = module.to_vec();
            current.extend(scopes.iter().flatten().cloned());
            current
        } else { return };
    for part in path.iter().skip(usize::from(path.first().is_some_and(|part| part == "crate"))) {
        if part == "super" { resolved.pop(); }
        else if part != "self" { resolved.push(part.clone()); }
    }
    if let Some(target) = resolved.first() {
        if target != "*" { out.push((format!("crate::{}", resolved.join("::")), line)); }
    }
}

fn source_files(dir: &Path, files: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).unwrap() {
        let entry = entry.unwrap();
        let kind = entry.file_type().unwrap();
        let path = entry.path();
        let name = path.file_name().unwrap().to_string_lossy();
        if kind.is_dir() {
            if !matches!(name.as_ref(), "bin" | "tests" | "testing" | "testkit") { source_files(&path, files); }
        } else if kind.is_file() && path.extension().is_some_and(|ext| ext == "rs") && !matches!(name.as_ref(), "tests.rs" | "test_facts.rs" | "testing.rs" | "testkit.rs") && !name.ends_with("_tests.rs") {
            files.push(path);
        }
    }
}

fn test_module_files(file: &Path, tokens: &[Token]) -> Vec<PathBuf> {
    let mut result = Vec::new();
    let mut index = 0;
    while index + 1 < tokens.len() {
        if tokens[index].text == "#" && tokens[index + 1].text == "[" {
            let end = matching(tokens, index + 1, "[", "]");
            if is_test_cfg(&tokens[index + 2..end]) {
                let mut next = end + 1;
                while next + 1 < tokens.len() && tokens[next].text == "#" && tokens[next + 1].text == "[" {
                    next = matching(tokens, next + 1, "[", "]") + 1;
                }
                while next < tokens.len() && matches!(tokens[next].text.as_str(), "pub" | "unsafe") {
                    next += 1;
                    if tokens.get(next).is_some_and(|token| token.text == "(") { next = matching(tokens, next, "(", ")") + 1; }
                }
                if tokens.get(next).is_some_and(|token| token.text == "mod") && tokens.get(next + 2).is_some_and(|token| token.text == ";") {
                    let dir = if matches!(file.file_name().unwrap().to_str(), Some("mod.rs" | "lib.rs")) { file.parent().unwrap().to_path_buf() } else { file.with_extension("") };
                    let name = &tokens[next + 1].text;
                    result.push(dir.join(format!("{name}.rs")));
                    result.push(dir.join(name));
                }
            }
            index = end;
        }
        index += 1;
    }
    result
}

/// `crates/<group>/<ctx>/src/a/b.rs` as the module path `[ctx, a, b]`; a crate's `lib.rs` is `[ctx]`.
fn module_path(path: &Path) -> Vec<String> {
    let relative = path.strip_prefix("crates").unwrap();
    let mut parts: Vec<String> = relative.iter().map(|part| part.to_string_lossy().into_owned()).collect();
    assert!(GROUPS.contains(&parts.first().map(String::as_str).unwrap_or("")), "{} is not under crates/{{quas,wex,exort,common}}/<context>/src", path.display());
    parts.remove(0);
    assert_eq!(parts.get(1).map(String::as_str), Some("src"), "{} is not under crates/<group>/<context>/src", path.display());
    parts.remove(1);
    let last = parts.pop().unwrap();
    if !matches!(last.as_str(), "mod.rs" | "lib.rs") { parts.push(last.trim_end_matches(".rs").to_owned()); }
    parts
}

fn crate_dir(root: &Path, context: &str) -> Option<PathBuf> {
    GROUPS.iter().map(|group| root.join("crates").join(group).join(context)).find(|p| p.is_dir())
}

/// The tokens of a file in context `ctx` with every path made absolute the way the rules read
/// them: `crate::x` (this crate) becomes `crate::<ctx>::x`, and `kael_<other>` (another context's
/// crate) becomes `crate::<other>`.
fn normalize(tokens: Vec<Token>, ctx: &str) -> Vec<Token> {
    let mut out = Vec::with_capacity(tokens.len());
    for (index, token) in tokens.iter().enumerate() {
        let line = token.line;
        let next_is_path = tokens.get(index + 1).is_some_and(|next| next.text == "::");
        if token.text == "crate" && next_is_path {
            out.push(token.clone());
            out.push(Token { text: "::".into(), line });
            out.push(Token { text: ctx.into(), line });
        } else if let Some(other) = token.text.strip_prefix("kael_").filter(|name| *name == "testkit" || EDGES.iter().any(|(context, _)| context == name)) {
            out.push(Token { text: "crate".into(), line });
            out.push(Token { text: "::".into(), line });
            out.push(Token { text: other.into(), line });
        } else {
            out.push(token.clone());
        }
    }
    out
}

/// Every context crate's sources: `(context, files)`, the shared test kit left out.
fn context_files(root: &Path) -> Vec<(String, Vec<PathBuf>)> {
    let mut contexts = Vec::new();
    for group_entry in fs::read_dir(root.join("crates")).unwrap() {
        let group_path = group_entry.unwrap().path();
        let group_name = group_path.file_name().unwrap().to_string_lossy().into_owned();
        if group_name.starts_with('.') { continue; }
        assert!(group_path.is_dir() && GROUPS.contains(&group_name.as_str()), "crates/{group_name} sits outside {{quas, wex, exort, common}}");
        for entry in fs::read_dir(&group_path).unwrap() {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            if name.starts_with('.') || name == "testkit" || !path.join("src").is_dir() { continue; }
            let mut files = Vec::new();
            source_files(&path.join("src"), &mut files);
            files.sort();
            contexts.push((name, files));
        }
    }
    contexts.sort();
    contexts
}

/// Where a name that a context's `mod.rs` exports comes from.
#[derive(Clone, Debug)]
enum Origin {
    /// Defined or re-exported from a file in this layer.
    Layer(String),
    /// Re-exported from the front door of another context (or this one) under this name.
    Via(String, String),
}

/// The names declared `pub` at the top level of `source`: structs, enums, traits, functions,
/// constants, statics and type aliases.
fn pub_items(source: &str) -> Vec<String> {
    let mut names = Vec::new();
    for line in source.lines() {
        if !(line.starts_with("pub ") || line.starts_with("pub(")) { continue; }
        let words: Vec<&str> = line.split_whitespace().collect();
        for (index, word) in words.iter().enumerate() {
            let is_item = matches!(*word, "struct" | "enum" | "trait" | "fn" | "type" | "static")
                || (*word == "const" && words.get(index + 1).is_some_and(|next| !matches!(*next, "fn" | "unsafe" | "async")));
            if is_item {
                if let Some(name) = words.get(index + 1) {
                    let name: String = name.chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
                    if !name.is_empty() { names.push(name); }
                }
                break;
            }
            if *word == "use" || *word == "mod" { break; }
        }
    }
    names
}

/// For each context, the names its crate root (`lib.rs`) hands out (`pub use ...` and items defined there)
/// and the layer each one comes from. The rest of the crate says `crate::backend::TurnRequest`;
/// the layer rule needs to know that `TurnRequest` is a domain name.
fn front_doors(root: &Path) -> BTreeMap<String, BTreeMap<String, Origin>> {
    let mut doors = BTreeMap::new();
    for (context, _) in EDGES {
        let Some(dir) = crate_dir(root, context) else { continue };
        let Ok(text) = fs::read_to_string(dir.join("src").join("lib.rs")) else { continue };
        let tokens = without_tests(&normalize(lex(&text), context));
        let mut table: BTreeMap<String, Origin> = BTreeMap::new();
        let mut index = 0;
        while index < tokens.len() {
            if tokens[index].text != "pub" { index += 1; continue; }
            let mut at = index + 1;
            if tokens.get(at).is_some_and(|token| token.text == "(") { at = matching(&tokens, at, "(", ")") + 1; }
            match tokens.get(at).map(|token| token.text.as_str()) {
                Some("use") => {
                    let mut cursor = at + 1;
                    let mut leaves = Vec::new();
                    expand_use(&tokens, &mut cursor, &[], &mut leaves);
                    for (path, alias) in leaves {
                        let glob = path.last().is_some_and(|part| part == "*");
                        let comps: Vec<String> = path.iter().filter(|part| *part != "*").cloned().collect();
                        let (origin_context, rest): (String, Vec<String>) = match comps.first().map(String::as_str) {
                            Some("crate") if comps.len() >= 2 => (comps[1].clone(), comps[2..].to_vec()),
                            Some(_) => ((*context).to_owned(), comps.clone()),
                            None => continue,
                        };
                        let Some(first) = rest.first() else { continue };
                        if glob {
                            if layer_rank(first).is_none() { continue; }
                            let Some(origin_dir) = crate_dir(root, &origin_context) else { continue };
                            let file = origin_dir.join("src").join(format!("{}.rs", rest.join("/")));
                            for name in fs::read_to_string(file).map(|text| pub_items(&text)).unwrap_or_default() {
                                table.entry(name).or_insert(Origin::Layer(first.clone()));
                            }
                        } else {
                            let name = alias.or_else(|| comps.last().cloned()).unwrap();
                            let origin = if layer_rank(first).is_some() { Origin::Layer(first.clone()) } else { Origin::Via(origin_context, first.clone()) };
                            table.entry(name).or_insert(origin);
                        }
                    }
                    index = cursor;
                    continue;
                }
                Some("struct" | "enum" | "trait" | "fn" | "type" | "const" | "static") => {
                    if let Some(name) = tokens.get(at + 1) { table.entry(name.text.clone()).or_insert(Origin::Layer("domain".into())); }
                }
                _ => {}
            }
            index += 1;
        }
        doors.insert((*context).to_owned(), table);
    }
    doors
}

/// The layer `name` (as in `crate::<context>::<name>`) comes from, following re-exports.
fn door_layer(doors: &BTreeMap<String, BTreeMap<String, Origin>>, context: &str, name: &str, depth: usize) -> Option<String> {
    if depth > 4 { return None; }
    match doors.get(context)?.get(name)? {
        Origin::Layer(layer) => Some(layer.clone()),
        Origin::Via(other, other_name) => door_layer(doors, other, other_name, depth + 1),
    }
}

/// What a domain file may not use (T3), found in its code tokens: `serde`, `serde_json`,
/// `tokio`, the `std` modules that do IO (also inside a `use std::{..}` group), and the `Path`
/// methods that ask the disk (called with no arguments, as `Path`'s are; an injected port of
/// the same name takes the path as an argument).
fn impure_uses(tokens: &[Token]) -> Vec<(String, usize)> {
    const CRATES: &[&str] = &["serde", "serde_json", "tokio"];
    const STD_IO: &[&str] = &["fs", "env", "process", "net"];
    const DISK_METHODS: &[&str] = &["canonicalize", "is_dir", "is_file", "exists", "symlink_metadata", "read_dir", "metadata"];
    let mut out = Vec::new();
    for (i, token) in tokens.iter().enumerate() {
        let next = |n: usize| tokens.get(i + n).map(|t| t.text.as_str());
        let after_path = i > 0 && tokens[i - 1].text == "::";
        if CRATES.contains(&token.text.as_str()) && next(1) == Some("::") && !after_path {
            out.push((token.text.clone(), token.line));
        } else if token.text == "std" && next(1) == Some("::") && !after_path {
            match next(2) {
                Some(module) if STD_IO.contains(&module) => out.push((format!("std::{module}"), token.line)),
                Some("{") => {
                    let end = matching(tokens, i + 2, "{", "}");
                    for inner in &tokens[i + 3..end.min(tokens.len())] {
                        if STD_IO.contains(&inner.text.as_str()) {
                            out.push((format!("std::{}", inner.text), inner.line));
                        }
                    }
                }
                _ => {}
            }
        } else if token.text == "." && next(1).is_some_and(|m| DISK_METHODS.contains(&m)) && next(2) == Some("(") && next(3) == Some(")") {
            out.push((format!(".{}()", next(1).unwrap()), token.line));
        }
    }
    out
}

#[test]
fn front_door_names_resolve_to_the_layer_they_come_from() {
    let doors = front_doors(Path::new(env!("CARGO_MANIFEST_DIR")));
    let layer = |context: &str, name: &str| door_layer(&doors, context, name, 0);
    assert_eq!(layer("backend", "TurnRequest").as_deref(), Some("domain"));
    assert_eq!(layer("backend", "Event").as_deref(), Some("domain"));
    assert_eq!(layer("backend", "Backend").as_deref(), Some("application"));
    assert_eq!(layer("backend", "run_turn").as_deref(), Some("infrastructure"));
    assert_eq!(layer("backend", "prompt_arg").as_deref(), Some("infrastructure"));
    assert_eq!(layer("backend", "ProviderId").as_deref(), Some("domain"));
    assert_eq!(layer("backend", "PermissionRequest").as_deref(), Some("domain"));
    assert_eq!(layer("shared", "ProviderId").as_deref(), Some("domain"));
    assert_eq!(layer("backend", "NoSuchName"), None);
}

#[test]
fn architecture() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let doors = front_doors(root);
    let files: Vec<PathBuf> = context_files(root).into_iter().flat_map(|(_, files)| files).collect();
    let mut test_paths = Vec::new();
    for file in &files {
        test_paths.extend(test_module_files(file, &lex(&fs::read_to_string(file).unwrap())));
    }
    let mut violations: BTreeMap<(String, String, String, String), Vec<usize>> = BTreeMap::new();
    for file in files {
        if test_paths.iter().any(|path| file.starts_with(path)) { continue; }
        let relative = file.strip_prefix(root).unwrap();
        let module = module_path(relative);
        let context = module[0].as_str();
        assert!(EDGES.iter().any(|(name, _)| *name == context), "{} is in no known context folder", relative.display());
        let allowed = EDGES.iter().find(|(name, _)| *name == context).unwrap().1;
        let tokens = without_tests(&normalize(lex(&fs::read_to_string(&file).unwrap()), context));
        for (target, line) in paths(&tokens, &module) {
            let parts: Vec<&str> = target.trim_start_matches("crate::").split("::").collect();
            let target_context = parts[0];
            if target_context == "testkit" { continue; }
            assert!(EDGES.iter().any(|(name, _)| *name == target_context), "{}:{line}: {target} is in no known context folder", relative.display());
            let file_name = relative.to_string_lossy().into_owned();
            if target_context != context && !allowed.contains(&target_context) {
                violations.entry(("T1".into(), context.into(), file_name.clone(), format!("crate::{target_context}"))).or_default().push(line);
            }
            let target_layer = parts.get(1).and_then(|name| if layer_rank(name).is_some() { Some((*name).to_owned()) } else { door_layer(&doors, target_context, name, 0) });
            if let (Some(own), Some(layer)) = (module.get(1).and_then(|layer| layer_rank(layer)), target_layer) {
                let rank = layer_rank(&layer).unwrap();
                if own < 2 && rank > own && (target_context == context || allowed.contains(&target_context)) {
                    violations.entry(("T2".into(), context.into(), file_name, format!("crate::{target_context}::{layer}"))).or_default().push(line);
                }
            }
        }
        if module.get(1).map(String::as_str) == Some("domain") {
            for (what, line) in impure_uses(&tokens) {
                violations.entry(("T3".into(), context.into(), relative.to_string_lossy().into_owned(), what)).or_default().push(line);
            }
        }
    }
    let tests_dir = root.join("tests");
    assert!(fs::symlink_metadata(&tests_dir).unwrap().file_type().is_dir());
    let baseline_dir = tests_dir.join("architecture_baseline");
    if let Ok(metadata) = fs::symlink_metadata(&baseline_dir) { assert!(metadata.file_type().is_dir()); }
    if std::env::var_os("ARCH_BASELINE").is_some_and(|value| value == "write") {
        fs::create_dir_all(&baseline_dir).unwrap();
        for (context, _) in EDGES {
            let mut contents = String::new();
            for ((kind, owner, file, path), lines) in &violations {
                if owner == context { contents.push_str(&format!("{kind} | {file} | {path} | {}\n", lines.len())); }
            }
            let file = baseline_dir.join(format!("{context}.txt"));
            if let Ok(metadata) = fs::symlink_metadata(&file) { assert!(metadata.file_type().is_file()); }
            fs::write(file, contents).unwrap();
        }
        return;
    }
    let mut expected = BTreeSet::new();
    for entry in fs::read_dir(&baseline_dir).unwrap() {
        let entry = entry.unwrap();
        assert!(entry.file_type().unwrap().is_file(), "baseline must be a regular file: {}", entry.path().display());
        let name = entry.file_name().to_string_lossy().into_owned();
        assert!(EDGES.iter().any(|(context, _)| name == format!("{context}.txt")), "unexpected baseline file: {name}");
    }
    for (context, _) in EDGES {
        let file = baseline_dir.join(format!("{context}.txt"));
        let contents = fs::read_to_string(&file).unwrap_or_else(|error| panic!("{}: {error}", file.display()));
        for line in contents.lines() {
            assert!(expected.insert((context.to_string(), line.to_string())), "duplicate baseline line: {line}");
        }
    }
    let mut errors = Vec::new();
    for ((kind, context, file, path), lines) in &violations {
        let entry = format!("{kind} | {file} | {path} | {}", lines.len());
        if !expected.remove(&(context.clone(), entry)) { errors.push(format!("{file}:{}: {kind} unexpected {path} ({} occurrences)", lines[0], lines.len())); }
    }
    for (context, entry) in expected { errors.push(format!("stale {context} baseline: {entry}")); }
    assert!(errors.is_empty(), "architecture violations:\n{}", errors.join("\n"));
}

#[test]
fn lexer_removes_comments_and_literals_but_keeps_lifetimes() {
    let source = r###"use crate::real; // crate::line
/* crate::block /* crate::nested */ */ /// crate::doc
let a = "crate::string \\\""; let b = b"crate::bytes";
let c = r##"crate::raw \""##; let d = br#"crate::raw_bytes"#;
let e = 'x'; let f = b'\n'; let g = '\''; let h = ' '; let i = ','; let j = '\u{1f600}'; fn f<'a>(x: &'a str) { crate::live(); }
"###;
    let tokens = lex(source);
    let text = tokens.iter().map(|token| token.text.as_str()).collect::<Vec<_>>().join(" ");
    assert!(text.contains("crate :: real"));
    assert!(text.contains("crate :: live"));
    assert!(text.contains("' a"));
    for absent in ["line", "block", "nested", "doc", "string", "bytes", "raw", "raw_bytes"] { assert!(!text.contains(absent), "{text}"); }
}

#[test]
fn expands_nested_use_groups_and_aliases() {
    let tokens = lex("crate::a::{b::{C, D as Other}, e::F, self};");
    let mut index = 0;
    let mut result = Vec::new();
    expand_use(&tokens, &mut index, &[], &mut result);
    let rendered: Vec<_> = result.iter().map(|(path, alias)| (path.join("::"), alias.as_deref())).collect();
    assert_eq!(rendered, vec![("crate::a::b::C".into(), None), ("crate::a::b::D".into(), Some("Other")), ("crate::a::e::F".into(), None), ("crate::a::self".into(), None)]);
}

#[test]
fn skips_test_items_and_resolves_super() {
    let tokens = without_tests(&lex("#[cfg(test)] mod tests { crate::hidden(); } #[cfg(any(test, feature = \"testing\"))] fn f() { crate::hidden(); } mod testing { crate::hidden(); } #[cfg(any(not(test), feature = \"testing\"))] fn live() { crate::visible(); } mod nested { use super::super::{other::Thing, third}; }"));
    let found = paths(&tokens, &["one".into()]);
    assert_eq!(found, vec![("crate::visible".into(), 1), ("crate::other::Thing".into(), 1), ("crate::third".into(), 1)]);
}

#[test]
fn collects_bare_imported_modules_and_test_files() {
    let source = "#[cfg(test)] pub(crate) mod helpers; use crate::other as renamed; use crate::third::{self, Item}; renamed::run(); third::run();";
    let tokens = lex(source);
    assert_eq!(test_module_files(Path::new("src/example.rs"), &tokens), vec![PathBuf::from("src/example/helpers.rs"), PathBuf::from("src/example/helpers")]);
    assert_eq!(test_module_files(Path::new("src/lib.rs"), &tokens), vec![PathBuf::from("src/helpers.rs"), PathBuf::from("src/helpers")]);
    assert_eq!(paths(&without_tests(&tokens), &["example".into()]), vec![("crate::other".into(), 1), ("crate::third".into(), 1), ("crate::third::Item".into(), 1), ("crate::other".into(), 1), ("crate::third".into(), 1)]);
}

#[test]
fn finds_what_domain_code_may_not_use() {
    let source = "use serde::Serialize; use std::{collections::HashMap, fs}; fn f(p: &Path) { std::env::var(\"X\"); tokio::time::sleep(d); p.is_dir(); facts.is_dir(p); p.join(\"a\"); my::serde::x(); }";
    let found: Vec<String> = impure_uses(&lex(source)).into_iter().map(|(what, _)| what).collect();
    assert_eq!(found, ["serde", "std::fs", "std::env", "tokio", ".is_dir()"]);
    assert!(impure_uses(&without_tests(&lex("#[cfg(test)] mod tests { use std::fs; }"))).is_empty(), "test code may");
}

#[test]
fn crate_dependencies_follow_the_context_map() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    for (context, _) in context_files(root) {
        let dir = crate_dir(root, &context).unwrap_or_else(|| panic!("crate {context} not found under crates/{{quas,wex,exort,common}}"));
        let manifest = fs::read_to_string(dir.join("Cargo.toml")).unwrap();
        let allowed = EDGES.iter().find(|(name, _)| *name == context).unwrap_or_else(|| panic!("{} is no context of the map", dir.display())).1;
        let mut section = String::new();
        for line in manifest.lines().map(str::trim) {
            if line.starts_with('[') { section = line.to_owned(); continue; }
            let Some(dep) = line.split_whitespace().next().and_then(|word| word.strip_prefix("kael-")) else { continue };
            if section == "[dependencies]" {
                assert!(allowed.contains(&dep), "{}/Cargo.toml depends on kael-{dep}, which the context map does not allow", dir.display());
            } else if section == "[dev-dependencies]" {
                assert!(dep == "testkit" || allowed.contains(&dep), "{}/Cargo.toml dev-depends on kael-{dep}, which the context map does not allow", dir.display());
            }
        }
    }
}

#[test]
fn crates_live_inside_quas_wex_exort_or_common() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut seen_groups = BTreeSet::new();
    for entry in fs::read_dir(root.join("crates")).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if name.starts_with('.') { continue; }
        assert!(path.is_dir(), "unexpected file directly under crates/: {name}");
        assert!(GROUPS.contains(&name.as_str()), "crates/{name} must live inside one of quas, wex, exort, or common");
        seen_groups.insert(name);
        for member in fs::read_dir(&path).unwrap() {
            let member_path = member.unwrap().path();
            if member_path.file_name().is_some_and(|n| n.to_string_lossy().starts_with('.')) { continue; }
            assert!(member_path.is_dir() && member_path.join("Cargo.toml").is_file(), "expected crate with Cargo.toml at {}", member_path.display());
        }
    }
    for group in GROUPS {
        assert!(seen_groups.contains(*group), "missing crate group crates/{group}");
    }
}

/// The version is written twice: in `[package]` (what a release bumps, and what `/update` of an
/// installed copy reads) and in `[workspace.package]` (what every context crate takes, so their
/// `CARGO_PKG_VERSION` is the program's). The two must agree.
#[test]
fn the_package_and_workspace_versions_agree() {
    let manifest = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml")).unwrap();
    let version_in = |section: &str| {
        let mut current = "";
        for line in manifest.lines().map(str::trim) {
            if line.starts_with('[') { current = line; continue; }
            if current == section {
                if let Some(value) = line.strip_prefix("version").map(str::trim_start).and_then(|rest| rest.strip_prefix('=')) {
                    return Some(value.trim().trim_matches('"').to_owned());
                }
            }
        }
        None
    };
    let package = version_in("[package]").expect("[package] has a version");
    assert_eq!(Some(package.clone()), version_in("[workspace.package]"), "bump both versions in Cargo.toml");
    assert_eq!(package, env!("CARGO_PKG_VERSION"));
}
