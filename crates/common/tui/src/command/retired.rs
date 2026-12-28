//! Commands Kael no longer has: what to say to a person who still types one. A custom command
//! of the same name (`.kael/commands/commit.md`) runs instead, like any other.

/// Each removed command and what does its job now.
const RETIRED: [(&str, &str); 3] = [
    ("/commit", "ask for it in a message, like \"commit this\""),
    ("/pr", "ask for it in a message, like \"open a pull request\""),
    ("/budget", "Kael no longer caps spending, so set a limit with your API provider; /cost shows what this session used"),
];

/// The names `/agents` took over. They are in no menu and no help any more, and typing one still
/// does what it did, on the one screen.
pub const AGENTS: [&str; 6] = ["/worker", "/workers", "/workflows", "/agentview", "/orchestration", "/orchestrate"];

/// The names `/plugins` took over: Claude Code's own `/plugin` among them, which people type here.
pub const PLUGINS: [&str; 2] = ["/extensions", "/plugin"];

/// What opened the project's instructions in the editor, as `/init edit` does now. It is in no
/// menu and no help any more, and typing it still does that.
pub const MEMORY: &str = "/memory";

/// The line to run in place of `line` when its command has another name now: `/orchestrate off`
/// is `/agents off`, `/worker w1` is `/agents w1`, and other words were only for the screens that
/// are gone, except after `/orchestrate`, where they were always wrong.
pub fn renamed(line: &str) -> Option<String> {
    let (typed, rest) = line.trim().split_once(char::is_whitespace).unwrap_or((line.trim(), ""));
    if PLUGINS.iter().any(|name| typed.eq_ignore_ascii_case(name)) {
        return Some(format!("/plugins {}", rest.trim()).trim_end().to_string());
    }
    let old = AGENTS.iter().find(|name| typed.eq_ignore_ascii_case(name))?;
    let rest = rest.trim();
    let switch = rest.eq_ignore_ascii_case("on") || rest.eq_ignore_ascii_case("off");
    let rest = match *old {
        "/worker" => rest,
        "/orchestrate" if !switch && !rest.is_empty() => "on|off only",
        _ if switch => rest,
        _ => "",
    };
    Some(format!("/agents {rest}").trim_end().to_string())
}

/// The old names that still work, each with the command that took it over.
pub fn old_names() -> impl Iterator<Item = (&'static str, &'static str)> {
    AGENTS.into_iter().map(|old| (old, "/agents")).chain(PLUGINS.into_iter().map(|old| (old, "/plugins"))).chain([(MEMORY, "/init")])
}

/// The command that took over the old name `typed` starts, for a menu that is asked for it.
pub fn now_called(typed: &str) -> Option<&'static str> {
    let typed = typed.to_ascii_lowercase();
    old_names().find(|(old, _)| typed.len() > 2 && old.starts_with(&typed)).map(|(_, now)| now)
}

/// What to do instead of the removed command `typed`; `None` for any other word.
pub fn instead_of(typed: &str) -> Option<&'static str> {
    RETIRED.iter().find(|(name, _)| typed.eq_ignore_ascii_case(name)).map(|(_, instead)| *instead)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::command::{parse, Command};

    #[test]
    fn a_removed_command_says_what_does_its_job_and_other_words_do_not() {
        for typed in ["/commit", "/PR", "/budget"] {
            assert!(instead_of(typed).is_some(), "{typed}");
        }
        for typed in ["/commits", "/p", "commit", "/cost", ""] {
            assert_eq!(instead_of(typed), None, "{typed}");
        }
    }

    #[test]
    fn the_old_names_still_do_what_they_did() {
        for old in AGENTS {
            assert_eq!(parse(old), Command::Agents(None), "{old}");
            assert!(!crate::command_table::COMMANDS.iter().any(|c| c.name == old), "{old} is in no menu");
            assert_eq!(now_called(&old[..5]), Some("/agents"), "{old}");
        }
        assert_eq!(parse("/orchestrate on"), Command::SetOrchestrate(true));
        assert_eq!(parse("/Orchestrate OFF"), Command::SetOrchestrate(false));
        assert_eq!(parse("/worker w3-1"), Command::Agents(Some("w3-1".into())));
        assert_eq!(parse("/agentview s:needs w:api"), Command::Agents(None), "its filters went with it");
        assert_eq!(parse("/orchestration on"), Command::SetOrchestrate(true));
        for wrong in ["/orchestrate maybe", "/orchestrate toggle now"] {
            assert!(matches!(parse(wrong), Command::Invalid(_)), "{wrong} names no worker");
        }
        for other in ["/agents", "/work", "/workers2", "worker", "orchestrate this", ""] {
            assert_eq!(renamed(other), None, "{other}");
        }
        for old in PLUGINS {
            assert_eq!(parse(old), parse("/plugins"), "{old}");
            assert!(!crate::command_table::COMMANDS.iter().any(|c| c.name == old), "{old} is in no menu");
        }
        assert_eq!(parse("/Plugin code review"), parse("/plugins code review"));
        assert_eq!((now_called("/ext"), renamed("/plugins demo")), (Some("/plugins"), None));
        assert_eq!((now_called("/"), now_called("/w"), now_called("/model")), (None, None, None));
    }

    #[test]
    fn memory_is_init_edit_so_it_asks_no_model() {
        use crate::repl::session_cmds::instructions::InitCmd;
        for typed in ["/memory", "/Memory"] {
            assert_eq!(parse(typed), Command::Init(InitCmd::Edit), "{typed}");
        }
        assert!(!crate::command_table::COMMANDS.iter().any(|c| c.name == MEMORY), "it is in no menu");
        assert_eq!(parse("/memory use tabs"), Command::Invalid("usage: /init edit".into()), "words are not dropped");
        assert!(crate::command_table::taken_names().contains(&MEMORY));
        assert_eq!((now_called("/me"), now_called("/memory"), now_called("/m")), (Some("/init"), Some("/init"), None));
    }

    #[test]
    fn a_removed_command_is_no_command_any_more_so_a_custom_one_can_take_its_name() {
        for (name, _) in RETIRED {
            assert!(matches!(parse(&format!("{name} now")), Command::Unknown { typed, args, .. } if typed == name && args == "now"), "{name}");
        }
    }
}
