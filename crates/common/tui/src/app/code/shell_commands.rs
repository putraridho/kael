//! Owns the commands that need no providers and no terminal setup: `update`, `uninstall`,
//! `plugins`, `ext`, `check` and `agents`.

use std::io::IsTerminal;
use crate::render::Style;

/// `kael update [--yes]`: the same as `/update`, from the shell. Asks on the terminal unless
/// `--yes`; without a terminal to ask on, only `--yes` updates. Exit code: 0 updated or already
/// the newest, 1 refused or failed, 2 not confirmed.
pub(super) fn update_command(yes: bool) -> i32 {
    use crate::app::self_update as selfupdate;
    use crate::app::self_update::Prepared;
    use std::io::{BufRead, IsTerminal, Write};
    let source = match selfupdate::source() {
        Ok(source) => source,
        Err(why) => {
            eprintln!("cannot update: {why}");
            return 1;
        }
    };
    eprintln!("checking {} for a new version...", source.label(|d| d.display().to_string()));
    let (lines, question, action) = match selfupdate::prepare(&source) {
        Prepared::UpToDate(lines) => {
            lines.iter().for_each(|l| println!("{l}"));
            return 0;
        }
        Prepared::Refused(lines) => {
            lines.iter().for_each(|l| println!("{l}"));
            return 1;
        }
        Prepared::Offer { lines, question, action } => (lines, question, action),
    };
    lines.iter().for_each(|l| println!("{l}"));
    if !yes {
        if !std::io::stdin().is_terminal() {
            eprintln!("not updated: run it in a terminal to be asked, or pass --yes");
            return 2;
        }
        eprint!("{question}");
        let _ = std::io::stderr().flush();
        let mut answer = String::new();
        let _ = std::io::stdin().lock().read_line(&mut answer);
        if !matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes") {
            eprintln!("left as it is");
            return 2;
        }
    }
    match action.run(&mut |line| println!("  {}", crate::render::clean(line))) {
        Ok(version) => {
            println!("Kael {version} is installed");
            0
        }
        Err(why) => {
            eprintln!("{why}");
            1
        }
    }
}

/// `kael uninstall [--yes]`: remove the installed programs and the orchestrate mod, keeping
/// settings and sessions. Asks on the terminal unless `--yes`; without a terminal to ask on,
/// only `--yes` removes anything. Exit code: 0 removed, 1 refused or failed, 2 not confirmed.
pub(super) fn uninstall_command(yes: bool) -> i32 {
    use crate::app::uninstall;
    use std::io::{BufRead, IsTerminal, Write};
    let plan = match uninstall::plan() {
        Ok(plan) => plan,
        Err(why) => {
            eprintln!("cannot uninstall: {why}");
            return 1;
        }
    };
    if let Some(kind) = &plan.package {
        println!("this copy of Kael was installed from the .{kind} package, so its package manager removes it:");
        println!("  {}", uninstall::package_command(kind));
        return 1;
    }
    println!("this removes:");
    for file in &plan.files {
        println!("  {}", crate::render::clean(&file.display().to_string()));
    }
    for mods in &plan.mods {
        println!("  {}", crate::render::clean(&format!("{} (the kael-claude mod)", mods.display())));
    }
    println!("settings, API key, sessions and the audit log stay");
    if !yes {
        if !std::io::stdin().is_terminal() {
            eprintln!("not uninstalled: run it in a terminal to be asked, or pass --yes");
            return 2;
        }
        eprint!("Uninstall Kael now? [y/N] ");
        let _ = std::io::stderr().flush();
        let mut answer = String::new();
        let _ = std::io::stdin().lock().read_line(&mut answer);
        if !matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes") {
            eprintln!("left as it is");
            return 2;
        }
    }
    match uninstall::apply(&plan) {
        Ok(outcome) => {
            println!("removed {} program(s){}", outcome.removed.len(), if outcome.mods_removed { " and the orchestrate mod" } else { "" });
            if let Some(running) = outcome.running_left {
                println!("close Kael, then delete {} to finish", running.display());
            }
            0
        }
        Err(why) => {
            eprintln!("{why}");
            1
        }
    }
}

