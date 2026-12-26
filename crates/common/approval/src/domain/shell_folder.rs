//! The folder a shell is in after a command, for a CLI whose shell keeps it from one command to
//! the next (Claude Code).

use std::path::{Path, PathBuf};

use crate::domain::grantable::{normalize_path, scan_shell_segments, strip_home_prefix};

/// Where a shell that ran `command` in `from` ends up, if each `cd` of it worked. One in brackets
/// ends with them, and one whose target only the shell knows is left out.
pub fn folder_after(command: &str, from: &Path, home: Option<&Path>) -> PathBuf {
    let (mut now, mut before) = (from.to_path_buf(), from.to_path_buf());
    for segment in scan_shell_segments(&outside_brackets(command)) {
        let words: Vec<&str> = segment.iter().map(|token| token.unescaped.as_str()).filter(|word| *word != "--").collect();
        let to = match words.as_slice() {
            ["cd"] => home.map(Path::to_path_buf),
            ["cd", "-", ..] => Some(before.clone()),
            ["cd" | "pushd", to, ..] => target(to, &now, home),
            _ => None,
        };
        if let Some(to) = to {
            before = std::mem::replace(&mut now, to);
        }
    }
    now
}

fn target(to: &str, now: &Path, home: Option<&Path>) -> Option<PathBuf> {
    if let Some(rest) = strip_home_prefix(to) {
        return Some(normalize_path(&home?.join(rest)));
    }
    (!to.contains(['$', '`', '*'])).then(|| normalize_path(&now.join(to)))
}

/// `command` without what is in round brackets: a shell of its own runs that.
fn outside_brackets(command: &str) -> String {
    let (mut out, mut quote, mut depth) = (String::new(), None, 0usize);
    let mut chars = command.chars();
    while let Some(c) = chars.next() {
        match (quote, c) {
            (None | Some('"'), '\\') => {
                let next = chars.next();
                if depth == 0 {
                    out.push(c);
                    out.extend(next);
                }
                continue;
            }
            (None, '\'' | '"') => quote = Some(c),
            (Some(open), _) if open == c => quote = None,
            (None, '(') => {
                depth += 1;
                continue;
            }
            (None, ')') if depth > 0 => {
                depth -= 1;
                continue;
            }
            _ => {}
        }
        if depth == 0 {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cd_counts_for_the_commands_after_it() {
        for (command, ends) in [
            ("ls", "/p"),
            ("cd sub", "/p/sub"),
            ("cd .git/hooks && ls", "/p/.git/hooks"),
            ("mkdir -p a; cd a; cd b", "/p/a/b"),
            ("cd 'a b' || exit 1", "/p/a b"),
            ("cd sub && make && cd -", "/p"),
            ("(cd sub && make); ls", "/p"),
            ("echo $(cd sub && pwd)", "/p"),
            ("echo 'cd sub'", "/p"),
            ("git commit -m \"it's (a\"; cd sub", "/p/sub"),
            ("cd ../q", "/q"),
            ("cd ~/x", "/h/x"),
            ("cd", "/h"),
            ("cd \"$DIR\"", "/p"),
        ] {
            assert_eq!(folder_after(command, Path::new("/p"), Some(Path::new("/h"))), Path::new(ends), "{command}");
        }
    }
}
