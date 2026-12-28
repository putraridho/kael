//! Owns Kael's `run`: argument handling, terminal setup and the choice of mode. Every exit
//! goes through its return value, so the terminal guard always runs.

use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use super::oneshot::{doctor, print_mode};
use super::session::session;
use super::shell_commands::{agents_command, check_command, ext_command, plugins_command, trial_command, uninstall_command, update_command};
use super::term::{console_for, Term};
use crate::app::key_setup::KeyAction;
use crate::cli_args as cli;
use crate::cli_args::{Action, Args};
use crate::console::front::Front;
use crate::render as uifmt;
use crate::render::Style;
use crate::tty::terminal_guard as terminal;
use crate::tty::terminal_guard::TerminalGuard;
use kael_shared::infrastructure::jsonl_log as log;

/// What synchronous startup prepared before the multi-threaded Tokio runtime is built.
pub enum Startup {
    Done(i32),
    Key { action: KeyAction, no_color: bool },
    /// `kael party`: a terminal onto the daemon's party task of `dir`.
    Party { dir: PathBuf, mode: Option<kael_approval::domain::mode::Mode>, web: bool, no_color: bool },
    Run(Box<RunState>),
}

impl Startup {
    pub fn done_code(&self) -> Option<i32> {
        match self {
            Self::Done(code) => Some(*code),
            _ => None,
        }
    }
}

pub struct RunState {
    args: Args,
    term: Term,
    _terminal: TerminalGuard,
    state_dir: Option<PathBuf>,
    dir: PathBuf,
    /// Why local-only mode may be hidden in a settings file, if so.
    slip: Option<String>,
}

/// Parse arguments and apply layered settings before any Tokio runtime worker threads start, so
/// environment updates never race with background threads.
pub fn prepare() -> Startup {
    let args = match cli::parse(std::env::args().skip(1)) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("kael: {e}\n{}", cli::USAGE);
            return Startup::Done(2);
        }
    };
    match args.action {
        Action::Help => {
            println!("{}", cli::HELP);
            return Startup::Done(0);
        }
        Action::Version => {
            println!("kael {}", env!("CARGO_PKG_VERSION"));
            return Startup::Done(0);
        }
        Action::Plugins { ref words, yes } => {
            if let Ok(dir) = std::env::current_dir() {
                apply_layered_settings(&args, &dir);
            }
            return Startup::Done(plugins_command(words, yes, args.no_color));
        }
        Action::Ext(action) => return Startup::Done(ext_command(&action, args.no_color)),
        Action::Update { yes } => return Startup::Done(update_command(yes)),
        Action::Uninstall { yes } => return Startup::Done(uninstall_command(yes)),
        Action::Check { check, args } => return Startup::Done(check_command(check, &args)),
        Action::Agents => return Startup::Done(agents_command(args.no_color)),
        Action::Key(action) => return Startup::Key { action, no_color: args.no_color },
        Action::Trial(action) => return Startup::Done(trial_command(&action)),
        _ => {}
    }
    let dir = match project_dir(&args) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("{e}");
            return Startup::Done(2);
        }
    };
    let slip = apply_layered_settings(&args, &dir);
    if let Action::Party { mode, web } = args.action {
        return Startup::Party { dir, mode, web, no_color: args.no_color };
    }
    let term = Term::detect(args.no_color);
    let guard = TerminalGuard::install();
    let state_dir = log::state_dir();
    terminal::install_panic_hook(state_dir.as_ref().map(|d| d.join("panic.log")));
    Startup::Run(Box::new(RunState { args, term, _terminal: guard, state_dir, dir, slip }))
}

