//! The slash-command table: the single source that help, completion, hints and the
//! REPL's parsing all read.

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Group {
    Model,
    Session,
    Context,
    Project,
    Info,
}

impl Group {
    /// The group's heading (`/help`, the `/` menu).
    pub fn title(self) -> &'static str {
        match self {
            Self::Model => "Model & routing",
            Self::Session => "Session",
            Self::Context => "Context & output",
            Self::Project => "Project",
            Self::Info => "Info",
        }
    }
}

/// One slash command: the single table that help, completion and hints all read.
pub struct Cmd {
    pub name: &'static str,
    /// The argument synopsis shown in `/help`.
    pub args: &'static str,
    pub group: Group,
    pub about: &'static str,
    /// What it does in a few words (at most 40 columns, no backticks): the `/` menu's row.
    pub short: &'static str,
    /// An example line for `/help`; empty when the bare command says it all.
    pub example: &'static str,
    /// What the inline hint shows after the command.
    pub hint: &'static str,
}

pub const COMMANDS: [Cmd; 65] = [
    Cmd { name: "/model", args: "[target]", group: Group::Model, about: "Pin a model or provider, or `auto` to let the router choose", short: "Pin a model or provider", example: "/model codex:gpt-6.1-sol", hint: "auto|codex|claude:..." },
    Cmd { name: "/provider", args: "auto|off", group: Group::Model, about: "Route by task (auto), or by tier only (off)", short: "Route by task or by tier only", example: "/provider off", hint: "auto|off" },
    Cmd { name: "/orchestrate", args: "[on|off]", group: Group::Model, about: "Let a planner split a big task across cheaper workers", short: "Orchestration: planner and workers", example: "/orchestrate on", hint: "on|off" },
    Cmd { name: "/verify", args: "[off|auto|<command>]", group: Group::Model, about: "Check a turn's changes with a cheap project check (auto) or your command; accepted work then steers routing", short: "Check each turn's changes", example: "/verify auto", hint: "off|auto|<command>" },
    Cmd { name: "/workflows", args: "", group: Group::Model, about: "Show orchestration: running workers, ones waiting for review, recent delegations (also /workers)", short: "Running workers and delegations", example: "", hint: "" },
    Cmd { name: "/effort", args: "[default|auto|low|medium|high]", group: Group::Model, about: "Set how hard the model thinks (a thinking budget or reasoning effort)", short: "How hard the model thinks", example: "/effort high", hint: "default|auto|low|medium|high" },
    Cmd { name: "/persistent", args: "[on|off]", group: Group::Model, about: "Codex persistent mode: let Codex work on one request for hours (`CODEX_PERSISTENT` sets the default)", short: "Let Codex work for hours", example: "/persistent on", hint: "on|off" },
    Cmd { name: "/thinking", args: "[on|off]", group: Group::Model, about: "Print the model's whole reasoning; kept for the next session", short: "Print the model's whole reasoning", example: "/thinking on", hint: "on|off" },
    Cmd { name: "/why", args: "", group: Group::Model, about: "Explain why the router picked the last turn's model", short: "Why the router picked the model", example: "", hint: "" },
    Cmd { name: "/new", args: "", group: Group::Session, about: "Start a fresh session on every provider", short: "New session", example: "", hint: "" },
    Cmd { name: "/clear", args: "", group: Group::Session, about: "Clear the screen and start a fresh session", short: "Clear the screen, new session", example: "", hint: "" },
    Cmd { name: "/rename", args: "[name]", group: Group::Session, about: "Name this session, so /resume lists it by that name", short: "Name this session", example: "/rename parser fix", hint: "[name]" },
    Cmd { name: "/resume", args: "[search]", group: Group::Session, about: "Pick a previous session of this folder to continue", short: "Resume a session", example: "/resume parser", hint: "[search]" },
    Cmd { name: "/fork", args: "[message]", group: Group::Session, about: "Go on in a copy of this chat, whole or up to an earlier message; this chat and your files stay as they are (no number: pick the message)", short: "Go on in a copy of this chat", example: "/fork 2", hint: "[message]" },
    Cmd { name: "/sessions", args: "[search|pin|tag|export|import]", group: Group::Session, about: "Search, tag, pin, archive, export and import saved sessions of every project", short: "Saved sessions of every project", example: "/sessions parser provider:codex since:7d", hint: "[search]" },
    Cmd { name: "/project", args: "[map|check|note]", group: Group::Session, about: "Project kind, repo map, test/lint with a fix loop, notes every session starts with", short: "Project map, checks and notes", example: "/project check test fix", hint: "map|check|note|notes|forget" },
    Cmd { name: "/edit", args: "", group: Group::Session, about: "Write your message in $EDITOR, then send it", short: "Write the message in your editor", example: "", hint: "" },
    Cmd { name: "/diff", args: "[--all|--turn N|--review|--split|--export F] [file]", group: Group::Session, about: "Show what the agent changed (last turn, one turn, or all), review it hunk by hunk, or export a patch", short: "Review what the agent changed", example: "/diff --all", hint: "[--all|--turn N|--review] [file]" },
    Cmd { name: "/undo", args: "", group: Group::Session, about: "Undo the file changes of the last turn", short: "Undo the last turn's file changes", example: "", hint: "" },
    Cmd { name: "/rewind", args: "[turn]", group: Group::Session, about: "Put the files back to before an earlier turn (no number: list the turns)", short: "Go back to before an earlier turn", example: "/rewind 2", hint: "[turn]" },
    Cmd { name: "/mode", args: "[ask|edit|plan|auto]", group: Group::Session, about: "Set how much the agent may do without asking (Shift-Tab goes round ask, plan and auto)", short: "How much the agent may do unasked", example: "/mode auto", hint: "ask|edit|plan|auto" },
    Cmd { name: "/plan", args: "[build|auto|stop|add|edit|remove|done|skip|todo|clear]", group: Group::Session, about: "Go to the plan beside the chat, change it by hand, start building it, or auto-build across turns (Ctrl-O, Ctrl-G, Alt-G)", short: "The plan beside the chat", example: "/plan add write the docs", hint: "build|auto|stop|add|edit|remove|clear" },
    Cmd { name: "/panel", args: "[name|default]", group: Group::Session, about: "List your side panels, or pick one (`default` is the built-in); kept for the next session", short: "Pick the side panel", example: "/panel team", hint: "[name|default]" },
    Cmd { name: "/permissions", args: "[allow|remove|dir <x>]", group: Group::Session, about: "Show or change which tool calls are allowed without asking", short: "Tool calls allowed without asking", example: "/permissions allow Bash(cargo test:*)", hint: "allow|remove|dir" },
    Cmd { name: "/quit", args: "", group: Group::Session, about: "Exit (also /exit, or Ctrl-D)", short: "Quit", example: "", hint: "" },
    Cmd { name: "/compact", args: "[focus]", group: Group::Context, about: "Summarise the conversation and go on from the summary (frees context)", short: "Compact the conversation", example: "/compact keep the API decisions", hint: "[what to keep]" },
    Cmd { name: "/context", args: "", group: Group::Context, about: "Show how full the model's context window is", short: "How full the context window is", example: "", hint: "" },
    Cmd { name: "/copy", args: "", group: Group::Context, about: "Copy the last answer to the clipboard", short: "Copy the last answer", example: "", hint: "" },
    Cmd { name: "/export", args: "[file]", group: Group::Context, about: "Save this session's conversation as Markdown", short: "Save the conversation as Markdown", example: "/export notes/session.md", hint: "[file]" },
    Cmd { name: "/init", args: "", group: Group::Project, about: "Have the agent write AGENTS.md, the instructions every CLI reads", short: "Write AGENTS.md for this project", example: "", hint: "" },
    Cmd { name: "/memory", args: "", group: Group::Project, about: "Open the project's instructions (AGENTS.md, CLAUDE.md) in $EDITOR", short: "Edit the project's instructions", example: "", hint: "" },
    Cmd { name: "/review", args: "[focus]", group: Group::Project, about: "Review the uncommitted changes for bugs, without editing", short: "Review uncommitted changes for bugs", example: "/review the parser changes", hint: "[focus]" },
    Cmd { name: "/help", args: "", group: Group::Info, about: "Show this help, or search it: /help <words>", short: "Help, or search it", example: "/help diff", hint: "" },
    Cmd { name: "/recipe", args: "[name args]", group: Group::Project, about: "List recipes, or run one: a saved sequence of steps, one turn each", short: "Recipes: saved sequences of steps", example: "/recipe fix-tests the parser", hint: "[name] [args]" },
    Cmd { name: "/skill", args: "[name args | show <name> | add [search] | new <name>]", group: Group::Project, about: "List your skills and skills.sh's, run one, read one, install one, or start a new one", short: "Skills", example: "/skill add react", hint: "[name] [args] | show <name> | add [search] | new <name>" },
    Cmd { name: "/extensions", args: "", group: Group::Project, about: "List custom commands, skills, recipes and installed extensions", short: "Custom commands, skills and recipes", example: "", hint: "" },
    Cmd { name: "/hooks", args: "[trust]", group: Group::Project, about: "Show the hooks that run on tool calls; `trust` lets this project's hooks, Claude settings and Codex rules work", short: "Hooks that run on tool calls", example: "/hooks trust", hint: "[trust]" },
    Cmd { name: "/settings", args: "[files]", group: Group::Info, about: "Browse settings controls, or show file settings and profiles", short: "Settings and controls", example: "", hint: "[files]" },
    Cmd { name: "/team", args: "", group: Group::Project, about: "Show the repo's shared rules from .kael/team.json", short: "The repo's shared team rules", example: "", hint: "" },
    Cmd { name: "/profile", args: "[name]", group: Group::Session, about: "Set a permission profile: locked, careful, standard or trusted", short: "Set a permission profile", example: "/profile careful", hint: "locked|careful|standard|trusted" },
    Cmd { name: "/audit", args: "[n]", group: Group::Info, about: "Show the audit log: what was run, with which model, when", short: "What was run, with which model", example: "/audit 10", hint: "[n]" },
    Cmd { name: "/history", args: "", group: Group::Info, about: "Show turns and tokens per day", short: "Turns and tokens per day", example: "", hint: "" },
    Cmd { name: "/bench", args: "", group: Group::Info, about: "Rank the models by how your own turns went", short: "Rank models by your own turns", example: "", hint: "" },
    Cmd { name: "/health", args: "", group: Group::Info, about: "Show how each provider did in the last 24 hours", short: "Providers over the last 24 hours", example: "", hint: "" },
    Cmd { name: "/replay", args: "[n]", group: Group::Info, about: "Read a saved session back, turn by turn (n as in /resume)", short: "Read a saved session back", example: "/replay 2", hint: "[n]" },
    Cmd { name: "/status", args: "", group: Group::Info, about: "Show the project, routing, providers and the last turn", short: "Project, routing and providers", example: "", hint: "" },
    Cmd { name: "/cost", args: "", group: Group::Info, about: "Show tokens and time used this session, by model (also /usage)", short: "Tokens and time used, by model", example: "", hint: "" },
    Cmd { name: "/cache", args: "", group: Group::Info, about: "Show cache hit rate per provider, when it expires, and why a turn missed", short: "Cache hit rate per provider", example: "", hint: "" },
    Cmd { name: "/worker", args: "[id]", group: Group::Info, about: "Watch a worker live: every tool call, what it returned, what it wrote (Esc goes back)", short: "Watch a worker", example: "/worker w3-1", hint: "id" },
    Cmd { name: "/agentview", args: "[filter]", group: Group::Info, about: "Every agent and saved session on one screen, grouped by what needs you (Alt+[ and Alt+] change the layout)", short: "All agents on one screen", example: "/agentview s:needs", hint: "filter" },
    Cmd { name: "/agents", args: "", group: Group::Info, about: "Show the workers a planner handed pieces to, and their state", short: "The workers and their state", example: "", hint: "" },
    Cmd { name: "/orchestration", args: "", group: Group::Info, about: "Show whether orchestration is on and draw the turn as a flow", short: "Orchestration state and flow", example: "", hint: "" },
    Cmd { name: "/privacy", args: "[audit | local-only on|off]", group: Group::Info, about: "Show the privacy rules, the audit trail, local-only mode", short: "Privacy rules and audit trail", example: "/privacy audit", hint: "[audit|local-only on|off]" },
    Cmd { name: "/failover", args: "[max-attempts all|<n> | paid-fallback on|off]", group: Group::Info, about: "Show or change how a turn fails over to another model (by default every usable one)", short: "How a turn fails over", example: "/failover paid-fallback off", hint: "[max-attempts all|<n>|paid-fallback on|off]" },
    Cmd { name: "/scoreboard", args: "", group: Group::Info, about: "Show how each provider did this session: answers, failures, speed", short: "How each provider did", example: "", hint: "" },
    Cmd { name: "/config", args: "", group: Group::Info, about: "Show the effective settings and where to change them", short: "Effective settings", example: "/config", hint: "" },
    Cmd { name: "/providers", args: "[refresh|probe|<name> on|off]", group: Group::Info, about: "Show what was detected and how far each provider is proven; `refresh` probes again, `probe` runs the capability check (no quota), `<name> off` leaves a provider out of routing until `<name> on`", short: "Providers and what was detected", example: "/providers codex off", hint: "[refresh|probe|<name> on|off]" },
    Cmd { name: "/mcp", args: "[list|login <server> [claude|codex]|add [name target]|remove <server>|approve [server]|reload]", group: Group::Info, about: "Browse MCP servers: status, details, log in, add, remove, approve the project's, reload", short: "MCP servers", example: "/mcp login lunagraph-remote", hint: "[list|login <server>|add|remove <server>|approve|reload]" },
    Cmd { name: "/tips", args: "", group: Group::Info, about: "Show short tips for getting more out of Kael", short: "Tips", example: "", hint: "" },
    Cmd { name: "/keys", args: "", group: Group::Info, about: "Show the key cheat sheet (also ? on an empty box)", short: "Key cheat sheet", example: "", hint: "" },
    Cmd { name: "/whatsnew", args: "[all]", group: Group::Info, about: "Show what changed in this version, or in every version", short: "What changed in this version", example: "/whatsnew all", hint: "[all]" },
    Cmd { name: "/doctor", args: "", group: Group::Info, about: "Check the setup and show how to fix problems", short: "Check the setup", example: "", hint: "" },
    Cmd { name: "/update", args: "", group: Group::Info, about: "Update Kael to the newest version on main and reinstall it", short: "Update Kael", example: "", hint: "" },
    Cmd { name: "/uninstall", args: "", group: Group::Info, about: "Remove the installed Kael programs; your settings, API key, sessions and audit log stay", short: "Uninstall Kael", example: "", hint: "" },
    Cmd { name: "/terminal-setup", args: "[install]", group: Group::Info, about: "Make Shift-Enter insert a new line in your terminal", short: "Make Shift-Enter add a new line", example: "/terminal-setup install", hint: "[install]" },
];

