//! What one line typed into `kael` means. Pure, so the REPL binary only maps
//! each [`Command`] onto the [`kael_turn::application::engine::Engine`] and every spelling rule is a
//! unit test. The names come from the one command table in [`crate::render`], which also
//! drives `/help` and Tab completion.

pub mod mcp_add;
pub mod retired;
pub mod typo;
pub mod while_working;

pub use mcp_add::McpAddLine;
use kael_backend::infrastructure::mcp_list::{Place, Provider};
use typo::closest_command;
use crate::permissions_command;
use crate::repl::guard_commands::GuardCmd;
use crate::repl::session_cmds::instructions::InitCmd;
use kael_approval::application::extensions as ext;
use kael_approval::application::extensions::ExtCmd;
use kael_approval::domain::mode::Mode;
use crate::permissions_command::PermissionsCmd;
use crate::plan_command::PlanCmd;
use kael_routing::domain::decide::Pin;
use crate::render as uifmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum McpCmd {
    /// `/mcp` or `/mcp login`: the interactive list (the table when there is no terminal).
    Browse,
    /// `/mcp list`: the plain table.
    List,
    /// `/mcp login <server> [provider]`: without one, the first that can sign in to it.
    Login { server: String, provider: Option<String> },
    /// `/mcp add`: the form; with a name and a URL or a command after it, or what a README says to
    /// paste, it adds that straight away.
    Add(Option<McpAddLine>),
    /// `/mcp edit <server> [project | all]`: the form, filled in with the one for this project or
    /// for all of them.
    Edit { server: String, place: Option<Place> },
    /// `/mcp remove <server> [place]`: without a place, it asks first.
    Remove { server: String, place: Option<String> },
    /// `/mcp approve`: the project's servers that wait for a yes; `/mcp approve <server | all>`
    /// gives it.
    Approve(Option<String>),
    /// `/mcp reload`: read the configs again and check every server afresh.
    Reload,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    /// A blank line.
    Empty,
    /// Anything that is not a command: sent to the model.
    Prompt(String),
    Quit,
    New,
    /// `/model` with no argument: show the current pin.
    ShowModel,
    /// `/model <arg>`.
    SetPin(Pin),
    /// `/model asks [clear]`: what the person asked in messages for the rest of the session
    /// ("never use claude"), or drop it.
    ModelAsks { clear: bool },
    /// `/provider auto|off`: routing on (true), or off (the tier rule only, every provider).
    SetRouting(bool),
    /// `/agents on|off`: whether Kael splits big tasks across workers.
    SetOrchestrate(bool),
    /// `/settings uncensored [<model>|auto]`: the model uncensored turns go to, or `auto`;
    /// without one, the list to pick from.
    UncensoredModel(Option<String>),
    /// `/settings grilling [ask|always|never]`: whether another worker grills risky work;
    /// without one, the choices to pick from.
    Grilling(Option<kael_turn::domain::team_choice::Grilling>),
    /// `/verify [off|auto|<command>]`: check each turn's changes; `None` shows the setting.
    Verify(Option<kael_turn::domain::verify_mode::VerifyMode>),
    /// `/thinking on|off`: print the model's reasoning, for this and later sessions.
    SetThinking(bool),
    /// `/thinking` with no argument: show whether it is on.
    ShowThinking,
    /// `/tools minimal|detail`: fold tool calls into one summary row or show every call.
    SetTools(bool),
    /// `/tools` with no argument: choose minimal or detailed tool call output.
    ShowTools,
    /// `/tools show`: inspect the detailed tool calls, diffs, and results from the latest turn.
    ShowToolsLog,
    /// `/panel`: list the panels; `/panel <name>` picks one, `/panel default` the built-in.
    Panel(Option<String>),
    /// `/mode` with no argument: show the mode.
    ShowMode,
    /// `/mode <name>`.
    SetMode(Mode),
    /// `/providers [refresh|probe]`.
    Providers { refresh: bool },
    /// `/providers probe`: the capability handshake again (no prompt, no quota).
    ProbeProviders,
    /// `/providers <name> on|off`: let routing use a provider, or leave it out until turned on.
    SwitchProvider { provider: kael_shared::ProviderId, on: bool },
    /// `/model <provider>:<model> on|off`: let routing use a model, or leave it out until turned on.
    SwitchModel { provider: kael_shared::ProviderId, model: String, on: bool },
    /// `/mcp [list | login <server>]`.
    Mcp(McpCmd),
    /// `/profile`, `/team`, `/audit`, `/history`, `/bench`, `/replay`.
    Trust(crate::repl::extended_commands::ExtCmd),
    /// A command that was recognised but whose argument was not; the text says what is accepted.
    Invalid(String),
    /// `/help`.
    Help,
    /// `/help <words>`, `/tips`, `/keys`, `/whatsnew`.
    Learn(crate::views::learn::Learn),
    /// `/status`.
    Status,
    /// `/doctor`: the setup check, inside the session.
    Doctor,
    /// `/update`: pull the newest version of Kael's checkout and reinstall it.
    Update,
    /// `/uninstall`: remove the installed programs and the orchestrate mod; keep settings and sessions.
    Uninstall,
    /// `/diff [file]`: what the last turn changed.
    Diff(Option<String>),
    /// `/undo`: put back what the last turn changed.
    Undo,
    /// `/rewind [turn]`: put the files back to before that turn (none: list the turns).
    Rewind(Option<usize>),
    /// `/skipped [<number> | clear]`: what auto mode left out, and one of them allowed once.
    Skipped(crate::repl::skipped_cmds::SkippedCmd),
    /// `/fork [message]`: go on in a copy that ends with the answer to that message (none: list
    /// the messages).
    Fork(Option<usize>),
    /// `/resume`: pick up the saved session of this folder.
    Resume(Option<String>),
    /// `/sessions ...`: the library of saved sessions.
    Sessions(crate::repl::library_command::SessionsCmd),
    /// `/project ...`: kind, repo map, checks and notes of this project.
    Project(crate::repl::project_command::ProjectCmd),
    /// `/rename [name]`: name this session; with no name, a model names it from the whole chat.
    Rename(Option<String>),
    /// `/permissions [allow <rule> | remove <rule or folder> | dir <path>]`.
    Permissions(PermissionsCmd),
    /// `/plan`: the plan beside the chat.
    Plan(PlanCmd),
    /// `/clear`: clear the screen and start a fresh session.
    Clear,
    /// `/compact [focus]`: summarise the conversation and go on from the summary.
    Compact(Option<String>),
    /// `/context`: how full the last model's context window is.
    Context,
    /// `/cost` (also `/usage`): tokens and time of this session, by model.
    Cost,
    /// `/privacy`, `/failover`, `/scoreboard`: what fences in and watches the router.
    Guard(GuardCmd),
    /// `/why`: why the router picked the last turn's model.
    Why,
    /// `/cache`: cache hit rate per provider, window countdown, named misses.
    Cache,
    /// `/effort [setting]`: show or set the reasoning effort.
    Effort(Option<kael_turn::domain::effort::EffortSetting>),
    /// `/persistent [on|off]`: show or set Codex's persistent mode for this session.
    Persistent(Option<bool>),
    /// `/guard [on|off]`: show or set auto mode's guardrail (`off` by default, kept for the next session).
    AutoGuard(Option<bool>),
    /// `/export [file]`: the conversation as Markdown.
    Export(Option<String>),
    /// `/copy`: the last answer to the clipboard.
    Copy,
    /// `/edit`: write the message in `$EDITOR`.
    Edit,
    /// `/init [edit|update]`: the project's instructions, written, edited or updated.
    Init(InitCmd),
    /// `/review [focus]`: review the uncommitted changes, read-only.
    Review(Option<String>),
    /// `/config`: the effective settings.
    Config,
    /// `/agents`: this conversation's workers and the switch for them. With a worker's name
    /// (`/agents w1`): that worker's steps.
    Agents(Option<String>),
    /// `/terminal-setup [install]`: Shift-Enter for a new line.
    TerminalSetup { install: bool },
    /// `!command`: run it in the shell; its output goes with the next message.
    Shell(String),
    /// `#note`: append a line to the project's AGENTS.md.
    Note(String),
    /// A slash word that is no command, with the closest real one when there is one. Never
    /// sent to the model: a typo must not cost a turn.
    /// `args` is the rest of the line: a custom command or recipe of that name may take it.
    Unknown { typed: String, args: String, suggestion: Option<&'static str> },
    /// `/plugins`, `/recipe`, `/skill`, `/hooks`.
    Ext(ExtCmd),
}

impl Command {
    /// Whether it says yes for the person to what may run or may be done without asking, or runs
    /// something itself. An AI that starts Kael in its own turn and types it is not the person.
    /// On the full screen the lists of servers and plugins give one with a key.
    pub fn gives_a_yes(&self, full_screen: bool) -> bool {
        match self {
            Self::Shell(_) | Self::Skipped(crate::repl::skipped_cmds::SkippedCmd::Run(_)) => true,
            Self::Permissions(cmd) => !matches!(cmd, PermissionsCmd::List),
            Self::Mcp(McpCmd::Browse | McpCmd::Approve(None)) => full_screen,
            Self::Mcp(cmd) => matches!(cmd, McpCmd::Approve(_) | McpCmd::Add(_) | McpCmd::Edit { .. } | McpCmd::Remove { .. }),
            Self::Ext(ExtCmd::TrustHooks) => true,
            Self::Ext(ExtCmd::Plugins(words)) => full_screen || !words.is_empty(),
            _ => false,
        }
    }
}

const PROVIDERS_USAGE: &str = "usage: /providers [refresh|probe], or /providers <name> on|off";
const MODEL_USAGE: &str = "usage: /model auto|<provider>|<provider>:<model>|sonnet|opus|haiku, /model <provider>:<model> on|off, or /model asks [clear]";

/// `/model <provider>:<model> on|off`: `rest` is everything after `/model`.
fn parse_model_switch(target: &str, rest: &str) -> Command {
    let words: Vec<&str> = rest.split_whitespace().collect();
    let on = match words.as_slice() {
        [_, word] => match word.to_ascii_lowercase().as_str() {
            "on" => true,
            "off" => false,
            _ => return Command::Invalid(MODEL_USAGE.into()),
        },
        _ => return Command::Invalid(MODEL_USAGE.into()),
    };
    match Pin::parse(target) {
        Ok(Pin::Model(provider, model)) => Command::SwitchModel { provider, model, on },
        Ok(Pin::Provider(p)) => Command::Invalid(format!("to turn a whole provider on or off, use /providers {p} {}", if on { "on" } else { "off" })),
        Ok(Pin::Auto) => Command::Invalid(MODEL_USAGE.into()),
        Err(e) => Command::Invalid(e),
    }
}

/// `/providers <name> on|off`: `rest` is everything after `/providers`.
fn parse_switch(name: &str, rest: &str) -> Command {
    let words: Vec<&str> = rest.split_whitespace().collect();
    let on = match words.as_slice() {
        [_, word] => match word.to_ascii_lowercase().as_str() {
            "on" => true,
            "off" => false,
            _ => return Command::Invalid(PROVIDERS_USAGE.into()),
        },
        _ => return Command::Invalid(PROVIDERS_USAGE.into()),
    };
    name.parse().map_or_else(Command::Invalid, |provider| Command::SwitchProvider { provider, on })
}

fn usage_error(name: &str) -> Command {
    Command::Invalid(format!("usage: {}", uifmt::command_usage(name).unwrap_or_else(|| name.to_string())))
}

/// What a `/mcp add` line leaves in the history file: only its first words when it may hold a
/// key, as nobody can tell every key from a word, and less when the command is mistyped. `None` for any other line.
pub fn without_a_servers_key(line: &str) -> Option<&'static str> {
    let line = line.trim();
    let (command, rest) = line.split_once(char::is_whitespace)?;
    let is_mcp = |word: &str| word.get(..4).is_some_and(|start| start.eq_ignore_ascii_case("/mcp"));
    if !is_mcp(command) {
        return None;
    }
    let rest = rest.trim_start();
    if command.len() > 4 || !rest.get(..3).is_some_and(|word| word.eq_ignore_ascii_case("add")) {
        let mistyped = matches!(parse(line), Command::Invalid(_) | Command::Unknown { .. });
        return (mistyped && rest.contains(|c: char| !c.is_ascii_alphabetic())).then_some("/mcp");
    }
    let rest = &rest[3..];
    (!rest.trim().is_empty() && McpAddLine::parse(rest).map_or(true, |line| line.may_hold_a_key())).then_some("/mcp add")
}

