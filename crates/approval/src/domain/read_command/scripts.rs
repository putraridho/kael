//! The one-line programs of `sed` and `awk`, read just far enough to know that they only print.

use crate::domain::read_command::Reads;

/// Whether every command of a `sed` script prints, drops or replaces lines: `10,40p`, `$p`,
/// `/from/,/to/p`, `/^#/d`, `20q`, `s/a/b/g`, several with `;`. Its commands that write a file or run
/// something (`w`, `e`, and both as flags of `s`) are not among them. Nor is a pattern with `[`,
/// inside which a separator is text, so that the commands would be other ones than they look.
pub(super) fn sed_prints(script: &str) -> bool {
    !script.contains(['\n', '[']) && script.split(';').all(sed_command)
}

/// One command: at most two addresses, `!`, and a letter. A `;` or a separator inside a pattern
/// makes this fail, which only refuses more.
fn sed_command(command: &str) -> bool {
    let command = command.trim();
    let one = after_address(command, false).unwrap_or(command);
    let Some(two) = one.strip_prefix(',').map_or(Some(one), |second| after_address(second.trim_start(), true)) else { return false };
    let letter = two.trim_start();
    let letter = letter.strip_prefix('!').unwrap_or(letter).trim_start();
    matches!(letter, "p" | "d" | "=" | "q") || letter.strip_prefix('s').is_some_and(replaces)
}

/// What is left after a line number, `$` or `/pattern/`, when there is one.
fn after_address(s: &str, second: bool) -> Option<&str> {
    if let Some(pattern) = s.strip_prefix('/') {
        let end = pattern.find('/')?;
        return (!pattern[..end].ends_with('\\')).then(|| &pattern[end + 1..]);
    }
    let number = if second { s.strip_prefix(['+', '~']).unwrap_or(s) } else { s };
    let rest = number.strip_prefix('$').unwrap_or_else(|| number.trim_start_matches(|c: char| c.is_ascii_digit()));
    (rest.len() < number.len()).then_some(rest)
}

/// The rest of an `s` command: exactly three separators, and flags that only choose what is
/// replaced or print it.
fn replaces(rest: &str) -> bool {
    let Some(separator) = rest.chars().next().filter(|c| "/|#,@:%".contains(*c)) else { return false };
    let parts: Vec<&str> = rest.split(separator).collect();
    let [_, pattern, new, flags] = parts[..] else { return false };
    !pattern.ends_with('\\') && !new.ends_with('\\') && flags.trim_end().chars().all(|c| matches!(c, 'g' | 'p' | 'I' | 'i') || c.is_ascii_digit())
}

/// What an `awk` program may call.
const AWK_CALLS: &[&str] = &[
    "length", "substr", "index", "tolower", "toupper", "split", "gsub", "sub", "gensub", "match", "int", "sprintf", "print", "printf", "if", "for", "while", "in", "not", "sqrt",
    "log", "exp", "return", "exit", "delete", "strftime", "BEGIN", "END", "NR", "FNR",
];

/// Its own variables that do not lead to a file, the environment or a program.
const AWK_NAMES: &[&str] = &["NR", "NF", "FNR", "FS", "OFS", "ORS", "RS", "BEGIN", "END", "RSTART", "RLENGTH", "FILENAME", "SUBSEP", "OFMT"];

/// What an `awk` program does. It can only write or run something with `>`, `|`, `getline` or a
/// call, so all four are looked for, in strings and patterns too when the two cannot be told apart.
/// Comments, and backslashes that could stand before a quote, would hide where a string ends.
/// Without a `/` there is no pattern a quote could stand in, so there strings are left out.
pub(super) fn awk_reads(program: &str) -> Reads {
    let escapes = program.split('\\').skip(1).all(|after| after.starts_with(['n', 't', '.']));
    if program.contains(['#', '\n', '\r']) || !escapes {
        return Reads::Not;
    }
    let code = if program.contains('/') { program.to_string() } else { without_strings(program) };
    if program.contains("ENVIRON") && !program.contains("getline") && redirects(&code) == Some(false) {
        return if names_allowed(&code, &["ENVIRON"]) { Reads::Elsewhere } else { Reads::Not };
    }
    if redirects(&code) == Some(false) && names_allowed(&code, &[]) { Reads::Here } else { Reads::Not }
}

/// `program` without the text in its strings, none of which holds a quote.
fn without_strings(program: &str) -> String {
    program.split('"').step_by(2).collect::<Vec<_>>().join(" ")
}

/// Whether a `>` or `|` may send output somewhere. Before the first `{` nothing is printed, so
/// there they compare or choose. `None` for characters that call what cannot be seen.
fn redirects(code: &str) -> Option<bool> {
    let block = code.find('{').unwrap_or(code.len());
    let mut chars = code.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        match c {
            '@' | '`' => return None,
            '>' | '|' => {
                let twin = if c == '>' { '=' } else { '|' };
                if chars.next_if(|(_, next)| *next == twin).is_none() && at > block {
                    return Some(true);
                }
            }
            _ => {}
        }
    }
    Some(false)
}

/// Whether every name is a plain variable, one of [`AWK_NAMES`] or `also`, or a listed call.
fn names_allowed(code: &str, also: &[&str]) -> bool {
    let mut rest = code;
    while let Some(start) = rest.find(|c: char| c.is_ascii_alphanumeric() || c == '_') {
        let word = &rest[start..];
        let end = word.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).unwrap_or(word.len());
        let (name, after) = word.split_at(end);
        let own = name.contains(|c: char| c.is_ascii_uppercase()) && !name.contains(|c: char| c.is_ascii_lowercase());
        let called = after.trim_start().starts_with('(') && !name.starts_with(|c: char| c.is_ascii_digit());
        let refused = matches!(name, "getline" | "system" | "close" | "fflush" | "function" | "func")
            || own && name.len() > 1 && !AWK_NAMES.contains(&name) && !also.contains(&name)
            || called && !AWK_CALLS.contains(&name);
        if refused {
            return false;
        }
        rest = after;
    }
    true
}
