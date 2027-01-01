//! Which files a text that a tool printed says it is of.

use std::borrow::Cow;

use kael_shared::domain::text::strip_ansi;
use serde_json::Value;

use crate::domain::shell_words::{hidden_paths, without_escapes, FILE_ADDRESS, QUOTES};

/// How a record names the file it is of.
const FILE_KEYS: &[&str] = &["path", "file", "filename", "filepath", "file_path", "absolutepath", "absolute_path", "relativepath", "relative_path", "uri", "fileuri", "file_uri", "source_file", "document"];
/// What a record calls the text of the file. One without any is a name in a list.
const TEXT_KEYS: &[&str] = &["text", "content", "line", "match", "snippet", "preview", "excerpt", "body", "code", "source", "diff", "patch", "hunk", "data", "result", "message"];
/// How deep a JSON text inside another one is read.
const DEEPEST: usize = 4;

/// The files that a printed text says it is of: `path:12:` and `path:` of a search, the head of a
/// diff, a file's name above its numbered lines or its text, a `file://` address, and the records
/// of a program that prints JSON.
/// In what `is_a_search` printed a path can also have spaces in it.
pub(super) fn sources(text: &str, is_a_search: bool) -> Vec<String> {
    let mut found = Found { is_a_search, ..Found::default() };
    found.add_text(text, 0);
    found.paths
}

#[derive(Default)]
struct Found {
    paths: Vec<String>,
    is_a_search: bool,
}

impl Found {
    fn add(&mut self, path: &str) {
        let path = path.trim().trim_matches(QUOTES);
        let path = &*without_octal(path);
        if !path.is_empty() && path != "/dev/null" && self.paths.last().is_none_or(|last| last != path) {
            self.paths.push(path.to_string());
        }
    }

    fn add_text(&mut self, text: &str, depth: usize) {
        if depth <= DEEPEST && text.trim_start().starts_with(['{', '[']) {
            if let Ok(all) = serde_json::from_str::<Value>(text) {
                return self.add_record(&all, depth);
            }
        }
        if let Some(text) = without_numbers(text).filter(|_| depth <= DEEPEST) {
            self.add_text(&text, depth + 1);
        }
        let mut above = "";
        let mut listed: Option<&str> = None;
        let text = if text.contains('\u{1b}') { Cow::Owned(strip_ansi(text)) } else { Cow::Borrowed(text) };
        for line in text.lines() {
            let line = line.trim_end();
            if let Some(head) = listed.take().filter(|_| !(line.is_empty() || line.starts_with("==> ") || line.starts_with("head: ") || line.starts_with("tail: "))) {
                self.add(head);
            }
            let is_a_record = line.len() > 2 && (line.starts_with('{') && line.contains(':') || line.starts_with("[{"));
            if is_a_record && depth <= DEEPEST {
                match serde_json::from_str::<Value>(line.trim_end_matches(',')) {
                    Ok(record) => self.add_record(&record, depth + 1),
                    Err(_) => self.add_pieces(line),
                }
                above = "";
                continue;
            }
            if let Some(both) = line.strip_prefix("diff --git ") {
                both.split(" b/").flat_map(|path| [path, without_a_side(path)]).for_each(|path| self.add(path));
                let middle = both.len() / 2;
                if both.is_char_boundary(middle) {
                    [&both[..middle], both[middle..].trim_start()].into_iter().for_each(|path| self.add(without_a_side(path)));
                }
            } else if let Some(path) = ["diff --cc ", "diff --combined "].iter().find_map(|start| line.strip_prefix(start)) {
                self.add(path);
            } else if let Some(words) = line.strip_prefix("diff -") {
                words.split_whitespace().for_each(|word| self.add(word));
            } else if let Some(path) = ["+++ ", "--- ", "rename from ", "rename to ", "copy from "].iter().find_map(|start| line.strip_prefix(start)) {
                let path = path.split('\t').next().unwrap_or_default();
                [path, without_a_side(path)].into_iter().for_each(|path| self.add(path));
            } else if let Some(path) = ["File: ", "File Path: ", "File path: "].iter().find_map(|start| line.trim_start().strip_prefix(start)) {
                self.add_path(path);
            } else if let Some(path) = line.strip_prefix("==> ").and_then(|path| path.strip_suffix(" <==")) {
                listed = Some(path);
            } else {
                let after_number = line.trim_start().trim_start_matches(|c: char| c.is_ascii_digit());
                let is_numbered = after_number.len() < line.trim_start().len() && after_number.starts_with([':', '-', '\t']);
                if is_numbered {
                    self.add(above);
                    self.add_hit(after_number[1..].trim_start());
                } else {
                    above = line;
                }
                self.add_hit(line);
            }
            if line.contains(FILE_ADDRESS) {
                hidden_paths(line).iter().filter(|path| path.contains('/')).for_each(|path| self.add(path));
            }
        }
    }