/// A name typed whole, with the quotes one around a space may have.
pub(crate) fn unquoted(name: &str) -> &str {
    ['"', '\''].iter().find_map(|q| name.strip_prefix(*q)?.strip_suffix(*q)).unwrap_or(name)
}

pub use kael_shared::domain::wording::as_typed;

/// The server after `login` or `remove` in `rest`, in quotes when its name has a space, and the
/// word after it.
fn server_and_word(rest: &str) -> Option<(String, Option<&str>)> {
    let after = rest.trim_start().split_once(char::is_whitespace)?.1.trim();
    let quoted = ['"', '\''].iter().find_map(|q| after.strip_prefix(*q)?.split_once(*q));
    let (server, more) = quoted.unwrap_or_else(|| after.split_once(char::is_whitespace).unwrap_or((after, "")));
    let more = more.trim();
    (!server.is_empty() && !more.contains(char::is_whitespace)).then(|| (server.to_string(), (!more.is_empty()).then_some(more)))
}

/// `line` with "opencode go" as the one word that the provider is called.
fn opencode_go_joined(line: &str) -> Option<String> {
    let mut words: Vec<String> = line.split_whitespace().map(str::to_string).collect();
    let is_go = |w: &str| w.to_ascii_lowercase().split(':').next() == Some("go");
    let at = words.windows(2).position(|w| w[0].eq_ignore_ascii_case("opencode") && is_go(&w[1]))?;
    let go = words.remove(at + 1);
    words[at] = format!("{}-{go}", words[at]);
    Some(words.join(" "))
}

