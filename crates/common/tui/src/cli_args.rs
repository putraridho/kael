//! The command line of `kael`: `kael [options] [dir]`, `kael doctor [dir]`.
//! Pure: [`parse`] maps the arguments to an [`Args`] or a one-line usage error, so every
//! spelling is a unit test and the binary never panics on a bad flag.

use std::path::PathBuf;

use kael_shared::domain::kbd::{text, word};
use crate::app::extension_cli::ExtAction;
use kael_checks::interface::Builtin;
use crate::app::headless_output::OutputFormat;
use kael_approval::domain::mode::Mode;
use kael_routing::domain::decide::Pin;
use kael_turn::domain::schedule::{Repeat, Schedule, ScheduleError};

/// Where a one-shot prompt (`-p`) comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PromptSource {
    /// `-p "fix the bug"`.
    Text(String),
    /// `-p -`: read all of standard input.
    Stdin,
}

/// What the program was asked to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// The interactive session (or a piped one, when stdin is not a terminal).
    Session,
    /// `-p`: one turn; only the answer on stdout.
    Print(PromptSource),
    /// `doctor`: check the setup.
    Doctor,
    /// `plugins ...`: what `/plugins` does; `--yes` skips the question.
    Plugins { words: Vec<String>, yes: bool },
    /// `ext ...`: install, update, remove and list packs of Kael's own.
    Ext(ExtAction),
    /// `update [--yes]`: pull the newest Kael and reinstall it; `--yes` skips the question.
    Update { yes: bool },
    /// `uninstall [--yes]`: remove the installed programs and the orchestrate mod.
    Uninstall { yes: bool },
    /// `agents`: list every worker still open on this machine, of any project.
    Agents,
    /// `party [--mode <mode>] [--web] [dir]`: a terminal onto the daemon's chats, in the repo's channel first.
    Party { mode: Option<Mode>, web: bool },
    /// `key [status | remove [--yes]]`: add, show or remove the Jev key.
    Key(crate::app::key_setup::KeyAction),
    /// `check <comments|feature-map> [args]`: run one of the project checks Kael ships.
    Check { check: Builtin, args: Vec<String> },
    /// `trial export [file]` / `trial report [files]`: the routing trial's numbers.
    Trial(TrialAction),
    Help,
    Version,
}

/// What `kael trial` does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrialAction {
    /// Write the trial turns, numbers only, to the file (stdout when absent).
    Export { out: Option<PathBuf> },
    /// Compare the two sides: from these exports, or from this machine's log when none is named.
    Report { files: Vec<PathBuf> },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Args {
    pub action: Action,
    /// The project directory; the current one when absent.
    pub dir: Option<PathBuf>,
    /// `-c`: resume the saved session of the directory.
    pub resume: bool,
    /// `--no-color`.
    pub no_color: bool,
    /// `--model <target>`: the pin to start with (as `/model`).
    pub pin: Option<Pin>,
    /// `--mode <mode>`: the permission mode to start in (as `/mode`).
    pub mode: Option<Mode>,
    /// `--startup-profile`: time the start-up phases, print the report and exit.
    pub startup_profile: bool,
    /// `--trace`: print each start-up phase to stderr as it ends, then run normally.
    pub trace: bool,
    /// `--output-format`: how `-p` prints its result.
    pub format: OutputFormat,
    /// `--profile <name>`: a settings bundle from the config folder ([`crate::app::layered_settings`]).
    pub profile: Option<String>,
    /// `--every <schedule> [--times <n>]` with `-p`: run the prompt again on a schedule.
    pub repeat: Option<Repeat>,
}

/// A command line that cannot be run; the text is one line, ready to print.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsageError(pub String);

impl std::fmt::Display for UsageError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for UsageError {}

/// The short usage printed under a usage error.
pub const USAGE: &str = "usage: kael [options] [dir]\n       kael doctor [dir]\n       kael plugins [name] | add|update|on|off|delete <name>\n       kael update [--yes]\n       kael uninstall [--yes]\n       kael key [status | remove [--yes]]\n       kael agents [--no-color]\n       kael party [--mode <mode>] [--web] [--no-color] [dir]\ntry `kael --help`";

fn err<T>(message: impl Into<String>) -> Result<T, UsageError> {
    Err(UsageError(message.into()))
}

