//! What a line in the message box that starts with "/" is: a command, with the words it takes, or
//! a message for the AI. Only its words decide that, so the same line means the same whatever the
//! chat is doing. Whether a command can run now is asked after, by [`super::unavailable`].

use super::commands::{by_whole_name, with_slash, Action, Entry};
use super::entries::ENTRIES;
use crate::domain::session::{Check, Effort, Mode};

/// What is asked of a command by the words after it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum Arg {
    /// Nothing more: the command on its own.
    #[default]
    None,
    /// `/mode plan`.
    Mode(Mode),
    /// `/effort high`.
    Effort(Effort),
    /// `/orchestrate on`: helpers on, or off.
    Helpers(bool),
    /// `/providers codex off`: the AI by the name typed, and whether it takes turns.
    Switch(String, bool),
    /// `/verify npm test`.
    Check(Check),
    /// `/theme dark`.
    Theme(Shade),
    /// `/fork 2`: the person's second message.
    Message(usize),
    /// `/model codex`: which one that is, the window looks up.
    Model(String),
    /// Words of the person's own: a name, what to commit, a message to start with.
    Text(String),
}

/// The themes `/theme` takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shade {
    Dark,
    Light,
    System,
}

/// A line that starts with "/".
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Line {
    /// A name, maybe not all of it yet, with nothing after it.
    Name(String),
    /// A command by its whole name, with words it takes.
    Run(Entry, Arg),
    /// A command by its whole name, with words it doesn't take: why, to show. It must not run.
    Refused(String),
    /// Words after this name, which Turnout doesn't have.
    Unknown(String),
}

impl Line {
    /// The command to run, with its words.
    #[must_use]
    pub fn command(&self) -> Option<&Entry> {
        match self {
            Self::Run(entry, _) => Some(entry),
            _ => None,
        }
    }
}

/// What `text` is; `None` when it is a message as it stands: it doesn't start with "/", or with a
/// path or code ("/etc/hosts is wrong", "/* why */").
#[must_use]
pub fn read(text: &str) -> Option<Line> {
    let (name, words) = split(text)?;
    // "/stop, no": nothing to be particular about.
    let stop = name.ends_with(END_MARKS).then(|| stop_words(text)).flatten();
    if let (Some(words), Some(entry)) = (stop, with_slash().find(|e| e.action == Action::Stop)) {
        let arg = if words.is_empty() { Arg::None } else { Arg::Text(words.to_owned()) };
        return Some(Line::Run(*entry, arg));
    }
    if words.is_empty() {
        return Some(Line::Name(name.to_lowercase()));
    }
    let Some(entry) = by_whole_name(text) else {
        return Some(Line::Unknown(name.to_lowercase()));
    };
    let own = entry.slug.eq_ignore_ascii_case(name);
    Some(match arg(entry.action, words).filter(|_| own || entry.action == Action::Orchestrate) {
        Some(arg) => Line::Run(entry, arg),
        None => Line::Refused(refused(&entry, name, own)),
    })
}

/// The words after "/stop", when that is what `text` says: over a card that asks for a yes it stops the turn too.
#[must_use]
pub fn stop_words(text: &str) -> Option<&str> {
    let (name, words) = split(text)?;
    name.trim_end_matches(END_MARKS).eq_ignore_ascii_case("stop").then_some(words)
}

/// What ends a sentence or a part of one, and no name.
const END_MARKS: [char; 6] = ['.', ',', ';', '!', '?', ':'];

/// The name after the "/" and the trimmed words after that; `None` when what follows the "/" is
/// no name.
fn split(text: &str) -> Option<(&str, &str)> {
    let rest = text.trim_start().strip_prefix('/')?;
    let (name, words) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
    let named = name.trim_end_matches(END_MARKS);
    let letter = |c: char| c.is_alphanumeric() || matches!(c, '-' | '_' | ':');
    let is_name = named.starts_with(char::is_alphabetic) && named.chars().all(letter);
    // "/" alone, or with a space: the menu's, with nothing asked for.
    (is_name || rest.trim().is_empty()).then_some((name, words.trim()))
}