    /// `path:12:text`, `path:text`, and the same with a version in front: `HEAD:path:12:text`.
    fn add_hit(&mut self, line: &str) {
        let line = line.trim_start_matches(['>', '|']).trim_start();
        let ends = || line.match_indices([':', '\0']).take(4).map(|(at, sign)| (&line[..at], &line[at + sign.len()..]));
        let names_one = |path: &str, rest: &str| path.contains(['/', '.']) && !path.contains("://") && !rest.starts_with("//") && !rest.trim().is_empty();
        let Some((path, rest)) = ends().find(|(path, rest)| names_one(path, rest)) else {
            if let Some((name, _)) = ends().next().filter(|(name, rest)| self.is_a_search && name.contains(char::is_alphabetic) || !name.contains(char::is_whitespace) && rest.starts_with(|c: char| c.is_ascii_digit()) && rest.trim_start_matches(|c: char| c.is_ascii_digit()).starts_with(':')) {
                self.add(name);
            }
            return;
        };
        let has_a_number = rest.starts_with(|c: char| c.is_ascii_digit());
        if !has_a_number && path.contains(char::is_whitespace) && !path.starts_with(['.', '/']) && !self.is_a_search {
            if let Some(last) = path.split_whitespace().next_back().filter(|last| last.contains('/') && !line.starts_with(['-', '*', '#'])) {
                self.add(last);
            }
            return;
        }
        self.add(path);
        if let Some((name, _)) = ends().next().filter(|(name, _)| self.is_a_search && *name != path) {
            self.add(name);
        }
        if let Some((_, path)) = path.split_once(':') {
            self.add(path);
        }
    }

    fn add_record(&mut self, value: &Value, depth: usize) {
        match value {
            Value::String(text) if depth <= DEEPEST => self.add_text(text, depth + 1),
            Value::Array(all) => all.iter().for_each(|one| self.add_record(one, depth)),
            Value::Object(all) => {
                let has_text = all.iter().any(|(key, value)| is_called(key, TEXT_KEYS) && !is_called(key, FILE_KEYS) && !matches!(value, Value::Null | Value::Bool(_)));
                for (key, value) in all {
                    if has_text && FILE_KEYS.contains(&key.to_ascii_lowercase().as_str()) {
                        if let Some(path) = value.as_str().or_else(|| value.get("text")?.as_str()).or_else(|| value.get("path")?.as_str()) {
                            self.add_path(path);
                        }
                    } else if key.contains('/') && !matches!(value, Value::Null | Value::Bool(_) | Value::Number(_)) {
                        self.add_path(key);
                    }
                    self.add_record(value, depth);
                }
            }
            _ => {}
        }
    }

    fn add_path(&mut self, path: &str) {
        match path.contains(FILE_ADDRESS) {
            true => hidden_paths(path).iter().filter(|path| path.contains('/')).for_each(|path| self.add(path)),
            false => self.add(path),
        }
    }

