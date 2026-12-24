//! jev-code's approval rules in plain words: what "Always allow" would save
//! (`Bash(cargo test:*)` is "“cargo test” commands"), why it isn't offered, and the note a
//! "no, do this instead" leaves on the turn. The exact rule stays for a tooltip.

/// What follows the name of a command that is allowed whatever comes after it.
const COMMANDS: &str = "” commands";

/// What an "Always allow" label saves, in plain words: `Bash(cargo test:*)` is
/// "“cargo test” commands", `Edit(//src/**)` "changes in /src", `folder /tmp/x`
/// "the folder /tmp/x". A rule it doesn't know is said as it is.
pub fn always_words(label: &str) -> String {
    let (rules, folder) = match label.split_once(" and folder ") {
        Some((rules, folder)) => (rules, Some(folder)),
        None => match label.strip_prefix("folder ") {
            Some(folder) => ("", Some(folder)),
            None => (label, None),
        },
    };
    let mut parts: Vec<String> = rules
        .split(", ")
        .filter(|r| !r.trim().is_empty())
        .map(rule_words)
        .collect();
    if let Some(folder) = folder {
        parts.push(format!("the folder {folder}"));
    }
    // “cargo fmt”, “cargo build” and “cargo test” commands: many of them stay short enough to read.
    for i in 1..parts.len() {
        if parts[i].ends_with(COMMANDS) {
            if let Some(name) = parts[i - 1].strip_suffix(COMMANDS) {
                parts[i - 1] = format!("{name}”");
            }
        }
    }
    match parts.as_slice() {
        [] => label.to_owned(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// One rule in plain words.
pub fn rule_words(rule: &str) -> String {
    let Some((tool, arg)) = rule.strip_suffix(')').and_then(|r| r.split_once('(')) else {
        let all = match rule {
            "Bash" => "every command",
            "Edit" | "Write" => "every change to a file",
            "Read" => "reading every file",
            "WebFetch" => "fetching from every site",
            _ => rule,
        };
        return all.to_owned();
    };
    // A path rule is written with a leading "//" for an absolute path.
    let path = |p: &str| {
        let p = p.strip_prefix('/').filter(|p| p.starts_with('/')).unwrap_or(p);
        match p.strip_suffix("/**") {
            Some(dir) => (dir.to_owned(), true),
            None => (p.to_owned(), false),
        }
    };
    match tool {
        "Bash" => match arg.strip_suffix(":*") {
            Some(command) => format!("“{command}{COMMANDS}"),
            None => format!("“{arg}”"),
        },
        "Edit" | "Write" => match path(arg) {
            (dir, true) => format!("changes in {dir}"),
            (file, false) => format!("changes to {file}"),
        },
        "Read" => match path(arg) {
            (dir, true) => format!("reading in {dir}"),
            (file, false) => format!("reading {file}"),
        },
        "WebFetch" => match arg.strip_prefix("domain:") {
            Some(host) => format!("fetching from {host}"),
            None => rule.to_owned(),
        },
        _ => rule.to_owned(),
    }
}

/// The line that stands where "Always allow" would be, from jev-code's reason (its `why`):
/// a sentence that says it will ask again, and why.
pub fn asks_each_time(why: &str) -> String {
    let why = match why.trim() {
        "no narrow rule exists for this tool" => "this tool can't be allowed for good",
        other => other,
    };
    format!("Asks each time: {}.", why.trim_end_matches('.'))
}

/// The note a "no" with words leaves on the turn, so what was said shows with it; `None` when
/// nothing was said.
pub fn told(said: &str) -> Option<String> {
    let said = said.trim();
    (!said.is_empty()).then(|| format!("You said no and told it: “{said}”"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rules_read_as_plain_words() {
        assert_eq!(always_words("Bash(cargo test:*)"), "“cargo test” commands");
        assert_eq!(always_words("Bash(make)"), "“make”");
        assert_eq!(
            always_words("Bash(cargo build:*), Bash(grep:*)"),
            "“cargo build” and “grep” commands"
        );
        assert_eq!(
            always_words("Bash(cargo fmt:*), Bash(cargo test:*), Bash(git log -5), Bash(ls:*)"),
            "“cargo fmt”, “cargo test” commands, “git log -5” and “ls” commands"
        );
        assert_eq!(always_words("Edit(//home/me/src/**)"), "changes in /home/me/src");
        assert_eq!(always_words("Read(//etc/hosts)"), "reading /etc/hosts");
        assert_eq!(always_words("WebFetch(domain:docs.rs)"), "fetching from docs.rs");
        assert_eq!(
            always_words("Bash(ls:*) and folder /tmp/x"),
            "“ls” commands and the folder /tmp/x"
        );
        assert_eq!(always_words("folder /tmp/x"), "the folder /tmp/x");
        assert_eq!(always_words("mcp__srv__tool"), "mcp__srv__tool");
        assert_eq!(rule_words("Bash"), "every command");
        assert_eq!(rule_words("Bash(git add a, b)"), "“git add a, b”");
    }

    #[test]
    fn why_it_asks_each_time_is_a_sentence() {
        assert_eq!(
            asks_each_time("no narrow rule exists for this tool"),
            "Asks each time: this tool can't be allowed for good."
        );
        assert_eq!(
            asks_each_time("it runs other commands"),
            "Asks each time: it runs other commands."
        );
    }

    #[test]
    fn a_no_with_words_leaves_a_note() {
        assert_eq!(told("  "), None);
        assert_eq!(
            told("use make instead"),
            Some("You said no and told it: “use make instead”".into())
        );
    }
}