/// What `words` ask of `action`; `None` when it doesn't take them.
fn arg(action: Action, words: &str) -> Option<Arg> {
    let said = words.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase();
    let said = said.as_str();
    Some(match action {
        Action::Mode(_) | Action::Modes => Arg::Mode(match said {
            "ask" => Mode::Ask,
            "edit" => Mode::Edit,
            "plan" => Mode::Plan,
            "auto" | "full auto" => Mode::Auto,
            _ => return None,
        }),
        Action::Effort => Arg::Effort(match said {
            // The engine picks for each turn, which is what "Default" stands for here.
            "default" | "auto" => Effort::Default,
            "low" => Effort::Low,
            "medium" => Effort::Medium,
            "high" => Effort::High,
            _ => return None,
        }),
        Action::Orchestrate => Arg::Helpers(match said {
            "on" => true,
            "off" => false,
            _ => return None,
        }),
        Action::Theme => Arg::Theme(match said {
            "dark" => Shade::Dark,
            "light" => Shade::Light,
            "system" => Shade::System,
            _ => return None,
        }),
        Action::Providers => match said.rsplit_once(' ') {
            Some((name, "on")) => Arg::Switch(name.to_owned(), true),
            Some((name, "off")) => Arg::Switch(name.to_owned(), false),
            // On its own it asks them again, too.
            None if matches!(said, "refresh" | "probe") => Arg::None,
            _ => return None,
        },
        Action::Check if !words.contains('\n') => Arg::Check(match said {
            "auto" | "on" => Check::Auto,
            "off" => Check::Off,
            _ => Check::Command(words.to_owned()),
        }),
        // What the terminal takes after them is set on the page they open.
        Action::Allowed | Action::Privacy => Arg::None,
        Action::Fork => Arg::Message(said.parse().ok().filter(|n| *n > 0)?),
        Action::Model if !said.contains(char::is_whitespace) => Arg::Model(said.to_owned()),
        Action::Rename if !words.contains('\n') => Arg::Text(words.to_owned()),
        Action::Commit | Action::Compact | Action::New | Action::Stop => {
            Arg::Text(words.to_owned())
        }
        _ => return None,
    })
}

/// Why `entry`, called `name`, doesn't run with the words after it. `own`: by its own name, not
/// another one it goes by.
fn refused(entry: &Entry, name: &str, own: bool) -> String {
    let name = name.to_lowercase();
    match (own || entry.action == Action::Orchestrate, entry.takes) {
        (_, "") => format!("/{name} takes no words after it."),
        (true, takes) => format!("/{name} takes only {takes}."),
        (false, _) => format!("/{name} takes no words after it. /{} does.", entry.slug),
    }
}

/// What to say of `name`, which no command here has. `panel` is what opens the panel that has the
/// commands "/" doesn't.
#[must_use]
pub fn no_such(name: &str, panel: &str) -> String {
    // "/undo," is as near to "/undo" as can be.
    let bare = name.trim_end_matches(END_MARKS);
    let elsewhere = || ENTRIES.iter().filter(|e| !e.slash);
    let is_mode = |e: &&Entry| matches!(e.action, Action::Mode(_)) && e.slug.split(' ').any(|w| w == bare);
    if let Some(mode) = elsewhere().find(is_mode).filter(|_| bare != "mode") {
        let word = mode.slug.trim_end_matches(" mode").trim_start_matches("full ");
        return format!("Turnout has no /{bare}. Did you mean /mode {word}?");
    }
    if let Some(entry) = elsewhere().find(|e| e.slug == bare) {
        return format!("/{bare} is only in {panel}, as \u{201c}{}\u{201d}.", entry.label);
    }
    if let Some((_, why)) = IN_THE_TERMINAL.iter().find(|(names, _)| names.contains(&bare)) {
        return format!("/{bare} {why}");
    }
    match closest(bare) {
        Some(near) if near == bare => format!("Did you mean /{near}?"),
        Some(near) => format!("Turnout has no /{bare}. Did you mean /{near}?"),
        None => format!("Turnout has no /{bare}."),
    }
}

/// jev-code's own commands that Turnout doesn't have, with what to say of them. Without this they
/// would be taken for a slip of the pen.
const IN_THE_TERMINAL: [(&[&str], &str); 5] = [
    (&["provider"], "works in the terminal only. What you set there counts here from the next message on."),
    (&["thinking"], "is in the \u{2026} menu here, as \u{201c}Open the model's reasoning\u{201d}."),
    (
        &["agents", "worker", "workers", "workflows", "agentview", "orchestration"],
        "works in the terminal only. Here the helpers show above the message box, and /orchestrate turns them on or off.",
    ),
    (&["usage", "status"], "shows here in Details, under Usage and Models. /details opens it."),
    (
        &["failover", "profile", "mcp", "skill", "hooks", "memory", "config", "doctor", "scoreboard"],
        "works in the terminal only.",
    ),
];