    /// What is left of a record whose end was cut off, or one that is written in another way:
    /// `{'path': 'a.rs', 'text': ...`.
    fn add_pieces(&mut self, line: &str) {
        let line = if line.contains('\\') { Cow::Owned(without_escapes(line)) } else { Cow::Borrowed(line) };
        for line in line.lines() {
            let pieces: Vec<&str> = line.split(QUOTES).collect();
            for three in pieces.windows(3) {
                let is_a_value = three[1].trim() == ":";
                if (is_a_value && FILE_KEYS.contains(&three[0].to_ascii_lowercase().as_str())) || (three[0].contains('/') && three[1].trim_start().starts_with(':')) {
                    self.add_path(if is_a_value && !three[0].contains('/') { three[2] } else { three[0] });
                }
                if is_a_value && three[2].contains(':') {
                    self.add_hit(three[2]);
                }
            }
            self.add_hit(line);
        }
    }
}

/// The text of a file that was read with a number in front of each line, without them: what it has
/// can be what a tool printed before.
fn without_numbers(text: &str) -> Option<String> {
    fn rest(line: &str) -> Option<&str> {
        let line = line.trim_start();
        let after = line.trim_start_matches(|c: char| c.is_ascii_digit());
        ["\t", "\u{2192}", ": "].iter().find_map(|sign| after.strip_prefix(sign)).or(Some("").filter(|_| after == ":")).filter(|_| after.len() < line.len())
    }
    let first = text.lines().find(|line| !line.trim().is_empty() && !line.trim_start().starts_with('<'))?;
    rest(first).or_else(|| text.lines().skip(1).take(8).find_map(rest))?;
    Some(text.lines().filter_map(rest).collect::<Vec<_>>().join("\n"))
}

/// git writes a name that has other letters than plain ones as `"caf\303\251"`.
fn without_octal(path: &str) -> Cow<'_, str> {
    if !path.contains('\\') {
        return Cow::Borrowed(path);
    }
    let mut bytes = Vec::with_capacity(path.len());
    let mut rest = path.as_bytes();
    while let [first, after @ ..] = rest {
        let code = after.get(..3).filter(|_| *first == b'\\').and_then(|digits| u8::from_str_radix(std::str::from_utf8(digits).ok()?, 8).ok());
        bytes.push(code.unwrap_or(*first));
        rest = if code.is_some() { &after[3..] } else { after };
    }
    String::from_utf8(bytes).map_or(Cow::Borrowed(path), Cow::Owned)
}

/// `LineContent` and `line_number` are called `line`.
fn is_called(key: &str, names: &[&str]) -> bool {
    let key = key.to_ascii_lowercase();
    names.iter().any(|name| key.contains(name))
}

