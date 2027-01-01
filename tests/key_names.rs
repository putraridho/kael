//! Every key Kael names on screen comes from `kael_shared::domain::kbd`, so that it has one name
//! everywhere, and a Mac's own on a Mac. This reads the source of every crate and finds the
//! strings that spell a key themselves.

use std::path::{Path, PathBuf};

/// Where keys are spelled for good reason: a file (from the repository's root), the text of the
/// string (all of it, or a part that no other string there has), and why.
const ALLOWED: &[(&str, &str, &str)] = &[
    ("crates/common/tui/src/input/keymap.rs", "", "the file of the person's own keys is read the same on every system"),
    ("crates/common/tui/src/tty/terminal_setup.rs", "", "what goes into a terminal's own settings, in its words"),
    ("crates/common/tui/src/render/highlight/spec.rs", "del", "a word of Python"),
    ("crates/common/approval/src/domain/auto_guard/code.rs", "del", "a word of Python"),
    ("crates/common/approval/src/domain/auto_guard/lasting/tables.rs", "del", "a command of helm"),
    ("crates/common/approval/src/domain/auto_guard/programs.rs", "del", "a command of Windows"),
    ("crates/quas/routing/src/domain/prompt_route/shape.rs", "tab", "a word of a request"),
    ("crates/quas/routing/src/domain/prompt_route/team.rs", "tab", "a word of a request"),
    ("crates/common/tui/src/app/party_board.rs", "↑", "rows above, not the key"),
    ("crates/common/tui/src/app/party_board.rs", "↓", "rows below, not the key"),
    ("crates/common/tui/src/app/party_chat.rs", "↑", "rows above, not the key"),
    ("crates/common/tui/src/app/party_chat.rs", "↓", "rows below, not the key"),
    ("crates/common/tui/src/views/agent_view.rs", "↑", "rows above, not the key"),
    ("crates/common/tui/src/views/agent_view.rs", "↓", "rows below, not the key"),
    ("crates/common/tui/src/views/agent_orch/decision.rs", "↑", "a stronger model, not the key"),
    ("crates/common/tui/src/render/picker.rs", "tab", "a tab of the sheet, not the key"),
    ("crates/common/tui/src/repl/plugin_lines.rs", "Enter the same line again", "the verb"),
    ("crates/common/tui/src/repl/skipped_cmds.rs", "Enter {label} once more", "the verb"),
    ("crates/common/tui/src/views/frontend_view/elicitation.rs", "Enter a number", "the verb"),
    ("crates/common/tui/src/views/frontend_view/elicitation.rs", "Enter a whole number", "the verb"),
    ("crates/wex/backend/src/domain/elicitation.rs", "Enter ", "the verb"),
    ("crates/wex/orchestration/src/application/delegator/piloted.rs", " ⏎ ", "where a line of the command ended"),
];

/// Signs that stand for keys, and the names that are never anything else in a string.
const SIGNS: &[&str] = &["⏎", "↵", "⌫", "⌦", "⇧", "⌃", "⌥", "⌘", "⇥", "⎋", "␣", "↑↓", "←→", "↑/↓", "↑ / ↓", "←/→", "← / →"];
const WORDS: &[&str] = &[
    "Enter", "Esc", "esc", "Escape", "Backspace", "backspace", "PgUp", "PgDn", "pgup", "pgdn", "PageUp", "PageDown",
];
/// Ordinary words too: a key only where they are the whole string.
const ALONE: &[&str] = &["enter", "tab", "Tab", "space", "Space", "del", "Del", "←", "↑", "↓"];
const HELD: &[&str] = &["ctrl", "control", "alt", "shift", "option", "opt", "cmd", "command", "meta", "super"];
const AFTER_HELD: &[&str] = &["enter", "return", "tab", "space", "esc", "del", "backspace", "delete", "home", "end", "up", "down", "click", "drag"];