/// `kael plugins ...`, in the current folder.
pub(super) fn plugins_command(words: &[String], yes: bool, no_color: bool) -> i32 {
    let style = if no_color { Style::off() } else { Style::detect(std::io::stdout().is_terminal()) };
    let width = if std::io::stdout().is_terminal() { crate::tty::terminal_guard::width() } else { crate::render::terminal_width() };
    if let [does, name] = words {
        let user = kael_approval::application::extensions::config_dir(|n| std::env::var(n).ok());
        if does == "update" && user.is_some_and(|user| kael_approval::application::extension_market::listing::list(&user).iter().any(|pack| pack.name == *name)) {
            return ext_command(&crate::app::extension_cli::ExtAction::Update(Some(name.clone())), no_color);
        }
    }
    match std::env::current_dir() {
        Ok(dir) => crate::repl::plugin_shell::run(words, yes, &dir, style, width),
        Err(e) => {
            eprintln!("kael plugins: no current folder: {e}");
            1
        }
    }
}

/// `kael ext ...`: no providers and no terminal setup, only the config folder.
pub(super) fn ext_command(action: &crate::app::extension_cli::ExtAction, no_color: bool) -> i32 {
    let style = if no_color { Style::off() } else { Style::detect(std::io::stdout().is_terminal()) };
    let Some(user) = kael_approval::application::extensions::config_dir(|n| std::env::var(n).ok()) else {
        eprintln!("kael: no config folder for extensions (HOME is not set; or set KAEL_CONFIG_DIR)");
        return 1;
    };
    let outcome = crate::app::extension_cli::run(action, &user, style);
    println!("{}", outcome.text);
    outcome.code
}

/// `kael check <name> [args]`: run a shipped project check over the current folder.
pub(super) fn check_command(check: kael_checks::interface::Builtin, args: &[String]) -> i32 {
    match std::env::current_dir() {
        Ok(dir) => check.run(args, &dir, kael_checks::interface::PROGRAM).print(),
        Err(e) => {
            eprintln!("kael check: no current folder: {e}");
            1
        }
    }
}

/// `kael agents`: every worker still open on this machine. Exit code 0, or 1 without
/// a state folder to read.
pub(super) fn agents_command(no_color: bool) -> i32 {
    let style = if no_color { Style::off() } else { Style::detect(std::io::stdout().is_terminal()) };
    let Some(state) = kael_shared::infrastructure::jsonl_log::state_dir() else {
        eprintln!("kael agents: no state folder (HOME is not set)");
        return 1;
    };
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64);
    let rows: Vec<crate::render::AgentRow> = kael_orchestration::infrastructure::worker_file::every_open_worker(&state)
        .into_iter()
        .map(|w| crate::render::AgentRow {
            id: w.worker_id,
            provider: w.provider,
            model: w.model,
            state: w.state.word(),
            age_ms: now.saturating_sub(w.created_ms),
            repo: w.repo,
            part: w.part.title,
            activity: w.activity,
        })
        .collect();
    let home = std::env::var_os("HOME").map(std::path::PathBuf::from);
    let width = if std::io::stdout().is_terminal() { crate::tty::terminal_guard::width() } else { crate::render::terminal_width() };
    println!("{}", crate::render::agents_list_text(&rows, home.as_deref(), style, width));
    0
}

/// `kael trial export|report`: the routing trial's numbers. Nothing is sent: export writes a
/// file the person reads first, report prints. Exit code 0, 1 on a file it cannot read or write.
pub(super) fn trial_command(action: &crate::cli_args::TrialAction) -> i32 {
    use crate::cli_args::TrialAction;
    use kael_turn::domain::trial_export as trial;
    use kael_turn::infrastructure::trial_export as file;
    let local = || match kael_shared::infrastructure::jsonl_log::state_dir() {
        Some(state) => Ok(trial::export_rows(&kael_turn::infrastructure::audit::read(&kael_turn::infrastructure::audit::path_in(&state)))),
        None => Err("no state folder (HOME is not set)".to_string()),
    };
    let result = match action {
        TrialAction::Export { out } => local().and_then(|rows| {
            let text = file::export_text(&rows);
            match out {
                None => {
                    print!("{text}");
                    Ok(())
                }
                Some(path) => std::fs::write(path, text).map_err(|e| format!("cannot write {}: {e}", path.display())).map(|()| {
                    eprintln!("Wrote {} trial turns to {}. Read it before you share it; nothing was sent.", rows.len(), path.display());
                }),
            }
        }),
        TrialAction::Report { files } if files.is_empty() => local().map(|rows| println!("{}", trial::report_text(&rows))),
        TrialAction::Report { files } => files
            .iter()
            .map(|path| std::fs::read_to_string(path).map(|text| file::rows_from_text(&text)).map_err(|e| format!("cannot read {}: {e}", path.display())))
            .collect::<Result<Vec<_>, _>>()
            .map(|all| println!("{}", trial::report_text(&trial::merge_exports(all)))),
    };
    match result {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("kael trial: {e}");
            1
        }
    }
}