/// Read the arguments after the program name.
pub fn parse<I, S>(args: I) -> Result<Args, UsageError>
where
    I: IntoIterator<Item = S>,
    S: Into<String>,
{
    let mut it = args.into_iter().map(Into::into);
    let mut out = Args {
        action: Action::Session, dir: None, resume: false, no_color: false, pin: None, mode: None, startup_profile: false, trace: false,
        format: OutputFormat::Text, profile: None, repeat: None,
    };
    let mut doctor = false;
    let mut print: Option<PromptSource> = None;
    let mut only_positionals = false;
    let mut first = true;
    let mut every: Option<Schedule> = None;
    let mut times: Option<u32> = None;
    while let Some(arg) = it.next() {
        if first && matches!(arg.as_str(), "update" | "-u" | "--update" | "--upgrade") {
            let rest: Vec<String> = it.collect();
            out.action = match rest.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
                [] => Action::Update { yes: false },
                ["--yes" | "-y"] => Action::Update { yes: true },
                _ => return err("usage: kael update [--yes]"),
            };
            return Ok(out);
        }
        if first && arg == "uninstall" {
            let rest: Vec<String> = it.collect();
            out.action = match rest.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
                [] => Action::Uninstall { yes: false },
                ["--yes" | "-y"] => Action::Uninstall { yes: true },
                _ => return err("usage: kael uninstall [--yes]"),
            };
            return Ok(out);
        }
        if first && arg == "key" {
            use crate::app::key_setup::KeyAction;
            let rest: Vec<String> = it.collect();
            out.action = Action::Key(match rest.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
                [] => KeyAction::Set,
                ["status"] => KeyAction::Status,
                ["remove"] => KeyAction::Remove { yes: false },
                ["remove", "--yes" | "-y"] => KeyAction::Remove { yes: true },
                [extra, ..] if !matches!(*extra, "status" | "remove") => {
                    return err(format!("unexpected argument `{extra}`: usage: kael key [status | remove [--yes]] (the key itself is asked for, so it never lands in your shell history)"))
                }
                _ => return err("usage: kael key [status | remove [--yes]]"),
            });
            return Ok(out);
        }
        if first && arg == "agents" {
            for extra in it {
                if extra != "--no-color" {
                    return err(format!("unexpected argument `{extra}`: usage: kael agents [--no-color]"));
                }
                out.no_color = true;
            }
            out.action = Action::Agents;
            return Ok(out);
        }
        if first && arg == "party" {
            let usage = "usage: kael party [--mode <ask|edit|plan|auto>] [--web] [--no-color] [dir]";
            let mut mode = None;
            let mut web = false;
            while let Some(extra) = it.next() {
                match extra.as_str() {
                    "--no-color" => out.no_color = true,
                    "--web" => web = true,
                    "--mode" => mode = Some(it.next().and_then(|m| m.parse().ok()).ok_or_else(|| UsageError(format!("--mode needs ask, edit, plan or auto: {usage}")))?),
                    flag if flag.starts_with('-') => return err(format!("unexpected argument `{flag}`: {usage}")),
                    _ if out.dir.is_some() => return err(format!("unexpected argument `{extra}`: {usage}")),
                    _ => out.dir = Some(PathBuf::from(extra)),
                }
            }
            out.action = Action::Party { mode, web };
            return Ok(out);
        }
        if first && arg == "trial" {
            let rest: Vec<String> = it.collect();
            let usage = "usage: kael trial export [file] | kael trial report [exports...]";
            out.action = Action::Trial(match rest.split_first() {
                Some((verb, more)) if verb == "export" && more.len() <= 1 => TrialAction::Export { out: more.first().map(PathBuf::from) },
                Some((verb, more)) if verb == "report" => TrialAction::Report { files: more.iter().map(PathBuf::from).collect() },
                _ => return err(usage),
            });
            return Ok(out);
        }
        if first && arg == "check" {
            let mut rest = it;
            let names = Builtin::ALL.map(Builtin::name).join("|");
            let Some(check) = rest.next().as_deref().and_then(Builtin::parse) else { return err(format!("usage: kael check <{names}> [args]")) };
            out.action = Action::Check { check, args: rest.collect() };
            return Ok(out);
        }
        if first && matches!(arg.as_str(), "plugins" | "plugin") {
            let (flags, words): (Vec<String>, Vec<String>) = it.partition(|word| word.starts_with('-'));
            let is_known = |flag: &String| matches!(flag.as_str(), "--yes" | "-y" | "--no-color");
            if flags.iter().any(|flag| flag == "--help" || flag == "-h") {
                out.action = Action::Help;
                return Ok(out);
            }
            if let Some(odd) = flags.iter().find(|flag| !is_known(flag)) {
                return err(format!("unknown option `{odd}`: kael plugins takes --yes and --no-color"));
            }
            out.no_color |= flags.iter().any(|flag| flag == "--no-color");
            out.action = Action::Plugins { yes: flags.iter().any(|flag| flag == "--yes" || flag == "-y"), words };
            return Ok(out);
        }
        if std::mem::take(&mut first) && arg == "ext" {
            let rest: Vec<String> = it.collect();
            out.action = Action::Ext(crate::app::extension_cli::parse(&rest).map_err(UsageError)?);
            return Ok(out);
        }
        if only_positionals || !arg.starts_with('-') || arg == "-" {
            if arg == "doctor" && !doctor && out.dir.is_none() && print.is_none() {
                doctor = true;
            } else if out.dir.is_some() {
                return err(format!("unexpected argument `{arg}`: only one project directory can be given"));
            } else {
                out.dir = Some(PathBuf::from(arg));
            }
            continue;
        }
        match arg.as_str() {
            "--" => only_positionals = true,
            "-h" | "--help" => {
                out.action = Action::Help;
                return Ok(out);
            }
            "-v" | "-V" | "--version" => {
                out.action = Action::Version;
                return Ok(out);
            }
            "-c" | "--continue" => out.resume = true,
            "--no-color" => out.no_color = true,
            "--startup-profile" => out.startup_profile = true,
            "--trace" => out.trace = true,
            "-p" | "--print" => {
                let Some(value) = it.next() else { return err(format!("{arg} needs a prompt (or `-` to read it from stdin)")) };
                print = Some(prompt_source(value)?);
            }
            long if long.starts_with("--print=") => print = Some(prompt_source(long["--print=".len()..].to_string())?),
            "-m" | "--model" => {
                let Some(value) = it.next() else { return err(format!("{arg} needs a model, e.g. {arg} codex or {arg} opus")) };
                out.pin = Some(Pin::parse(&value).map_err(UsageError)?);
            }
            long if long.starts_with("--model=") => out.pin = Some(Pin::parse(&long["--model=".len()..]).map_err(UsageError)?),
            "--every" => {
                let Some(value) = it.next() else { return err("--every needs a schedule: 10m, 2h or a cron expression") };
                every = Some(value.parse().map_err(|e: ScheduleError| UsageError(e.0))?);
            }
            "--times" => {
                let Some(value) = it.next() else { return err("--times needs a number of runs") };
                times = Some(value.parse().ok().filter(|n| *n > 0).ok_or_else(|| UsageError(format!("--times needs a number above zero, not `{value}`")))?);
            }
            "--profile" => {
                let Some(value) = it.next() else { return err("--profile needs a profile name") };
                out.profile = Some(value);
            }
            long if long.starts_with("--profile=") => out.profile = Some(long["--profile=".len()..].to_string()),
            "--output-format" => {
                let Some(value) = it.next() else { return err("--output-format needs text or json") };
                out.format = value.parse().map_err(UsageError)?;
            }
            long if long.starts_with("--output-format=") => out.format = long["--output-format=".len()..].parse().map_err(UsageError)?,
            "--mode" => {
                let Some(value) = it.next() else { return err("--mode needs a mode: ask, edit, plan or auto") };
                out.mode = Some(value.parse().map_err(|e: kael_approval::domain::mode::UnknownMode| UsageError(e.to_string()))?);
            }
            long if long.starts_with("--mode=") => {
                out.mode = Some(long["--mode=".len()..].parse().map_err(|e: kael_approval::domain::mode::UnknownMode| UsageError(e.to_string()))?);
            }
            other => return err(unknown_option_message(other)),
        }
    }
    out.repeat = match (every, times, &print) {
        (Some(schedule), times, Some(_)) => Some(Repeat { schedule, times }),
        (Some(_), _, None) => return err("--every repeats a -p prompt: add -p \"...\""),
        (None, Some(_), _) => return err("--times goes with --every"),
        (None, None, _) => None,
    };
    out.action = match (doctor, print) {
        (true, Some(_)) => return err("`doctor` and -p cannot be combined"),
        (true, None) => Action::Doctor,
        (false, Some(source)) => Action::Print(source),
        (false, None) => Action::Session,
    };
    Ok(out)
}