pub const KEYS: [(&str, &str); 25] = [
    ("Enter", "send; while a turn runs, a message waits for it and a command runs at once"),
    ("Shift-Enter", "new line inside your message (also Alt-Enter, Ctrl-J, or \\ then Enter)"),
    ("/", "open the command menu: ↑↓ choose, Tab complete, Enter run, Esc close"),
    ("Ctrl-P", "open the command menu (on an empty box, as / does)"),
    ("Ctrl-N", "start a new session (as /new does)"),
    ("←", "full screen, on an empty box: go to the list of workers; ↑↓ choose, Enter open, Esc back"),
    ("Ctrl-T", "full screen: watch the worker that needs you, else the newest; again for the next that needs you, or back"),
    ("Ctrl-O", "go to the plan beside the chat: ↑↓ choose, e edit, a add, d remove, Space done, s skip, J/K move, Esc back"),
    ("Ctrl-G", "start building the plan: leaves Plan mode for the mode you were in before"),
    ("Alt-G", "auto-build the plan across turns until done (again to stop)"),
    ("Alt-O", "open the first link from the last answer in your browser"),
    ("@", "pick a file or folder to point the agent at"),
    ("Esc", "stop the running turn; what you typed is sent right after (queue kept); on an empty box, stop your workers"),
    ("Ctrl-C", "stop the running turn and drop the queue; on the box, clear it; twice on an empty box to exit"),
    ("Ctrl-D", "exit (on an empty box)"),
    ("Ctrl-V", "paste a copied image, file selection or text (Linux: wl-clipboard or xclip)"),
    ("↑ / ↓", "earlier and later messages"),
    ("Ctrl-R", "search earlier messages for what is typed"),
    ("→", "take the dim suggestion: the step the last answer offered, or the rest of an earlier message"),
    ("Ctrl-L", "clear the screen"),
    ("Shift-Tab", "cycle the mode: ask, plan, auto"),
    ("!command", "run it in the shell; the output goes with your next message"),
    ("?", "on an empty box: the key cheat sheet (also /keys)"),
    ("Esc, then h j k l", "vim input mode (start with JEV_VIM=1): normal-mode keys, i/a/o to type again"),
    ("drop a file", "drag a file or image into the terminal to attach it"),
];