/// What in `text` names a key, if anything. `{esc}` is a value that `format!` puts there, and
/// `/escape`, `esc_x` and `\u{..}` are no words of a sentence.
fn key_in(text: &str) -> Option<String> {
    if let Some(sign) = SIGNS.iter().find(|sign| text.contains(**sign)) {
        return Some((*sign).to_string());
    }
    if ALONE.contains(&text) {
        return Some(text.to_string());
    }
    let words: Vec<(usize, &str)> = words(text);
    for (i, (at, word)) in words.iter().enumerate() {
        let is_value = text[..*at].ends_with('{') && text[at + word.len()..].starts_with('}');
        if WORDS.contains(word) && !is_value && !text[..*at].ends_with(['/', '\\']) {
            return Some((*word).to_string());
        }
        if HELD.contains(&word.to_lowercase().as_str()) {
            let rest = &text[at + word.len()..];
            let Some(joint) = rest.chars().next().filter(|c| matches!(c, '-' | '+' | ' ')) else { continue };
            let after = &rest[joint.len_utf8()..];
            let pressed = match words.get(i + 1).filter(|(next, _)| *next == at + word.len() + 1) {
                Some((_, next)) => (next.chars().count() == 1 && !(joint == ' ' && matches!(*next, "a" | "A" | "I"))) || (AFTER_HELD.contains(&next.to_lowercase().as_str()) && joint != ' '),
                None => joint != ' ' && after.starts_with(['.', ',', '/', '↑', '↓', '←', '→']),
            };
            if pressed && !text[..*at].ends_with(['-', '/', '_']) {
                return Some(text[*at..].chars().take(word.len() + 6).collect());
            }
        }
    }
    None
}

/// The words of `text` (letters, digits and `_`) and where each starts.
fn words(text: &str) -> Vec<(usize, &str)> {
    let mut found = Vec::new();
    let mut from = None;
    for (at, c) in text.char_indices().chain([(text.len(), ' ')]) {
        match (c.is_alphanumeric() || c == '_', from) {
            (true, None) => from = Some(at),
            (false, Some(start)) => {
                found.push((start, &text[start..at]));
                from = None;
            }
            _ => {}
        }
    }
    found
}

/// The string literals of Rust `source` with the line each starts on; comments are left out.
/// A character (`'"'`, `'\''`, `'\u{1b}'`) is no string, and a lifetime has no closing quote. An
/// escape reads as a space, not as part of the word next to it: `\nEsc` starts with Esc.
fn strings(source: &str) -> Vec<(usize, String)> {
    let chars: Vec<char> = source.chars().collect();
    let at = |i: usize| chars.get(i).copied().unwrap_or('\0');
    let (mut found, mut i, mut line) = (Vec::new(), 0, 1);
    while i < chars.len() {
        match at(i) {
            '\n' => line += 1,
            '/' if at(i + 1) == '/' => {
                while i < chars.len() && at(i) != '\n' {
                    i += 1;
                }
                continue;
            }
            '/' if at(i + 1) == '*' => {
                let mut depth = 0;
                while i < chars.len() {
                    match (at(i), at(i + 1)) {
                        ('/', '*') => (depth, i) = (depth + 1, i + 1),
                        ('*', '/') => (depth, i) = (depth - 1, i + 1),
                        ('\n', _) => line += 1,
                        _ => {}
                    }
                    i += 1;
                    if depth == 0 {
                        break;
                    }
                }
                continue;
            }
            '\'' if at(i + 1) == '\\' => {
                i += 3;
                while i < chars.len() && at(i) != '\'' {
                    i += 1;
                }
            }
            '\'' if at(i + 2) == '\'' => i += 2,
            'r' if matches!(at(i + 1), '"' | '#') && (i == 0 || !(at(i - 1).is_alphanumeric() || at(i - 1) == '_') || at(i - 1) == 'b') => {
                let hashes = (i + 1..).take_while(|n| at(*n) == '#').count();
                if at(i + 1 + hashes) == '"' {
                    let (start, mut end) = (i + 2 + hashes, i + 2 + hashes);
                    let from = line;
                    while end < chars.len() && !(at(end) == '"' && (1..=hashes).all(|n| at(end + n) == '#')) {
                        line += usize::from(at(end) == '\n');
                        end += 1;
                    }
                    found.push((from, chars[start..end.min(chars.len())].iter().collect()));
                    i = end + hashes;
                }
            }
            '"' => {
                let from = line;
                let mut text = String::new();
                i += 1;
                while i < chars.len() && at(i) != '"' {
                    line += usize::from(at(i) == '\n');
                    if at(i) == '\\' {
                        line += usize::from(at(i + 1) == '\n');
                        text.push(if at(i + 1) == '\\' { '\\' } else { ' ' });
                        i += 2;
                        continue;
                    }
                    text.push(at(i));
                    i += 1;
                }
                found.push((from, text));
            }
            _ => {}
        }
        i += 1;
    }
    found
}