fn unknown_option_message(other: &str) -> String {
    let matches = closest_options(other);
    match matches.as_slice() {
        [] => format!("unknown option {other}"),
        [one] => format!("unknown option {other}. Did you mean {one}?"),
        [first, second, ..] => format!("unknown option {other}. Did you mean {first} or {second}?"),
    }
}

fn closest_options(other: &str) -> Vec<&'static str> {
    const OPTIONS: &[&str] = &[
        "--help",
        "--version",
        "--continue",
        "--no-color",
        "--startup-profile",
        "--trace",
        "--print",
        "--model",
        "--every",
        "--times",
        "--profile",
        "--output-format",
        "--mode",
    ];
    let flag = other.split('=').next().unwrap_or(other);
    if !flag.starts_with("--") {
        return Vec::new();
    }
    if flag.len() >= 4 {
        let prefixes: Vec<&'static str> = OPTIONS.iter().copied().filter(|opt| opt.starts_with(flag)).collect();
        if prefixes.len() == 1 {
            return prefixes;
        }
    }
    let body = &flag[2..];
    let mut scored: Vec<(usize, &'static str)> = OPTIONS
        .iter()
        .copied()
        .map(|opt| (crate::command::typo::edit_distance(body, &opt[2..]), opt))
        .filter(|(d, _)| *d <= 2)
        .collect();
    let Some(best) = scored.iter().map(|(d, _)| *d).min() else {
        return Vec::new();
    };
    scored.retain(|(d, _)| *d == best);
    scored.sort_by_key(|(_, opt)| opt.len());
    scored.into_iter().map(|(_, opt)| opt).collect()
}