pub(super) fn usage(c: &Cmd) -> String {
    if c.args.is_empty() {
        c.name.to_string()
    } else {
        format!("{} {}", c.name, c.args)
    }
}

/// Every slash command name (`/model`, ...), from the one table that help, completion and
/// parsing share.
pub fn command_names() -> Vec<&'static str> {
    COMMANDS.iter().map(|c| c.name).collect()
}

/// `/diff [file]`: the command with its argument synopsis, or `None` for a name that is
/// not in the table.
pub fn command_usage(name: &str) -> Option<String> {
    COMMANDS.iter().find(|c| c.name == name).map(usage)
}

#[cfg(test)]
mod tests {

    #[test]
    fn every_menu_row_is_a_few_words_without_markup() {
        for c in super::COMMANDS {
            assert!(!c.short.is_empty() && c.short.chars().count() <= 40 && !c.short.contains('`'), "{}: {:?}", c.name, c.short);
        }
    }

    use super::*;

    #[test]
    fn the_command_table_gives_names_and_usage_to_parsing() {
        let names = command_names();
        assert!(names.contains(&"/model") && names.contains(&"/help") && names.contains(&"/undo"));
        assert_eq!(command_usage("/diff").as_deref(), Some("/diff [--all|--turn N|--review|--split|--export F] [file]"));
        assert_eq!(command_usage("/new").as_deref(), Some("/new"));
        assert_eq!(command_usage("/nope"), None);
    }
}