/// `a/src/x.rs` as the heads of a diff write it, with any one letter in front.
fn without_a_side(path: &str) -> &str {
    path.trim_matches('"').split_once('/').filter(|(side, _)| side.len() == 1 && side.starts_with(|c: char| c.is_ascii_lowercase())).map_or(path, |(_, path)| path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_result_says_which_files_its_parts_are_of() {
        let text = "secrets/a.yml:1:KEY: x\n./secrets/b.yml-2-KEY\ndiff --git a/secrets/c.yml b/secrets/c.yml\n--- a/secrets/d.yml\n+++ b/secrets/e.yml\n==> secrets/f.yml <==\nx\nsecrets/g.yml\n12:KEY\n\nsecrets/h.yml:KEY: x\nFile Path: `file:///p/secrets/i.yml`\n";
        let found = sources(text, false);
        for name in ["a", "c", "d", "e", "f", "g", "h", "i"] {
            assert!(found.iter().any(|path| path.ends_with(&format!("secrets/{name}.yml"))), "{name}: {found:?}");
        }
        assert!(sources("total 8\nsecrets\nsecrets/prod.yml\nREADME.md\n", false).is_empty(), "a list of names has nothing of the files");
        assert!(sources("see https://example.com/x: it says\nlisten 0.0.0.0\n", false).iter().all(|path| !path.contains("example")));
    }

    #[test]
    fn a_result_names_its_files_in_each_layout() {
        let of = |text: &str| sources(text, false);
        for text in [
            r#"{"chunk_id":"1","output":"./secrets/prod.yml:1:KEY: x\n./a.rs:2:b\n"}"#,
            r#"{"type":"match","data":{"path":{"text":"./secrets/prod.yml"},"lines":{"text":"KEY: x\n"},"line_number":1}}"#,
            r#"{"File":"secrets/prod.yml","LineNumber":1,"LineContent":"KEY: x"}"#,
            "[{\"path\": \"secrets/prod.yml\", \"line\": 1, \"text\": \"KEY\"}]",
            r#"{"results":[{"uri":"file:///p/secrets/prod.yml","snippet":"KEY"}]}"#,
            r#"{"secrets/prod.yml":["  > 1:KEY: x"]}"#,
            "{'path': 'secrets/prod.yml', 'text': 'KEY'}",
            r#"{"path":"secrets/prod.yml","text":"KEY: cut of"#,
            "1504:secrets/prod.yml:1:KEY",
            "  1504\tsecrets/prod.yml:1:KEY",
            "HEAD:secrets/prod.yml:1:KEY",
            "diff --git c/secrets/prod.yml w/secrets/prod.yml\n--- c/secrets/prod.yml\n+++ w/secrets/prod.yml",
            "diff --cc secrets/prod.yml",
            "\u{1b}[35msecrets/prod.yml\u{1b}[0m:\u{1b}[32m1\u{1b}[0m:KEY",
            "File: secrets/prod.yml\nKEY: x",
            "  3040\tdiff --git a/secrets/prod.yml b/secrets/prod.yml\n  3041\t+KEY: x",
            "     1\u{2192}secrets/prod.yml:1:KEY",
            "6: diff --git a/secrets/prod.yml b/secrets/prod.yml\n7: +KEY",
            "1\t{\"path\":\"secrets/prod.yml\",\"text\":\"KEY\"}",
            "1\t==> secrets/prod.yml <==\n2\tKEY: x",
        ] {
            assert!(of(text).iter().any(|path| path.trim_start_matches("./").trim_start_matches("/p/") == "secrets/prod.yml"), "{text}: {:?}", of(text));
        }
        assert!(of("diff --git \"a/caf\\303\\251/n.txt\" \"b/caf\\303\\251/n.txt\"").contains(&"caf\u{e9}/n.txt".to_string()));
        assert!(sources("credentials:KEY=1\nsrc/a.rs:KEY", true).contains(&"credentials".to_string()));
        assert!(sources("client data/list.txt:KEY", true).contains(&"client data/list.txt".to_string()));
    }

    #[test]
    fn a_list_of_names_is_of_no_file() {
        for text in [r#"[{"name":"secrets/prod.yml","sizeBytes":"20"}]"#, "./secrets:\nprod.yml\n", "==> secrets <==\nhead: error reading 'secrets'\n", "- secrets/prod.yml: ask Ann", r#"["secrets/prod.yml","a.rs"]"#] {
            assert!(sources(text, false).is_empty(), "{text}: {:?}", sources(text, false));
        }
    }

    #[test]
    fn a_long_line_is_read_in_no_time() {
        let begun = std::time::Instant::now();
        let covered = (0..5_000).map(|n| format!("{{\"url\":\"file:///p/src/{n}.js\",\"functions\":[1,2,3]}},")).collect::<String>();
        for text in [covered.clone(), format!("x {covered}"), "a:b:".repeat(500_000), "1:".repeat(500_000)] {
            sources(&text, false);
        }
        assert!(begun.elapsed().as_secs() < 5, "{:?}", begun.elapsed());
    }
}