/// `source` with the lines of its inline test modules emptied, so that line numbers stay.
fn without_tests(source: &str) -> String {
    let lines: Vec<&str> = source.lines().collect();
    let (mut kept, mut i) = (Vec::with_capacity(lines.len()), 0);
    while i < lines.len() {
        let indent = &lines[i][..lines[i].len() - lines[i].trim_start().len()];
        let is_test = lines[i].trim_start().starts_with("#[cfg(test)]") || lines[i].trim_start().starts_with("#[cfg(any(test");
        let opens = is_test.then(|| (i + 1..lines.len()).find(|n| !lines[*n].trim_start().starts_with("#["))).flatten().filter(|n| lines[*n].contains("mod ") && lines[*n].ends_with('{'));
        let closes = opens.and_then(|open| (open..lines.len()).find(|n| lines[*n].strip_prefix(indent) == Some("}")));
        match closes {
            Some(close) => {
                kept.resize(close + 1, "");
                i = close + 1;
            }
            None => {
                kept.push(lines[i]);
                i += 1;
            }
        }
    }
    kept.join("\n")
}

fn rust_files(dir: &Path, files: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        if path.is_dir() {
            if !matches!(name.as_str(), "tests" | "kbd" | "testkit" | "target") {
                rust_files(&path, files);
            }
        } else if name.ends_with(".rs") && !matches!(name.as_str(), "tests.rs" | "test_facts.rs") && !name.ends_with("_tests.rs") {
            files.push(path);
        }
    }
}

#[test]
fn every_key_on_screen_is_named_by_kbd() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    rust_files(&root.join("src"), &mut files);
    for group in ["quas", "wex", "exort", "common"] {
        for context in std::fs::read_dir(root.join("crates").join(group)).unwrap() {
            let src = context.unwrap().path().join("src");
            if src.is_dir() && !src.ends_with("testkit/src") {
                rust_files(&src, &mut files);
            }
        }
    }
    assert!(files.len() > 300, "only {} files were read", files.len());
    files.sort();

    let mut unused: Vec<_> = ALLOWED.iter().collect();
    let mut spelled = Vec::new();
    for file in files {
        let name = file.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/");
        for (line, text) in strings(&without_tests(&std::fs::read_to_string(&file).unwrap())) {
            let Some(key) = key_in(&text) else { continue };
            let fits = |allowed: &(&str, &str, &str)| allowed.0 == name && if ALONE.contains(&allowed.1) { allowed.1 == text } else { text.contains(allowed.1) };
            if ALLOWED.iter().any(fits) {
                unused.retain(|allowed| !fits(allowed));
            } else {
                spelled.push(format!("{name}:{line}: `{}` in {text:?}", key.trim()));
            }
        }
    }
    assert!(spelled.is_empty(), "take the key's name from kael_shared::domain::kbd (`cap`, `word`, `text!`):\n{}", spelled.join("\n"));
    assert!(unused.is_empty(), "ALLOWED has entries for nothing: {unused:?}");
}

#[test]
fn finds_keys_and_not_the_words_that_look_like_them() {
    for text in [
        "⏎ runs it", "[esc] close", "Press Ctrl-C again", "ctrl o", "Alt-Enter", "Shift+Tab mode", "shift-tab", "Ctrl-.", "Alt-↑↓", "ctrl+c", "enter", "Enter opens it.", "↑↓ choose",
        "stop it with Esc first", "Option-G", "cmd+k", "PgUp PgDn",
    ] {
        assert!(key_in(text).is_some(), "{text}");
    }
    for text in ["{esc} stops it", "center", "--no-alt-screen", "a command a day", "option a", "../escape.md", "the space it takes", "alternate", "tabs", "→ route", "y", "/new", "command-line", "shift work"] {
        assert_eq!(key_in(text), None, "{text}");
    }
}

#[test]
fn reads_strings_and_leaves_out_comments_and_tests() {
    let source = "// \"Esc\"\nlet a = \"x\\\"Esc\"; /* \"Tab\" /* */ \"Alt-A\" */ let c = '\"'; let l: &'a str = r#\"raw \"Esc\"\"#;\n#[cfg(test)]\nmod tests {\n    let b = \"Ctrl-C\";\n}\nlet d = \"last\";";
    let found = strings(&without_tests(source));
    assert_eq!(found, [(2, "x Esc".to_string()), (2, "raw \"Esc\"".to_string()), (7, "last".to_string())]);
}