fn prompt_source(value: String) -> Result<PromptSource, UsageError> {
    match value.as_str() {
        "-" => Ok(PromptSource::Stdin),
        v if v.trim().is_empty() => err("the -p prompt is empty"),
        _ => Ok(PromptSource::Text(value)),
    }
}

/// `--help`.
pub const HELP: &str = text!("Kael: a coding agent that routes each turn across the AI coding tools you have

USAGE:
  kael [options] [project-dir]   start in project-dir (default: the current directory)
  kael doctor [project-dir]      check the setup and say how to fix what is missing
  kael plugins [name]            list the plugins that Claude, Codex, Antigravity and Grok have,
                                     or show one. Also `add`, `update`, `on`, `off` and
                                     `delete <name> [ai...]`: all but `off` show what they would
                                     do, and ask (`--yes`: without the question)
  kael ext <list | install | update | remove>
                                     the packs that you installed in an older Kael
  kael update [--yes]            pull the newest Kael (its checkout's upstream) and reinstall it
                                     (also `kael -u`, `--update` or `--upgrade`)
  kael uninstall [--yes]         remove the installed Kael programs and the kael-orchestrate
                                     mod; settings, API key, sessions and the audit log stay
  kael key                       add your Jev key (optional): it is asked for, checked with Jev
                                     and saved in the key file, readable only by you
  kael key status | remove       show whether a key is set, or remove it
  kael agents [--no-color]       list the workers still open on this machine, in any project:
                                     they keep running after their terminal closes
  kael party [--mode <mode>] [--web] [--no-color] [dir]  open the repo's channel, or Everything outside a repo: a chat
                                     that hands work out to tasks, which the background daemon
                                     runs; every terminal that joins sees them live;
                                     closing a terminal stops nothing; --web prints a link and
                                     one-time code for the browser page (experimental)

OPTIONS:
  -p, --print <prompt>   run one turn, print only the answer on stdout (progress goes to
                         stderr); `-p -` reads the prompt from stdin. Exit code: 0 answered,
                         1 failed, 130 stopped with ", word::CTRL_C, "
  -c, --continue         resume the saved session of this directory
  -m, --model <target>   start pinned to a model or provider, as /model (codex, opus,
                         claude:claude-sonnet-5-5, auto)
      --mode <mode>      start in a permission mode, as /mode: ask, edit, plan or auto
      --output-format <f>  with -p: `text` (default) or `json`: one object with the status,
                         answer, model, usage and changed files
      --every <schedule> with -p: run the prompt again on a schedule: 10m, 2h, or a cron
                         expression in quotes (UTC); stop with ", word::CTRL_C, " or --times <n>
      --profile <name>   settings bundle: profiles/<name>.env in the config folder
                         (~/.config/jev-code); config.env and .jev/config.env also apply
      --no-color         no colours or styling (also: NO_COLOR=1)
      --startup-profile  time each start-up phase, print the report and exit
      --trace            print each start-up phase to stderr as it ends, then start
  -h, --help             this text
  -v, -V, --version      version

IN SESSION: type /help for the commands and keys. ", word::TAB, " completes commands, models and
@paths; ", word::ESC, " or ", word::CTRL_C, " stops the running turn (", word::CTRL_C, " twice at the prompt, or ", word::CTRL_D, ", to
exit); ", word::ALT_ENTER, " or \\ then ", word::ENTER, " adds a line; ", word::ENTER, " while a turn runs queues the
message; !command runs a shell command; drop a file or image into the terminal to
attach it.

A provider is used only if it is installed and logged in (or has its key), is not
cooling down after a usage limit, and its billing is allowed. When a turn hits a limit
or fails, the next best model gets the same prompt; the failed attempt's output is
never shown as an answer. Security work never goes to DeepSeek or Grok. Kael keeps it from
OpenCode Go as far as it can tell from your words and Jev's judgment. It does not read
answers, so when that matters: /providers opencode-go off (see OpenCode Go in the guide).

ENVIRONMENT (each may also be a KEY=VALUE line in ~/.kael.env):
  TYPESAFE_API_KEY | JEV_API_KEY   the Jev key (optional: without one, local rules route)
  JEV_MODEL                  the Jev model to ask (default jev-1.16.0, the LTS model; jev-1.14.0 before)
  JEV_TYPESAFE_URL           a different Jev endpoint (US-only, proxy, test server)
  JEV_VERIFY_REUSE           on reuses a check the turn already passed after its last change (experimental); default off
  JEV_LEARNED_ROUTING        off stops accepted outcomes from reordering equal-tier models; default on
  JEV_DELEGATE_BIN           the delegate tool (default: kael-delegate-mcp or delegate_mcp next to kael)
  JEV_PLAN_LIST              off keeps no plan beside the chat, and gives no model the tool for it; default on
  JEV_DELEGATE_LOG           orchestration log (default <state dir>/orchestration.jsonl)
  JEV_DELEGATE_DAEMON        off runs workers inside the planner's own delegate tool, so they stop
                             with it; default on: a background process keeps them going
  JEV_CHAINS                 JSON file replacing the model order per task type
  DEEPSEEK_API_KEY           enables DeepSeek (billed per token; used through the claude CLI)
  OPENCODE_API_KEY           enables OpenCode's Go plan (used through the claude CLI)
  JEV_TIMEOUT_MS             longest wait for Jev before routing without it (default 3000)
  CODE_IDLE_TIMEOUT_SECS     stop a turn when the CLI prints nothing for this long (default 900)
  JEV_CODE_LOG               turn log file (default <state dir>/code-turns.jsonl)
  CODE_ALLOWED_TOOLS         extra tools Claude Code may use, e.g. \"Bash(cargo test) Bash(git status)\"
  CODE_CLAUDE_TOOLS          Claude Code built-in tools offered (default: a lean coding set; \"all\" for its own default)
  CLAUDE_BIN, CODEX_BIN, GROK_BIN, CODEX_SANDBOX   binary paths and the Codex sandbox
  CODEX_NETWORK              off: no network or local ports for Codex commands (default on)
  CODEX_GIT_WRITE            off: keep .git read-only in Codex's sandbox (default on, so git add/commit work)
  CODEX_PERSISTENT           on: Codex persistent mode, one request may run for hours (/persistent)
  CODE_STRONG_THRESHOLD      with routing off: Jev reasoning confidence for Opus (default 0.85)
  DOWNGRADE_AFTER            with routing off: easier turns before stepping back to Sonnet (default 2)
  PAGER                      what /diff pipes long output through (default: less -R)
  VISUAL | EDITOR            the editor of /edit and /init (default: vi)
  JEV_BELL                   off: no bell when a long turn ends or something waits
  NO_COLOR                   set to turn colours off
  JEV_THEME                  light|dark: the palette (default: the terminal's background); mono: no colour
  JEV_REDUCED_MOTION         1 keeps the screen still (no animated meter, blink or eased scroll)
  JEV_INLINE                 1 keeps the conversation in the terminal's scrollback, no side panel
                             (easier for screen readers)
Every setting, with its default:
  https://github.com/putraridho/kael/blob/main/docs/configuration.md

A first session asks before every edit and command; /mode or ", word::SHIFT_TAB, " changes that and is kept.
Use Kael inside a git repo: /undo puts back what the last turn changed.");

#[cfg(test)]
mod tests {
    use super::*;

    fn ok(args: &[&str]) -> Args {
        parse(args.iter().copied()).unwrap_or_else(|e| panic!("{args:?}: {e}"))
    }

    fn bad(args: &[&str]) -> String {
        parse(args.iter().copied()).expect_err(&format!("{args:?} should not parse")).0
    }

    #[test]
    fn no_arguments_is_a_session_in_the_current_directory() {
        assert_eq!(
            ok(&[]),
            Args {
                action: Action::Session, dir: None, resume: false, no_color: false, pin: None, mode: None, startup_profile: false, trace: false,
                format: OutputFormat::Text, profile: None, repeat: None,
            }
        );
    }

    #[test]
    fn a_directory_is_the_one_positional_argument() {
        assert_eq!(ok(&["/tmp/proj"]).dir, Some(PathBuf::from("/tmp/proj")));
        assert!(bad(&["a", "b"]).contains("unexpected argument `b`"));
    }

    #[test]
    fn flags_and_the_directory_can_come_in_any_order() {
        let a = ok(&["-c", "proj", "--no-color"]);
        assert!(a.resume && a.no_color);
        assert_eq!(a.dir, Some(PathBuf::from("proj")));
        let b = ok(&["proj", "--continue"]);
        assert!(b.resume);
        assert_eq!(b.dir, Some(PathBuf::from("proj")));
    }

    #[test]
    fn print_takes_a_prompt_or_stdin() {
        assert_eq!(ok(&["-p", "say hi"]).action, Action::Print(PromptSource::Text("say hi".into())));
        assert_eq!(ok(&["--print", "say hi"]).action, Action::Print(PromptSource::Text("say hi".into())));
        assert_eq!(ok(&["--print=say hi"]).action, Action::Print(PromptSource::Text("say hi".into())));
        assert_eq!(ok(&["-p", "-"]).action, Action::Print(PromptSource::Stdin));
        assert_eq!(ok(&["-p", "--help"]).action, Action::Print(PromptSource::Text("--help".into())));
        assert_eq!(ok(&["-p", "x", "dir", "-c"]).dir, Some(PathBuf::from("dir")));
    }

    #[test]
    fn print_without_a_usable_prompt_is_a_usage_error() {
        assert!(bad(&["-p"]).contains("needs a prompt"));
        assert!(bad(&["-p", "  "]).contains("empty"));
        assert!(bad(&["--print="]).contains("empty"));
    }

    #[test]
    fn doctor_is_a_subcommand_with_an_optional_directory() {
        assert_eq!(ok(&["doctor"]).action, Action::Doctor);
        let a = ok(&["doctor", "proj"]);
        assert_eq!((a.action, a.dir), (Action::Doctor, Some(PathBuf::from("proj"))));
        assert_eq!(ok(&["--no-color", "doctor"]).action, Action::Doctor);
        assert!(bad(&["doctor", "-p", "x"]).contains("cannot be combined"));
        assert_eq!(ok(&["-p", "x", "doctor"]).dir, Some(PathBuf::from("doctor")));
        assert_eq!(ok(&["./doctor"]).dir, Some(PathBuf::from("./doctor")));
        assert_eq!(ok(&["--", "doctor"]).action, Action::Doctor);
    }

    #[test]
    fn party_is_a_subcommand_with_a_mode_and_a_folder() {
        assert_eq!(ok(&["party"]).action, Action::Party { mode: None, web: false });
        let a = ok(&["party", "--mode", "auto", "--no-color", "proj"]);
        assert_eq!((a.action, a.dir, a.no_color), (Action::Party { mode: Some(Mode::Auto), web: false }, Some(PathBuf::from("proj")), true));
        assert_eq!(ok(&["party", "--web"]).action, Action::Party { mode: None, web: true });
        let b = ok(&["party", "--web", "--mode", "auto", "proj"]);
        assert_eq!((b.action, b.dir), (Action::Party { mode: Some(Mode::Auto), web: true }, Some(PathBuf::from("proj"))));
        assert_eq!(ok(&["party", "--mode", "ask"]).action, Action::Party { mode: Some(Mode::Ask), web: false });
        assert!(bad(&["party", "--mode", "loud"]).contains("--mode needs"));
        assert!(bad(&["party", "a", "b"]).contains("usage: kael party"));
        assert!(bad(&["party", "--fast"]).contains("usage: kael party"));
        assert!(bad(&["party", "--web", "--fast"]).contains("usage: kael party"));
        assert_eq!(ok(&["./party"]).dir, Some(PathBuf::from("./party")), "a folder named party is still a folder");
    }

    #[test]
    fn agents_is_a_subcommand_of_its_own() {
        assert_eq!(ok(&["agents"]).action, Action::Agents);
        assert!(bad(&["agents", "now"]).contains("usage: kael agents"));
        assert!(ok(&["agents", "--no-color"]).no_color);
        assert_eq!(ok(&["./agents"]).dir, Some(PathBuf::from("./agents")));
        assert_eq!(ok(&["--", "agents"]).action, Action::Session, "after -- it is a project folder");
    }

    #[test]
    fn help_and_version_win_at_once() {
        assert_eq!(ok(&["-h"]).action, Action::Help);
        assert_eq!(ok(&["--help"]).action, Action::Help);
        assert_eq!(ok(&["-V"]).action, Action::Version);
        assert_eq!(ok(&["-v"]).action, Action::Version);
        assert_eq!(ok(&["--version"]).action, Action::Version);
        assert_eq!(ok(&["proj", "--help"]).action, Action::Help);
    }

    #[test]
    fn unknown_flags_are_usage_errors_not_panics() {
        assert_eq!(bad(&["--frobnicate"]), "unknown option --frobnicate");
        assert_eq!(bad(&["-x"]), "unknown option -x");
        assert!(bad(&["dir", "--nope"]).contains("--nope"));
        assert_eq!(bad(&["--mod"]), "unknown option --mod. Did you mean --mode?");
        assert_eq!(bad(&["--modl=opus"]), "unknown option --modl=opus. Did you mean --mode or --model?");
        assert_eq!(bad(&["--mdoel=opus"]), "unknown option --mdoel=opus. Did you mean --model?");
        assert_eq!(bad(&["--cont"]), "unknown option --cont. Did you mean --continue?");
        assert_eq!(bad(&["--out=json"]), "unknown option --out=json. Did you mean --output-format?");
    }

    #[test]
    fn model_and_mode_set_how_the_session_starts() {
        use kael_backend::ProviderId;
        assert_eq!(ok(&["--model", "codex"]).pin, Some(Pin::Provider(ProviderId::Codex)));
        assert_eq!(ok(&["-m", "opus", "proj"]).pin, Some(Pin::Model(ProviderId::Claude, "claude-opus-5-6".into())));
        assert_eq!(ok(&["--model=auto"]).pin, Some(Pin::Auto));
        assert_eq!(ok(&["--mode", "plan"]).mode, Some(Mode::Plan));
        assert_eq!(ok(&["--mode=auto"]).mode, Some(Mode::Auto));
        assert!(bad(&["--model"]).contains("needs a model"));
        assert!(bad(&["--model", "nonsense"]).contains("unknown provider"));
        assert!(bad(&["--mode", "yolo"]).contains("ask, edit, plan or auto"));
    }

    #[test]
    fn startup_profile_and_trace_are_flags_for_the_session() {
        let a = ok(&["--startup-profile", "proj"]);
        assert!(a.startup_profile && !a.trace && a.action == Action::Session);
        assert!(ok(&["--trace"]).trace);
        assert!(!ok(&[]).startup_profile);
    }

    #[test]
    fn double_dash_makes_the_rest_positional() {
        assert_eq!(ok(&["--", "-weird-dir"]).dir, Some(PathBuf::from("-weird-dir")));
    }

    #[test]
    fn a_lone_dash_is_a_positional_not_a_flag() {
        assert_eq!(ok(&["-"]).dir, Some(PathBuf::from("-")));
    }

    #[test]
    fn help_mentions_every_option_the_parser_accepts() {
        for flag in [
            "-p, --print", "-c, --continue", "-m, --model", "--mode", "--no-color", "--startup-profile", "--trace", "-h, --help", "-v, -V, --version", "doctor",
            "--output-format", "kael plugins", "--profile", "--every", "kael agents", "kael party", "--web", "JEV_DELEGATE_DAEMON",
        ] {
            assert!(HELP.contains(flag), "{flag}");
        }
    }

    #[test]
    fn output_format_selects_json_for_print() {
        assert_eq!(ok(&["-p", "x", "--output-format", "json"]).format, OutputFormat::Json);
        assert_eq!(ok(&["--output-format=text"]).format, OutputFormat::Text);
        assert!(bad(&["--output-format", "xml"]).contains("unknown output format"));
        assert!(bad(&["--output-format"]).contains("needs text or json"));
    }

    #[test]
    fn every_repeats_a_print_prompt() {
        let r = ok(&["-p", "check", "--every", "10m", "--times", "3"]).repeat.unwrap();
        assert_eq!((r.schedule, r.times), ("10m".parse().unwrap(), Some(3)));
        assert!(ok(&["-p", "x", "--every", "*/5 * * * *"]).repeat.is_some());
        assert!(bad(&["--every", "10m"]).contains("repeats a -p prompt"));
        assert!(bad(&["-p", "x", "--times", "2"]).contains("goes with --every"));
        assert!(bad(&["-p", "x", "--every", "soon"]).contains("not a schedule"));
        assert!(bad(&["-p", "x", "--every", "1m", "--times", "0"]).contains("above zero"));
    }

    #[test]
    fn profile_takes_a_name() {
        assert_eq!(ok(&["--profile", "ci"]).profile.as_deref(), Some("ci"));
        assert_eq!(ok(&["--profile=work", "-p", "x"]).profile.as_deref(), Some("work"));
        assert!(bad(&["--profile"]).contains("needs a profile name"));
    }

    #[test]
    fn ext_is_a_subcommand_only_in_first_place() {
        assert_eq!(ok(&["update"]).action, Action::Update { yes: false });
        assert_eq!(ok(&["update", "--yes"]).action, Action::Update { yes: true });
        assert!(bad(&["update", "now"]).contains("kael update [--yes]"));
        for spelling in ["-u", "--update", "--upgrade"] {
            assert_eq!(ok(&[spelling]).action, Action::Update { yes: false }, "{spelling}");
            assert_eq!(ok(&[spelling, "-y"]).action, Action::Update { yes: true }, "{spelling}");
        }
        assert!(bad(&["proj", "-u"]).contains("-u"), "only first, like `update`");
        assert_eq!(ok(&["./update"]).dir, Some(PathBuf::from("./update")), "a folder called update is reachable");
        use crate::app::key_setup::KeyAction;
        assert_eq!(ok(&["key"]).action, Action::Key(KeyAction::Set));
        assert_eq!(ok(&["key", "status"]).action, Action::Key(KeyAction::Status));
        assert_eq!(ok(&["key", "remove"]).action, Action::Key(KeyAction::Remove { yes: false }));
        assert_eq!(ok(&["key", "remove", "--yes"]).action, Action::Key(KeyAction::Remove { yes: true }));
        assert!(bad(&["key", "ts_abc"]).contains("usage: kael key"), "a key on the command line would land in shell history");
        assert!(bad(&["key", "status", "x"]).contains("usage: kael key"));
        assert_eq!(ok(&["uninstall"]).action, Action::Uninstall { yes: false });
        assert_eq!(ok(&["uninstall", "--yes"]).action, Action::Uninstall { yes: true });
        assert!(bad(&["uninstall", "now"]).contains("kael uninstall [--yes]"));
        assert_eq!(ok(&["./uninstall"]).dir, Some(PathBuf::from("./uninstall")), "a folder called uninstall is reachable");
        assert_eq!(ok(&["plugins", "add", "demo", "codex", "-y"]).action, Action::Plugins { words: vec!["add".into(), "demo".into(), "codex".into()], yes: true });
        assert_eq!(ok(&["plugins"]).action, Action::Plugins { words: vec![], yes: false });
        assert_eq!(ok(&["plugins", "--help"]).action, Action::Help);
        assert!(ok(&["plugins", "--no-color"]).no_color && bad(&["plugins", "--all"]).contains("--all"));
        assert_eq!(ok(&["ext", "list"]).action, Action::Ext(ExtAction::List));
        assert_eq!(ok(&["ext", "remove", "kit"]).action, Action::Ext(ExtAction::Remove("kit".into())));
        assert!(bad(&["ext"]).contains("kael ext list"));
        assert_eq!(ok(&["--no-color", "ext"]).dir, Some(PathBuf::from("ext")));
    }

    #[test]
    fn check_runs_a_shipped_check_with_its_own_arguments() {
        assert_eq!(ok(&["check", "comments", "--max", "3"]).action, Action::Check { check: Builtin::Comments, args: vec!["--max".into(), "3".into()] });
        assert_eq!(ok(&["trial", "export"]).action, Action::Trial(TrialAction::Export { out: None }));
        assert_eq!(ok(&["trial", "export", "t.jsonl"]).action, Action::Trial(TrialAction::Export { out: Some("t.jsonl".into()) }));
        assert_eq!(ok(&["trial", "report"]).action, Action::Trial(TrialAction::Report { files: vec![] }));
        assert_eq!(ok(&["trial", "report", "a", "b"]).action, Action::Trial(TrialAction::Report { files: vec!["a".into(), "b".into()] }));
        for wrong in [&["trial"][..], &["trial", "show"], &["trial", "export", "a", "b"]] {
            assert!(bad(wrong).contains("usage: kael trial"), "{wrong:?}");
        }
        assert_eq!(ok(&["check", "feature_map"]).action, Action::Check { check: Builtin::FeatureMap, args: vec![] });
        assert_eq!(ok(&["check", "diff-slop"]).action, Action::Check { check: Builtin::DiffSlop, args: vec![] });
        assert!(bad(&["check", "spelling"]).contains("kael check <comments|feature-map|diff-slop> [args]"));
        assert!(bad(&["check"]).contains("kael check <comments|feature-map|diff-slop>"));
        assert_eq!(ok(&["./check"]).dir, Some(PathBuf::from("./check")), "a folder called check is reachable");
    }
}