/// Read one input line.
pub fn parse(line: &str) -> Command {
    let line = line.trim();
    let mut words = line.split_whitespace();
    let Some(head) = words.next() else { return Command::Empty };
    let arg = words.next();
    let extra = words.next().is_some();
    let invalid = |usage: &str| Command::Invalid(usage.to_string());
    if let Some(shell) = line.strip_prefix('!') {
        let shell = shell.trim();
        return if shell.is_empty() { invalid("usage: !<command>, e.g. !git status") } else { Command::Shell(shell.to_string()) };
    }
    if let crate::input::shortcuts::Shortcut::Note(note) = crate::input::shortcuts::parse(line) {
        return Command::Note(note);
    }
    if let Some(now) = retired::renamed(line) {
        return parse(&now);
    }
    let rest = || {
        let r = line[head.len()..].trim();
        (!r.is_empty()).then(|| r.to_string())
    };
    let lower = head.to_ascii_lowercase();
    let head = lower.as_str();
    if let Some(joined) = opencode_go_joined(line).filter(|_| matches!(head, "/model" | "/providers")) {
        return parse(&joined);
    }
    if let Some(learn) = crate::views::learn::Learn::parse(head, rest().as_deref()) {
        return learn.map_or_else(Command::Invalid, Command::Learn);
    }
    if let Some(ext) = crate::repl::extended_commands::parse(head, &line[head.len()..]) {
        return Command::Trust(ext);
    }
    match head {
        "/quit" | "/exit" => Command::Quit,
        "/new" => Command::New,
        "/help" | "/status" | "/doctor" | "/update" | "/uninstall" | "/undo" | "/clear" | "/context" | "/cost" | "/usage" | "/why" | "/copy" | "/edit" | "/cache"
        | "/config"
            if arg.is_some() =>
        {
            usage_error(if head == "/usage" { "/cost" } else { head })
        }
        "/clear" => Command::Clear,
        "/compact" => Command::Compact(rest()),
        "/context" => Command::Context,
        "/cost" | "/usage" => Command::Cost,
        "/privacy" | "/failover" | "/scoreboard" => {
            GuardCmd::parse(head, &line[head.len()..]).map_or_else(Command::Invalid, Command::Guard)
        }
        "/why" => Command::Why,
        "/cache" => Command::Cache,
        "/effort" => match (arg, extra) {
            (None, _) => Command::Effort(None),
            (Some(word), false) => word.parse().map_or_else(Command::Invalid, |s| Command::Effort(Some(s))),
            _ => invalid("usage: /effort [default|auto|low|medium|high]"),
        },
        "/persistent" => match (arg, extra) {
            (None, _) => Command::Persistent(None),
            (Some("on"), false) => Command::Persistent(Some(true)),
            (Some("off"), false) => Command::Persistent(Some(false)),
            _ => invalid("usage: /persistent [on|off]"),
        },
        "/guard" => match (arg, extra) {
            (None, _) => Command::AutoGuard(None),
            (Some("on"), false) => Command::AutoGuard(Some(true)),
            (Some("off"), false) => Command::AutoGuard(Some(false)),
            _ => invalid("usage: /guard [on|off]"),
        },
        "/export" => Command::Export(rest()),
        "/copy" => Command::Copy,
        "/edit" => Command::Edit,
        "/init" => match (arg.map(str::to_ascii_lowercase).as_deref(), extra) {
            (None, _) => Command::Init(InitCmd::WriteOrChoose),
            (Some("edit"), false) => Command::Init(InitCmd::Edit),
            (Some("update"), false) => Command::Init(InitCmd::Update),
            _ => invalid("usage: /init [edit|update]"),
        },
        retired::MEMORY if arg.is_some() => invalid("usage: /init edit"),
        retired::MEMORY => Command::Init(InitCmd::Edit),
        "/review" => Command::Review(rest()),
        "/config" => Command::Config,
        "/agents" => match (arg.map(str::to_ascii_lowercase).as_deref(), extra) {
            (None, _) => Command::Agents(None),
            (Some("on"), false) => Command::SetOrchestrate(true),
            (Some("off"), false) => Command::SetOrchestrate(false),
            (Some(_), false) => Command::Agents(arg.map(str::to_string)),
            _ => invalid("usage: /agents, /agents on|off, or /agents <worker>"),
        },
        "/terminal-setup" => match (arg, extra) {
            (None, _) => Command::TerminalSetup { install: false },
            (Some("install"), false) => Command::TerminalSetup { install: true },
            _ => invalid("usage: /terminal-setup [install]"),
        },
        "/help" => Command::Help,
        "/status" => Command::Status,
        "/doctor" => Command::Doctor,
        "/update" => Command::Update,
        "/uninstall" => Command::Uninstall,
        "/undo" => Command::Undo,
        "/rewind" => match (arg, extra) {
            (None, _) => Command::Rewind(None),
            (Some(n), false) => n.parse::<usize>().ok().filter(|n| *n > 0).map_or_else(|| invalid("usage: /rewind [turn number]"), |n| Command::Rewind(Some(n))),
            (Some(_), true) => invalid("usage: /rewind [turn number]"),
        },
        "/skipped" => crate::repl::skipped_cmds::SkippedCmd::parse(arg, extra).map_or_else(Command::Invalid, Command::Skipped),
        "/fork" => match (arg, extra) {
            (None, _) => Command::Fork(None),
            (Some(n), false) => n.parse::<usize>().ok().filter(|n| *n > 0).map_or_else(|| invalid("usage: /fork [message number]"), |n| Command::Fork(Some(n))),
            (Some(_), true) => invalid("usage: /fork [message number]"),
        },
        "/resume" => Command::Resume(rest()),
        "/rename" => Command::Rename(rest()),
        "/sessions" => crate::repl::library_command::parse(&line[head.len()..]).map_or_else(|e| Command::Invalid(e.to_string()), Command::Sessions),
        "/project" => crate::repl::project_command::parse(&line[head.len()..]).map_or_else(Command::Invalid, Command::Project),
        "/diff" => {
            let path = line[head.len()..].trim();
            Command::Diff((!path.is_empty()).then(|| path.to_string()))
        }
        "/plan" => crate::plan_command::parse_args(&line[head.len()..]).map_or_else(Command::Invalid, Command::Plan),
        "/permissions" => permissions_command::parse_args(&line[head.len()..]).map_or_else(Command::Invalid, Command::Permissions),
        "/model" => match (arg, extra, rest().as_deref()) {
            (None, _, _) => Command::ShowModel,
            (Some("asks"), false, _) => Command::ModelAsks { clear: false },
            (Some("asks"), true, Some("asks clear")) => Command::ModelAsks { clear: true },
            (Some(a), false, _) => Pin::parse(a).map_or_else(Command::Invalid, Command::SetPin),
            (Some(target), true, Some(r)) => parse_model_switch(target, r),
            _ => invalid(MODEL_USAGE),
        },
        "/provider" => match (arg, extra) {
            (Some("auto" | "on"), false) => Command::SetRouting(true),
            (Some("off"), false) => Command::SetRouting(false),
            _ => invalid("usage: /provider auto|off"),
        },
        "/verify" => match rest() {
            None => Command::Verify(None),
            Some(r) => kael_turn::domain::verify_mode::VerifyMode::parse(&r).map_or_else(Command::Invalid, |m| Command::Verify(Some(m))),
        },
        "/thinking" => match (arg, extra) {
            (None, _) => Command::ShowThinking,
            (Some("on"), false) => Command::SetThinking(true),
            (Some("off"), false) => Command::SetThinking(false),
            _ => invalid("usage: /thinking on|off"),
        },
        "/tools" => match (arg.map(str::to_ascii_lowercase).as_deref(), extra) {
            (None, _) => Command::ShowTools,
            (Some("detail" | "all" | "on"), false) => Command::SetTools(true),
            (Some("minimal" | "fold" | "off"), false) => Command::SetTools(false),
            (Some("show" | "last"), false) => Command::ShowToolsLog,
            _ => invalid("usage: /tools minimal|detail|show"),
        },
        "/panel" => match (arg, extra) {
            (None, _) => Command::Panel(None),
            (Some(name), false) => Command::Panel(Some(name.to_string())),
            _ => invalid("usage: /panel [name|default]"),
        },
        "/mode" => match (arg, extra) {
            (None, _) => Command::ShowMode,
            (Some(word), false) => word.parse().map_or_else(|e: kael_approval::domain::mode::UnknownMode| Command::Invalid(e.to_string()), Command::SetMode),
            _ => invalid("usage: /mode [ask|edit|plan|auto]"),
        },
        "/providers" => match (arg, extra) {
            (None, _) => Command::Providers { refresh: false },
            (Some("refresh"), false) => Command::Providers { refresh: true },
            (Some("probe"), false) => Command::ProbeProviders,
            (Some(name), true) => parse_switch(name, rest().as_deref().unwrap_or_default()),
            _ => invalid(PROVIDERS_USAGE),
        },
        "/mcp" => match (arg, extra) {
            (Some("add"), false) => Command::Mcp(McpCmd::Add(None)),
            (Some("add"), true) => {
                let rest = line[head.len()..].trim_start().strip_prefix("add").unwrap_or_default();
                McpAddLine::parse(rest).map_or_else(|why| invalid(&why), |line| Command::Mcp(McpCmd::Add(Some(line))))
            }
            (None, _) | (Some("login" | "auth"), false) => Command::Mcp(McpCmd::Browse),
            (Some("list"), false) => Command::Mcp(McpCmd::List),
            (Some("reload"), false) => Command::Mcp(McpCmd::Reload),
            (Some("approve"), false) => Command::Mcp(McpCmd::Approve(None)),
            (Some("approve"), true) => Command::Mcp(McpCmd::Approve(line.split_once("approve").map(|(_, name)| unquoted(name.trim()).to_string()))),
            (Some("login" | "auth"), true) => {
                match server_and_word(&line[head.len()..]) {
                    Some((server, provider @ (None | Some("claude" | "codex")))) => Command::Mcp(McpCmd::Login { server, provider: provider.map(str::to_string) }),
                    _ => invalid("usage: /mcp login <server> [claude | codex]"),
                }
            }
            (Some("edit"), _) => match server_and_word(&line[head.len()..]) {
                Some((server, place @ (None | Some("project" | "all")))) => Command::Mcp(McpCmd::Edit { server, place: place.map(|place| if place == "all" { Place::Everywhere } else { Place::Project }) }),
                _ => invalid("usage: /mcp edit <server> [project | all]"),
            },
            (Some("remove" | "rm" | "delete"), _) => match server_and_word(&line[head.len()..]) {
                Some((server, place)) if place.is_none_or(|place| place == "project" || place == "all" || Provider::named(place).is_some()) => {
                    let place = place.map(|place| Provider::named(place).map_or_else(|| place.to_string(), |provider| provider.name().to_string()));
                    Command::Mcp(McpCmd::Remove { server, place })
                }
                _ => invalid("usage: /mcp remove <server> [project | claude | codex | antigravity | grok | all]"),
            },
            _ => invalid("usage: /mcp [list | login <server> [claude | codex] | add [<name> <url | command…>] | edit <server> | remove <server> | approve [<server>] | reload]"),
        },
        "/settings" if arg == Some("uncensored") => match rest().as_deref().and_then(|r| r.strip_prefix("uncensored")).map(str::trim) {
            Some("") | None => Command::UncensoredModel(None),
            Some(model) if !model.contains(char::is_whitespace) => Command::UncensoredModel(Some(model.to_string())),
            _ => invalid("usage: /settings uncensored [<host>/<model>]"),
        },
        "/settings" if arg == Some("grilling") => match line[head.len()..].split_whitespace().skip(1).collect::<Vec<_>>().as_slice() {
            [] => Command::Grilling(None),
            [word] => kael_turn::domain::team_choice::Grilling::parse(word).map_or_else(|| invalid("usage: /settings grilling [ask | always | never]"), |g| Command::Grilling(Some(g))),
            _ => invalid("usage: /settings grilling [ask | always | never]"),
        },
        "/plugins" | "/recipe" | "/skill" | "/hooks" | "/settings" => {
            ext::parse_command(head, rest().as_deref()).map_or(Command::Empty, |r| r.map_or_else(Command::Invalid, Command::Ext))
        }
        h if h.starts_with('/') && !h[1..].contains('/') => {
            let typed = line.split_whitespace().next().filter(|typed| typed.contains(':')).unwrap_or(head);
            Command::Unknown { typed: typed.to_string(), args: rest().unwrap_or_default(), suggestion: closest_command(head) }
        }
        _ => Command::Prompt(line.to_string()),
    }
}


#[cfg(test)]
mod tests;