/// The name that `typed` most likely was meant to be: one that starts with it, else the nearest
/// when few letters differ: one, or two in a long name, where two make another word of a short one.
fn closest(typed: &str) -> Option<&'static str> {
    let names = || with_slash().flat_map(Entry::names);
    let letters = typed.chars().count();
    let near = if letters > 5 { 2 } else { 1 };
    let starts = names().find(|n| letters > 1 && n.starts_with(typed));
    let nearest = || {
        let apart = names().map(|n| (letters_apart(typed, n), n));
        apart.filter(|(d, _)| *d <= near && *d < letters).min_by_key(|(d, _)| *d)
    };
    starts.or_else(|| nearest().map(|(_, n)| n))
}

/// How many slips make `b` of `a`: a letter too many, too few or another one, or two swapped.
fn letters_apart(a: &str, b: &str) -> usize {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let mut rows = vec![(0..=b.len()).collect::<Vec<usize>>()];
    for i in 1..=a.len() {
        let mut row = vec![i];
        for j in 1..=b.len() {
            let other = rows[i - 1][j - 1] + usize::from(a[i - 1] != b[j - 1]);
            let mut least = other.min(rows[i - 1][j] + 1).min(row[j - 1] + 1);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                least = least.min(rows[i - 2][j - 2] + 1);
            }
            row.push(least);
        }
        rows.push(row);
    }
    rows[a.len()][b.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn runs(text: &str) -> Option<(&'static str, Arg)> {
        match read(text)? {
            Line::Run(entry, arg) => Some((entry.slug, arg)),
            _ => None,
        }
    }

    /// Why it doesn't run.
    fn refuses(text: &str) -> String {
        match read(text) {
            Some(Line::Refused(why)) => why,
            other => format!("{other:?}"),
        }
    }

    #[test]
    fn a_command_runs_with_the_words_it_takes() {
        let words = |t: &str| Arg::Text(t.into());
        for (text, slug, arg) in [
            ("/mode plan", "mode", Arg::Mode(Mode::Plan)),
            ("/Mode  Full Auto ", "mode", Arg::Mode(Mode::Auto)),
            ("/mode full\nauto", "mode", Arg::Mode(Mode::Auto)),
            ("/effort high", "effort", Arg::Effort(Effort::High)),
            ("/effort auto", "effort", Arg::Effort(Effort::Default)),
            ("/orchestrate off", "orchestrate", Arg::Helpers(false)),
            ("/helpers on", "orchestrate", Arg::Helpers(true)),
            ("/theme dark", "theme", Arg::Theme(Shade::Dark)),
            ("/providers Codex off", "providers", Arg::Switch("codex".into(), false)),
            ("/providers grok on", "providers", Arg::Switch("grok".into(), true)),
            ("/providers refresh", "providers", Arg::None),
            ("/verify npm test -- On", "verify", Arg::Check(Check::Command("npm test -- On".into()))),
            ("/verify Auto", "verify", Arg::Check(Check::Auto)),
            ("/verify off", "verify", Arg::Check(Check::Off)),
            ("/privacy local-only on", "privacy", Arg::None),
            ("/permissions allow Bash(ls:*)", "permissions", Arg::None),
            ("/fork 2", "fork", Arg::Message(2)),
            ("/model Codex", "model", Arg::Model("codex".into())),
            ("/rename Router retries", "rename", words("Router retries")),
            ("/commit only a.txt,\nnot b", "commit", words("only a.txt,\nnot b")),
            ("/compact keep the API", "compact", words("keep the API")),
            ("/new fix the parser", "new", words("fix the parser")),
            ("/stop it now", "stop", words("it now")),
        ] {
            assert_eq!(runs(text), Some((slug, arg)), "{text}");
        }
    }

    #[test]
    fn with_other_words_it_does_not() {
        for (text, why) in [
            ("/undo the last line only", "/undo takes no words after it."),
            ("/undo\n\nthe last line only", "/undo takes no words after it."),
            ("/pr 123 is broken, why?", "/pr takes no words after it."),
            ("/help me fix the parser", "/help takes no words after it."),
            ("/mode plan the refactor", "/mode takes only ask, edit, plan or auto."),
            ("/effort lots", "/effort takes only default, low, medium or high."),
            ("/orchestrate the move", "/orchestrate takes only on or off."),
            ("/helpers please", "/helpers takes only on or off."),
            ("/providers codex", "/providers takes only an AI\u{2019}s name and then on or off."),
            ("/theme blue", "/theme takes only dark, light or system."),
            ("/fork 0", "/fork takes only the number of the message to end with."),
            ("/rename a\nb", "/rename takes only a name of one line."),
            // Another name of a command reads like the start of a sentence.
            ("/pull origin main", "/pull takes no words after it."),
            ("/summarize the readme", "/summarize takes no words after it. /compact does."),
            ("/branch off here", "/branch takes no words after it. /fork does."),
            ("/clear the table", "/clear takes no words after it. /new does."),
        ] {
            assert_eq!(refuses(text), why, "{text}");
        }
    }

    #[test]
    fn a_name_alone_is_only_a_name() {
        for text in ["/undo", "/undo ", "/UNDO\n", " /undo"] {
            assert_eq!(read(text), Some(Line::Name("undo".into())), "{text}");
        }
        assert_eq!(read("/"), Some(Line::Name(String::new())));
        assert_eq!(read("/ "), Some(Line::Name(String::new())));
        // Part of a name with words after it runs nothing.
        assert_eq!(read("/mod plan"), Some(Line::Unknown("mod".into())));
    }

    #[test]
    fn paths_code_and_plain_words_are_messages() {
        for text in [
            "/etc/hosts is wrong", "/etc/hosts", "/home/me/a.txt", "//", "/// docs", "/* why */", "/.env is there",
            "/main.rs won't build", "/ foo", "/2", "/(a|b)/", "undo /undo", "",
        ] {
            assert_eq!(read(text), None, "{text}");
        }
    }

    #[test]
    fn what_no_command_is_called_is_said_with_the_nearest() {
        let say = |name: &str| no_such(name, "Ctrl+K");
        for (name, near) in [
            ("mod", "mode"), ("hlep", "help"), ("undoo", "undo"), ("cots", "cost"), ("coyp", "copy"), ("nwe", "new"),
            ("setings", "settings"), ("orchstrte", "orchestrate"),
            ("plan", "mode plan"), ("auto", "mode auto"), ("full", "mode auto"),
        ] {
            assert_eq!(say(name), format!("Turnout has no /{name}. Did you mean /{near}?"));
        }
        assert_eq!(say("undo,"), "Did you mean /undo?");
        assert_eq!(say("provider"), "/provider works in the terminal only. What you set there counts here from the next message on.");
        assert_eq!(say("mcp"), "/mcp works in the terminal only.");
        for old in ["agents", "worker", "workers", "workflows", "agentview", "orchestration"] {
            assert_eq!(say(old), format!("/{old} works in the terminal only. Here the helpers show above the message box, and /orchestrate turns them on or off."));
        }
        for name in ["xyzzy", "review", "init", "foo", "q", "tools:run", "dark", "codex", "todo", "test", "list", "info", "redo"] {
            assert_eq!(say(name), format!("Turnout has no /{name}."));
        }
        assert_eq!(say("delete"), "/delete is only in Ctrl+K, as \u{201c}Delete this chat\u{201d}.");
    }

    #[test]
    fn stop_is_known_by_its_whole_name() {
        assert_eq!(stop_words("/stop"), Some(""));
        assert_eq!(stop_words(" /Stop it now "), Some("it now"));
        assert_eq!(stop_words("/stop, not that"), Some("not that"));
        assert_eq!(runs("/stop!"), Some(("stop", Arg::None)));
        assert_eq!(runs("/stop, not that"), Some(("stop", Arg::Text("not that".into()))));
        assert_eq!(read("/undo, please"), Some(Line::Unknown("undo,".into())));
        assert_eq!(stop_words("/st"), None);
        assert_eq!(stop_words("stop"), None);
    }

    #[test]
    fn what_says_it_takes_words_does() {
        // These two open their page whatever follows, as the terminal has more for them.
        let opens = |a| matches!(a, Action::Allowed | Action::Privacy);
        for entry in ENTRIES.iter().filter(|e| e.slash && !opens(e.action)) {
            let said: &[&str] = match entry.action {
                Action::Providers => &["codex off"],
                _ => &["plan", "high", "on", "dark", "2", "codex", "x"],
            };
            let any = said.iter().any(|w| arg(entry.action, w).is_some());
            assert_eq!(any, !entry.takes.is_empty(), "/{}", entry.slug);
        }
    }
}
