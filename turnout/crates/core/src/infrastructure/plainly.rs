//! A message that starts with the name of one of the Claude program's own commands. The program
//! would run that command instead of asking the AI: `/clear` empties its copy of the chat and
//! answers nothing, which Kael counts as a failure of Claude, and most others answer that they
//! aren't there. With a space in front it reads the same words as a message.

use std::borrow::Cow;
use std::path::{Path, PathBuf};

/// What the program does by itself, without the AI, as far as its versions 2.1.357 and 2.1.358
/// showed. Its commands that do ask the AI, such as `/init`, aren't here: those are to run.
const ITS_OWN: [&str; 118] = [
    "add-dir", "advisor", "agents", "allowed-tools", "android", "app", "artifacts",
    "auto-mode-setup", "autocompact", "autofix-pr", "background", "bashes", "bg", "big-bets",
    "branch", "btw", "buddy", "bug", "cd", "checkpoint", "chrome", "clear", "cloud-plugins",
    "color", "compact", "config", "context", "continue", "copy", "cost", "desktop", "diff",
    "effort", "exit", "export", "extra-usage", "fast", "feedback", "focus", "fork", "goal",
    "heapdump", "help", "hooks", "ide", "import", "install-github-app", "install-slack-app",
    "ios", "keybindings", "limit-reset", "list-agents", "login", "logout", "marketplace", "mcp",
    "memory", "mobile", "model", "name", "new", "output-style", "passes", "pause-memory",
    "permissions", "plan", "plugin", "plugins", "privacy-settings", "project", "quit", "radio",
    "rate-limit-options", "rc", "recap", "release-notes", "reload-plugins", "reload-skills",
    "remote", "remote-control", "remote-env", "rename", "reset", "restart", "resume", "rewind",
    "sandbox", "schedule", "send-to-project", "session", "settings", "setup-bedrock",
    "setup-vertex", "share", "skills", "stats", "status", "statusline", "stickers", "stop",
    "subtask", "tags", "tasks", "teleport", "terminal-setup", "theme", "tp", "tui",
    "ultrareview", "undo", "upgrade", "usage", "usage-credits", "use-case", "vim", "voice",
    "web-setup", "workflows",
];

/// `text` as it goes to the AI in `folder`. A command the person wrote themselves is to run, also
/// one by a name the program has too: it takes theirs then.
pub fn plainly<'a>(text: &'a str, folder: &Path) -> Cow<'a, str> {
    match named_by(text).filter(|name| !wrote(name, folder, theirs())) {
        Some(_) => Cow::Owned(format!(" {text}")),
        None => Cow::Borrowed(text),
    }
}

/// The command of the program's own that `text` would run.
fn named_by(text: &str) -> Option<String> {
    let (name, words) = match text.strip_prefix('/')?.split_once(char::is_whitespace) {
        Some((name, words)) => (name, words.trim()),
        None => (text.strip_prefix('/')?, ""),
    };
    let name = name.to_ascii_lowercase();
    // With words it sets the AI to work on them.
    let asks = name == "goal" && !words.is_empty();
    (ITS_OWN.contains(&name.as_str()) && !asks).then_some(name)
}

/// Where the person keeps what they wrote for the program.
fn theirs() -> Option<PathBuf> {
    let home = || std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE"));
    let set = std::env::var_os("CLAUDE_CONFIG_DIR").map(PathBuf::from);
    set.or_else(|| home().map(|home| PathBuf::from(home).join(".claude")))
}

/// Whether there is a command or skill called `name` in `folder` or in `theirs`.
fn wrote(name: &str, folder: &Path, theirs: Option<PathBuf>) -> bool {
    std::iter::once(folder.join(".claude")).chain(theirs).any(|dir| {
        dir.join("commands").join(format!("{name}.md")).is_file()
            || dir.join("skills").join(name).join("SKILL.md").is_file()
    })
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

    fn sent(text: &str) -> String {
        named_by(text).map_or(text.to_owned(), |_| format!(" {text}"))
    }

    #[test]
    fn a_command_of_claudes_own_goes_out_as_words() {
        for text in ["/clear", "/Compact now", "/cost\nand why", "/new", "/goal", "/share it"] {
            assert_eq!(sent(text), format!(" {text}"));
            assert_eq!(as_written(sent(text)), text);
        }
    }

    #[test]
    fn anything_else_goes_out_as_it_is() {
        for text in ["", "/", "/ clear", "/init", "/greet bob", "/etc/hosts", "/clearly", "clear", "/tools:clear", "/goal fix it"] {
            assert_eq!(sent(text), text);
            assert_eq!(as_written(text.to_owned()), text);
        }
    }

    #[test]
    fn one_the_person_wrote_by_that_name_is_theirs() {
        let dir = std::env::temp_dir().join(format!("turnout-plainly-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let (folder, theirs) = (dir.join("repo"), dir.join("home/.claude"));
        let write = |file: PathBuf| {
            let _ = file.parent().map(std::fs::create_dir_all);
            let _ = std::fs::write(file, "Do it");
        };
        write(theirs.join("commands/diff.md"));
        write(theirs.join("skills/status/SKILL.md"));
        write(folder.join(".claude/commands/tasks.md"));
        for (name, is) in [("diff", true), ("status", true), ("tasks", true), ("clear", false)] {
            assert_eq!(wrote(name, &folder, Some(theirs.clone())), is, "{name}");
        }
        assert_eq!(plainly("/tasks now", &folder), "/tasks now");
        assert!(!wrote("tasks", &dir, None));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
