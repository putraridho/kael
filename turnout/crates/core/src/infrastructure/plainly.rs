//! A message that starts with the name of one of the Claude program's own commands. The program
//! would run that command instead of asking the AI: `/clear` empties its copy of the chat and
//! answers nothing, which Kael counts as a failure of Claude, and most others answer that they
//! aren't there. With a space in front it reads the same words as a message.

use std::borrow::Cow;

/// What the program (2.1.357) does by itself, without the AI. Its commands that do ask the AI,
/// such as `/init`, and the person's own in `~/.claude` aren't here: those are to run.
const ITS_OWN: [&str; 70] = [
    "add-dir", "agents", "allowed-tools", "app", "autocompact", "bashes", "branch", "btw", "bug",
    "chrome", "clear", "color", "compact", "config", "context", "continue", "copy", "cost",
    "desktop", "diff", "effort", "exit", "export", "fast", "feedback", "focus", "fork", "goal",
    "heapdump", "help", "hooks", "ide", "keybindings", "list-agents", "login", "logout", "mcp",
    "memory", "mobile", "model", "new", "output-style", "permissions", "plan", "plugin",
    "privacy-settings", "quit", "recap", "release-notes", "reload-plugins", "reload-skills",
    "rename", "reset", "resume", "rewind", "sandbox", "settings", "skills", "stats", "status",
    "statusline", "stop", "tasks", "terminal-setup", "theme", "undo", "upgrade", "usage", "vim",
    "voice",
];

/// `text` as it goes to the AI.
pub fn plainly(text: &str) -> Cow<'_, str> {
    let name = text.strip_prefix('/').and_then(|rest| rest.split(char::is_whitespace).next());
    let its_own = name.is_some_and(|n| ITS_OWN.contains(&n.to_ascii_lowercase().as_str()));
    match its_own {
        true => Cow::Owned(format!(" {text}")),
        false => Cow::Borrowed(text),
    }
}

/// A saved prompt as the person wrote it.
pub fn as_written(prompt: String) -> String {
    match prompt.strip_prefix(' ').filter(|p| p.starts_with('/')) {
        Some(written) => written.to_owned(),
        None => prompt,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_of_claudes_own_goes_out_as_words() {
        for text in ["/clear", "/Compact now", "/cost\nand why", "/new"] {
            let sent = plainly(text).into_owned();
            assert_eq!(sent, format!(" {text}"));
            assert_eq!(as_written(sent), text);
        }
    }

    #[test]
    fn anything_else_goes_out_as_it_is() {
        for text in ["", "/", "/ clear", "/init", "/greet bob", "/etc/hosts", "/clearly", "clear", "/tools:clear"] {
            assert_eq!(plainly(text), text);
            assert_eq!(as_written(text.to_owned()), text);
        }
    }
}