pub async fn run_prepared(startup: Startup) -> i32 {
    let run = match startup {
        Startup::Done(code) => return code,
        Startup::Key { action, no_color } => return crate::app::key_setup::key_command(action, no_color).await,
        Startup::Party { dir, mode, web, no_color } => {
            let saved = log::state_dir().and_then(|d| kael_approval::infrastructure::mode_store::load_saved(&d));
            let explicit = mode.map(|m| m.name());
            let default_mode = kael_approval::domain::mode::start(mode, saved);
            if web {
                return crate::app::party::party_web_command(&dir, explicit, default_mode.name()).await;
            }
            let term = Term::detect(no_color);
            let _guard = TerminalGuard::install();
            let state_dir = log::state_dir();
            terminal::install_panic_hook(state_dir.as_ref().map(|d| d.join("panic.log")));
            terminal::restore_on_termination();
            crate::tty::background_query::resolve_background(term.interactive() && term.out_style.enabled);
            return crate::app::party::party_command(&dir, explicit, default_mode.name(), term.out_style).await;
        }
        Startup::Run(run) => *run,
    };
    let RunState { args, term, _terminal, state_dir, dir, slip } = run;
    terminal::restore_on_termination();

    let asks = term.interactive() && term.out_style.enabled && !args.startup_profile && !matches!(args.action, Action::Doctor | Action::Print(_));
    crate::tty::background_query::resolve_background(asks);
    if let Some(code) = crate::app::key_setup::first_start(wants_first_start(&args, &term), term.err_style).await {
        return code;
    }
    let classic_ui = std::env::var_os("JEV_CLASSIC_UI").is_some() || std::env::var_os("KAEL_CLASSIC_UI").is_some();
    let (front, front_rx) = match args.action {
        Action::Doctor | Action::Print(_) => (None, None),
        _ if args.startup_profile => (None, None),
        _ if term.uses_front(classic_ui) => {
            let (front, rx) = Front::channel();
            (Some(front), Some(rx))
        }
        _ => (None, None),
    };
    let console = console_for(&term, &dir, !matches!(args.action, Action::Print(_)), front);
    match &args.action {
        Action::Doctor => doctor(&dir, &console).await,
        Action::Print(source) => print_mode(&args, source, &dir, slip.as_deref(), console, state_dir).await,
        _ => session(&args, &dir, slip.as_deref(), &term, console, state_dir, front_rx).await,
    }
}

/// Settings from the config files and the chosen profile reach the process environment
/// before anything reads one (`/settings` shows them). Problems are shown there, not here,
/// but for one that may hide local-only mode: that is returned.
pub(super) fn apply_layered_settings(args: &Args, dir: &Path) -> Option<String> {
    if let Some(profile) = &args.profile {
        std::env::set_var("JEV_PROFILE", profile);
    }
    kael_approval::infrastructure::layered_settings::apply_files(dir).hidden_local_only
}

/// Whether `first_start` onboarding may prompt on this terminal.
pub(super) fn wants_first_start(args: &Args, term: &Term) -> bool {
    matches!(args.action, Action::Session)
        && term.interactive()
        && term.env.kind != crate::tty::terminal_environment::Kind::Dumb
        && !args.startup_profile
}

/// The project directory, or the message that says why it cannot be used.
pub(super) fn project_dir(args: &Args) -> Result<PathBuf, String> {
    let given = match &args.dir {
        Some(d) => d.clone(),
        None => std::env::current_dir().map_err(|e| format!("kael: cannot tell the current directory: {e}"))?,
    };
    given.canonicalize().map_err(|e| {
        let style = if args.no_color { Style::off() } else { Style::detect(std::io::stderr().is_terminal()) };
        let steps = ["Check the path, or start Kael without one to use the current directory".to_string()];
        uifmt::problem_block("Can't open the project folder", &[format!("{}: {e}", given.display())], &steps, style)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tty::terminal_environment;

    #[test]
    fn dumb_terminal_never_triggers_first_start() {
        let args = cli::parse(std::iter::empty::<String>()).unwrap();
        let dumb = terminal_environment::detect(&|k| (k == "TERM").then(|| "dumb".to_string()));
        let dumb_term = Term::from_parts(true, true, true, false, 80, dumb);
        assert!(!wants_first_start(&args, &dumb_term));

        let normal = terminal_environment::detect(&|k| (k == "TERM").then(|| "xterm-256color".to_string()));
        let normal_term = Term::from_parts(true, true, true, false, 80, normal);
        assert!(wants_first_start(&args, &normal_term));
    }
}
