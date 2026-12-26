//! The words a command gets once the shell has filled them in, as far as that is known without
//! running anything: variables that the command set itself, what a substitution prints, `{a,b}`.

use std::collections::HashMap;
use std::path::Path;

use crate::domain::grantable::expand_braces_checked;

use super::places::Ground;
use super::script::{self, Token};

/// How many values one word is followed through (`for f in a b c`, `{a,b}`).
pub(super) const MAX_VALUES: usize = 256;
/// How long all of them together may get (`A=$A$A; A=$A$A; ...`).
const MAX_LENGTH: usize = 64 * 1024;
/// How many variables one word is filled in with, one inside the other or side by side.
const MAX_ROUNDS: usize = 16;
/// A word with more of them is a text, and no name of a file.
const MAX_REFERENCES: usize = 200;
/// A text longer than this names no file and is no command.
const MAX_TEXT: usize = 8 * 1024;
/// Stands for a login that a program printed or that a variable holds.
pub(super) const LOGIN: char = '\u{e012}';

/// Variables the command set, with every value each can have.
pub(super) type Values = HashMap<String, Vec<String>>;

/// What a substitution prints: as one text, and as the words in it.
#[derive(Debug, Clone, Default)]
pub(super) struct Printed {
    pub text: Option<String>,
    pub names: Vec<String>,
}

/// What the words are filled in with.
pub(super) struct Known<'a> {
    pub ground: &'a Ground<'a>,
    pub folder: &'a Path,
    pub values: &'a Values,
    /// What each substitution of the script prints, where that is known.
    pub printed: &'a HashMap<usize, Printed>,
}

/// More values than Kael follows.
#[derive(Debug)]
pub(super) struct TooMany;

impl Known<'_> {
    /// Every word a token can become.
    pub fn words(&self, token: &Token) -> Result<Vec<String>, TooMany> {
        if token.text.matches('$').count() > MAX_REFERENCES {
            return Ok(vec![script::shown(&token.text)]);
        }
        let mut all = vec![token.text.clone()];
        for _ in 0..MAX_ROUNDS {
            let next: Vec<String> = all.iter().flat_map(|word| self.filled(word, token.quoted)).take(MAX_VALUES).collect();
            if next == all {
                break;
            }
            if next.iter().map(String::len).sum::<usize>() > MAX_LENGTH {
                return Err(TooMany);
            }
            all = next;
        }
        if !token.quoted {
            all = all.iter().flat_map(|word| if word == &token.text { vec![word.clone()] } else { word.split_whitespace().map(String::from).collect() }).collect();
        }
        let mut out = Vec::new();
        for word in all {
            let (words, overflowed) = expand_braces_checked(&word);
            if overflowed || out.len() + words.len() > MAX_VALUES * 2 {
                return Err(TooMany);
            }
            out.extend(words.iter().map(|word| script::shown(word)));
        }
        Ok(out)
    }

    /// `word` with its first substitution or variable that is known filled in, once for each value.
    fn filled(&self, word: &str, quoted: bool) -> Vec<String> {
        for n in script::marks_in(word) {
            if let Some(printed) = self.printed.get(&n) {
                let mark = script::mark(n);
                let whole = printed.text.as_ref().filter(|_| quoted).map(|text| if text.len() > MAX_TEXT { vec!["a long text".to_string()] } else { vec![script::kept(text.trim_end())] });
                return whole.as_ref().unwrap_or(&printed.names).iter().map(|value| word.replace(&mark, value)).collect();
            }
        }
        for (at, _) in word.match_indices('$') {
            let (reference, after) = Reference::read(&word[at + 1..]);
            if let Some(values) = self.values_of(&reference) {
                return values.iter().map(|value| format!("{}{value}{after}", &word[..at])).collect();
            }
        }
        vec![word.to_string()]
    }

    fn values_of(&self, reference: &Reference<'_>) -> Option<Vec<String>> {
        let path = |path: &Path| Some(vec![path.to_string_lossy().into_owned()]);
        let own = self.values.get(reference.name);
        let known = match reference.name {
            "" => return None,
            "PWD" => path(self.folder),
            "TMPDIR" | "TEMP" if own.is_none() => path(&self.ground.places.temp),
            "HOME" if own.is_none() => path(self.ground.home()),
            _ => own.cloned(),
        };
        let rest = reference.rest;
        if reference.length {
            return Some(vec!["0".into()]);
        }
        let default = |marks: &[&str]| marks.iter().find_map(|mark| rest.strip_prefix(mark)).map(String::from);
        if let Some(word) = default(&[":+", "+"]) {
            return Some(vec![word]);
        }
        if known.is_some() {
            return known;
        }
        if let Some(word) = default(&[":-", ":=", "-", "="]) {
            return Some(vec![word]);
        }
        rest.starts_with([':', '?']).then(|| rest.contains('?')).filter(|stops| *stops).map(|_| vec![reference.name.to_string()])
    }
}

