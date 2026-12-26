//! Plain text, shell lines, unknown words and the command table.

use super::*;

#[test]
fn plain_text_is_a_prompt_and_blank_is_empty() {
    assert_eq!(parse("fix the bug"), Command::Prompt("fix the bug".into()));
    assert_eq!(parse("   "), Command::Empty);
    assert_eq!(parse("/etc/hosts looks odd"), Command::Prompt("/etc/hosts looks odd".into()));
}

#[test]
fn simple_commands() {
    assert_eq!(parse("/quit"), Command::Quit);
    assert_eq!(parse("/exit"), Command::Quit);
    assert_eq!(parse("/new"), Command::New);
    assert_eq!(parse("/providers"), Command::Providers { refresh: false });
    assert_eq!(parse("/providers refresh"), Command::Providers { refresh: true });
    assert!(matches!(parse("/providers nope"), Command::Invalid(_)));
    use kael_shared::ProviderId;
    assert_eq!(parse("/providers codex off"), Command::SwitchProvider { provider: ProviderId::Codex, on: false });
    assert_eq!(parse("/providers Antigravity ON"), Command::SwitchProvider { provider: ProviderId::Gemini, on: true });
    assert_eq!(parse("/providers OpenCode Go off"), Command::SwitchProvider { provider: ProviderId::OpenCodeGo, on: false });
    assert_eq!(parse("/providers agy on"), Command::SwitchProvider { provider: ProviderId::Gemini, on: true });
    assert!(matches!(parse("/providers codex maybe"), Command::Invalid(m) if m.contains("<name> on|off")));
    assert!(matches!(parse("/providers codex off now"), Command::Invalid(_)));
    assert!(matches!(parse("/providers nobody off"), Command::Invalid(m) if m.contains("unknown provider")));
    assert_eq!(parse("/mcp"), Command::Mcp(McpCmd::Browse));
    assert_eq!(parse("/mcp approve"), Command::Mcp(McpCmd::Approve(None)));
    assert_eq!(parse("/mcp approve db"), Command::Mcp(McpCmd::Approve(Some("db".into()))));
    for typed in ["/mcp approve my db", "/mcp approve \"my db\"", "/mcp approve 'my db'"] {
        assert_eq!(parse(typed), Command::Mcp(McpCmd::Approve(Some("my db".into()))), "{typed}");
    }
    assert_eq!(parse("/mcp list"), Command::Mcp(McpCmd::List));
    assert_eq!(parse("/mcp login my-server"), Command::Mcp(McpCmd::Login { server: "my-server".into(), provider: None }));
    assert_eq!(parse("/mcp login my-server codex"), Command::Mcp(McpCmd::Login { server: "my-server".into(), provider: Some("codex".into()) }));
    assert_eq!(parse("/mcp login \"my server\" codex"), Command::Mcp(McpCmd::Login { server: "my server".into(), provider: Some("codex".into()) }));
    assert_eq!(parse("/mcp remove 'my server'"), Command::Mcp(McpCmd::Remove { server: "my server".into(), place: None }));
    assert_eq!((as_typed("db"), as_typed("my server"), as_typed("my \"s\" x")), ("db".into(), "\"my server\"".into(), "'my \"s\" x'".into()));
    assert!(matches!(parse("/mcp login my-server grok"), Command::Invalid(_)));
    assert_eq!(parse("/mcp auth my-server"), Command::Mcp(McpCmd::Login { server: "my-server".into(), provider: None }));
    assert_eq!(parse("/mcp login"), Command::Mcp(McpCmd::Browse));
    assert!(matches!(parse("/mcp login a b"), Command::Invalid(_)));
    assert!(matches!(parse("/mcp nope"), Command::Invalid(_)));
    assert_eq!(parse("/mcp add"), Command::Mcp(McpCmd::Add(None)));
    assert_eq!(parse("/mcp add linear npx -y @linear/mcp-server"), Command::Mcp(McpCmd::Add(McpAddLine::parse("linear npx -y @linear/mcp-server").ok())));
    assert_eq!(parse("/mcp add {\"a\":1}"), Command::Mcp(McpCmd::Add(McpAddLine::parse("{\"a\":1}").ok())));
    assert_eq!(without_a_servers_key("/mcp add x npx srv --api-key abc"), Some("/mcp add"));
    assert_eq!(without_a_servers_key("/MCP  add x npx srv redis://:pw@host"), Some("/mcp add"));
    assert_eq!(without_a_servers_key("/mcp Add x KEY=abc npx srv"), Some("/mcp add"), "also where it is no command");
    assert_eq!(without_a_servers_key("/mcp add x KEY='abc"), Some("/mcp add"), "nor one that cannot be read");
    assert_eq!((without_a_servers_key("/mcp ad x KEY=abc npx"), without_a_servers_key("/mcpadd x KEY=abc npx")), (Some("/mcp"), Some("/mcp")));
    assert_eq!(without_a_servers_key("/mcp https://x.example/abc/mcp"), Some("/mcp"));
    assert_eq!((without_a_servers_key("/mcp remove x all"), without_a_servers_key("/mcp lst")), (None, None));
    assert_eq!((without_a_servers_key("/mcp add x npx srv"), without_a_servers_key("/mcp add"), without_a_servers_key("KEY=abc")), (None, None, None));
    assert_eq!(parse("/mcp add https://x.example/mcp"), Command::Mcp(McpCmd::Add(McpAddLine::parse("https://x.example/mcp").ok())));
    assert!(matches!(parse("/mcp add linear"), Command::Invalid(_)));
    assert_eq!(parse("/mcp remove linear"), Command::Mcp(McpCmd::Remove { server: "linear".into(), place: None }));
    assert_eq!(parse("/mcp rm linear codex"), Command::Mcp(McpCmd::Remove { server: "linear".into(), place: Some("codex".into()) }));
    assert_eq!(parse("/mcp delete linear all"), Command::Mcp(McpCmd::Remove { server: "linear".into(), place: Some("all".into()) }));
    assert!(matches!(parse("/mcp remove"), Command::Invalid(_)));
    for (typed, place) in [("", None), (" project", Some(Place::Project)), (" all", Some(Place::Everywhere))] {
        assert_eq!(parse(&format!("/mcp edit linear{typed}")), Command::Mcp(McpCmd::Edit { server: "linear".into(), place }));
    }
    assert!(matches!(parse("/mcp edit linear codex"), Command::Invalid(_)) && matches!(parse("/mcp edit"), Command::Invalid(_)));
    for (typed, place) in [("antigravity", "antigravity"), ("agy", "antigravity"), ("grok", "grok"), ("project", "project"), ("all", "all")] {
        assert_eq!(parse(&format!("/mcp remove linear {typed}")), Command::Mcp(McpCmd::Remove { server: "linear".into(), place: Some(place.into()) }));
    }
    assert!(matches!(parse("/mcp remove linear gemini"), Command::Invalid(_)));
    assert_eq!(parse("/mcp reload"), Command::Mcp(McpCmd::Reload));
    assert!(matches!(parse("/mcp reload now"), Command::Invalid(_)));
    assert!(matches!(parse("/mcp remove linear nowhere"), Command::Invalid(_)));
}

#[test]
fn unknown_slash_command_is_reported_not_sent() {
    assert_eq!(parse("/provders"), Command::Unknown { typed: "/provders".into(), args: String::new(), suggestion: Some("/providers") });
    assert_eq!(parse("/xyzzy"), Command::Unknown { typed: "/xyzzy".into(), args: String::new(), suggestion: None });
}

#[test]
fn a_bang_runs_a_shell_command() {
    assert_eq!(parse("# remember x"), Command::Note("remember x".into()));
    assert_eq!(parse("## Heading"), Command::Prompt("## Heading".into()));
    assert_eq!(parse("#995 is merged already"), Command::Prompt("#995 is merged already".into()));
    assert_eq!(parse("!git status"), Command::Shell("git status".into()));
    assert_eq!(parse("  ! ls -la "), Command::Shell("ls -la".into()));
    assert!(matches!(parse("!"), Command::Invalid(m) if m.contains("!git status")));
}

#[test]
fn every_command_in_the_table_is_understood() {
    for name in uifmt::command_names() {
        assert!(!matches!(parse(name), Command::Unknown { .. } | Command::Prompt(_)), "{name}");
    }
}