/// `$X`, `${X:-y}`, `${#X}`, `${X[@]}`.
struct Reference<'a> {
    name: &'a str,
    /// What stands after the name in the braces.
    rest: &'a str,
    length: bool,
}

impl<'a> Reference<'a> {
    /// The reference at the start of `text`, which follows a `$`, and what comes after it.
    fn read(text: &'a str) -> (Self, &'a str) {
        let len = |text: &str| match text.chars().next() {
            Some('@' | '*') => 1,
            Some(c) if c.is_ascii_digit() => 1,
            _ => text.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_').count(),
        };
        let Some(inner) = text.strip_prefix('{') else {
            let end = len(text);
            return (Self { name: &text[..end], rest: "", length: false }, &text[end..]);
        };
        let mut depth = 1usize;
        let close = inner.char_indices().find(|(_, c)| {
            match c {
                '{' => depth += 1,
                '}' => depth -= 1,
                _ => {}
            }
            depth == 0
        }).map(|(at, _)| at);
        let Some(close) = close else { return (Self { name: "", rest: "", length: false }, "") };
        let (inside, after) = (&inner[..close], &inner[close + 1..]);
        let length = inside.starts_with('#') && inside.len() > 1;
        let inside = inside.trim_start_matches(['#', '!']);
        let end = len(inside);
        let rest = &inside[end..];
        let rest = rest.strip_prefix('[').and_then(|index| index.split_once(']')).map_or(rest, |(_, rest)| rest);
        (Self { name: &inside[..end], rest, length }, after)
    }
}

/// `name=value` as a command starts with it.
pub(super) fn assignment(word: &str) -> Option<(&str, &str)> {
    let (name, value) = word.split_once('=')?;
    let name = name.strip_suffix('+').unwrap_or(name);
    let fits = name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
    fits.then_some((name, value))
}

/// Whether `word` shows a variable that by its name holds a login.
pub(super) fn names_a_login(word: &str) -> bool {
    word.match_indices('$').any(|(at, _)| {
        let (reference, _) = Reference::read(&word[at + 1..]);
        let hidden = reference.length || reference.rest.starts_with(['+']) || reference.rest.starts_with(":+");
        !hidden && is_a_login(reference.name)
    })
}

/// How the names of variables end that hold a key, a password or a login.
const LOGIN_ENDS: &[&str] = &["TOKEN", "SECRET", "PASSWORD", "PASSWD", "PASSPHRASE", "API_KEY", "APIKEY", "ACCESS_KEY", "SECRET_KEY", "PRIVATE_KEY", "ENCRYPTION_KEY", "AUTH_KEY"];

pub(super) fn is_a_login(variable: &str) -> bool {
    let name = variable.to_ascii_uppercase();
    LOGIN_ENDS.iter().any(|end| name.strip_suffix(end).is_some_and(|start| start.is_empty() || start.ends_with('_')))
}
