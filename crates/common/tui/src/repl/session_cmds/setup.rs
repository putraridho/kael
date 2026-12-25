//! The project and setup commands: `/memory`, `/config`, `/update`, `/terminal-setup`.

use crate::render::Notice;
use super::{clip, tilde};
use std::path::{Path, PathBuf};

use kael_approval::domain::settings_document;
use crate::repl::session::{Io, Repl};
use kael_catalog::domain::opencode_go::KEY_SETTING as OPENCODE_KEY;
use kael_shared::infrastructure::env_file as envfile;
use crate::app::host;
use kael_shared::infrastructure::jsonl_log as log;
use crate::tty::terminal_setup as termsetup;
use crate::tty::terminal_setup::{Installed, TermEnv};
use crate::render as uifmt;
use crate::render::{ConfigRow, TerminalSetupFacts};

/// The instruction files the CLIs read, in the order `/memory` opens them.
const INSTRUCTION_FILES: [&str; 3] = ["AGENTS.md", "CLAUDE.md", "GEMINI.md"];

impl Repl {

    /// `/memory`: open the first instructions file that exists (else a new AGENTS.md).
    pub(in crate::repl) fn memory(&mut self) {
        let style = self.out_style();
        let dir = self.engine.dir().to_path_buf();
        let existing: Vec<&str> = INSTRUCTION_FILES.iter().copied().filter(|f| dir.join(f).is_file()).collect();
        let file = existing.first().copied().unwrap_or("AGENTS.md");
        self.console.out(&format!(
            "  {}",
            style.dim("Codex reads AGENTS.md, Claude CLAUDE.md, Gemini GEMINI.md; /init writes AGENTS.md and points the others at it.")
        ));
        match self.console.with_terminal(|| host::editor::edit_file(&dir.join(file))) {
            Ok(()) if dir.join(file).is_file() => self.console.out(&format!("{} {file} saved; every model reads it from the next turn", Notice::Done.paint(style))),
            Ok(()) => self.console.out(&format!("  {}", style.dim(&format!("{file} was not created.")))),
            Err(e) => self.console.out(&format!("{} {e}", Notice::Failed.paint(style))),
        }
    }


    /// `/config`.
    pub(in crate::repl) fn config_text(&self) -> String {
        let row = |name: &str, value: String, change: &str| ConfigRow { name: name.into(), value, change: change.into() };
        let on_off = |on: bool| if on { "on" } else { "off" }.to_string();
        let session = vec![
            row("mode", self.engine.mode().to_string(), "/mode, Shift-Tab"),
            row("model", self.engine.pin().to_string(), "/model"),
            row("routing", on_off(self.engine.enabled()), "/provider auto|off"),
            row("workers", on_off(self.engine.orchestrate()), "/agents"),
            row("grilling", self.engine.grilling().as_str().into(), "/settings grilling"),
            row("uncensored model", crate::repl::session_cmds::uncensored::setting_name(self.engine.uncensored_model()), "/settings uncensored"),
        ];
        let shown = |name: &str| envfile::lookup(name).map(|v| clip(&v, 36)).unwrap_or_else(|| "(default)".into());
        let set = |name: &str| if envfile::lookup(name).is_some_and(|v| !v.is_empty()) { "set" } else { "not set" }.to_string();
        let mut env = vec![
            row("CODE_ALLOWED_TOOLS", shown("CODE_ALLOWED_TOOLS"), "tools allowed without asking"),
            row("DOWNGRADE_AFTER", shown("DOWNGRADE_AFTER"), "turns before a cheaper tier is tried"),
            row("CODE_STRONG_THRESHOLD", shown("CODE_STRONG_THRESHOLD"), "when routing is off: hard-task cut-off"),
            row("JEV_CHAINS", set("JEV_CHAINS"), "model order per task (JSON)"),
            row("PAGER", shown("PAGER"), "long output and /diff"),
            row("EDITOR", shown("VISUAL").replace("(default)", &shown("EDITOR")), "/edit and /memory"),
            row("JEV_API_KEY", crate::app::key_setup::config_value(), &format!("lets Jev pick the model: `{} key`", crate::app::key_setup::program_name())),
            row("DEEPSEEK_API_KEY", set("DEEPSEEK_API_KEY"), "DeepSeek through Claude Code"),
            row(OPENCODE_KEY, set(OPENCODE_KEY), "OpenCode's Go plan through Claude Code"),
        ];
        env.extend(kael_catalog::domain::uncensored::HOSTS.iter().map(|h| row(h.key_setting, set(h.key_setting), &format!("uncensored turns on {}", h.label))));
        let home = self.home.clone();
        let env_file = envfile::env_file_path(std::env::var("JEV_ROUTER_ENV").ok(), home.clone());
        let state = log::state_dir();
        let mut files: Vec<(String, String)> = Vec::new();
        let tilde = |p: &Path| tilde(p, home.as_deref());
        if let Some(f) = env_file {
            files.push(("settings".into(), tilde(&f)));
        }
        files.push(("permissions".into(), tilde(&self.engine.dir().join(settings_document::LOCAL_SETTINGS))));
        if let Some(s) = &state {
            files.push(("history".into(), tilde(&crate::input::line_editor::history::history_path(s))));
            files.push(("logs".into(), tilde(s)));
        }
        if let Some(p) = self.engine.session_path() {
            files.push(("session".into(), tilde(p)));
        }
        uifmt::config_text(&session, &env, &files, self.console.width(), self.out_style())
    }

    /// `/update`: look for a newer release (or, in a build from a checkout, the checkout's
    /// upstream), show what is new, and after a yes install it. The running session keeps the old program until it is restarted.
    pub(in crate::repl) fn update(&mut self, io: &mut Io<'_>) {
        use crate::app::self_update as selfupdate;
        use crate::app::self_update::Prepared;
        let style = self.out_style();
        let source = match selfupdate::source() {
            Ok(source) => source,
            Err(why) => {
                self.console.out(&format!("{} cannot update: {why}", Notice::Failed.paint(style)));
                return;
            }
        };
        let home = self.home.as_deref();
        self.console.out(&style.dim(&format!("  checking {} for a new version...", source.label(|d| tilde(d, home)))));
        let (lines, question, action) = match selfupdate::prepare(&source) {
            Prepared::UpToDate(lines) => {
                self.console.out(&format!("{} {}", Notice::Done.paint(style), lines.join("\n")));
                return;
            }
            Prepared::Refused(lines) => {
                self.console.out(&format!("{} {}", Notice::Failed.paint(style), lines.join("\n  ")));
                return;
            }
            Prepared::Offer { lines, question, action } => (lines, question, action),
        };
        let mut shown = lines.into_iter();
        if let Some(head) = shown.next() {
            self.console.out(&format!("  {}", style.bold(&head)));
        }
        for line in shown {
            self.console.out(&format!("  {}", style.dim(&line)));
        }
        let Some(confirm) = io.confirm.as_mut() else {
            self.console.out(&format!("{} Not updated: asking needs a terminal. Run `kael update` in one.", Notice::NeedsYou.paint(style)));
            return;
        };
        if !confirm.confirm(question) {
            self.console.out(&format!("  {}", style.dim("Left as it is.")));
            return;
        }
        let console = &self.console;
        match action.run(&mut |line| console.out(&format!("  {}", style.dim(&crate::render::clean(line))))) {
            Ok(version) => self.console.out(&format!("{} Kael {version} is installed. Restart Kael to use it (this session keeps running the old one).", Notice::Done.paint(style))),
            Err(why) => self.console.out(&format!("{} {why}", Notice::Failed.paint(style))),
        }
    }

    /// `/uninstall`: remove the installed programs and the orchestrate mod. Settings, the
    /// API key, sessions and the audit log are kept; a native package stays with its manager.
    pub(in crate::repl) fn uninstall(&mut self, io: &mut Io<'_>) {
        use crate::app::uninstall;
        let style = self.out_style();
        let home = self.home.clone();
        let plan = match uninstall::plan() {
            Ok(plan) => plan,
            Err(why) => {
                self.console.out(&format!("{} cannot uninstall: {why}", Notice::Failed.paint(style)));
                return;
            }
        };
        if let Some(kind) = &plan.package {
            self.console.out(&format!("{} this copy of Kael was installed from the .{kind} package, so its package manager removes it:", Notice::NeedsYou.paint(style)));
            self.console.out(&format!("  {}", style.bold(&uninstall::package_command(kind))));
            return;
        }
        self.console.out("  this removes:");
        for file in &plan.files {
            self.console.out(&format!("    {}", style.dim(&crate::render::clean(&tilde(file, home.as_deref())))));
        }
        for mods in &plan.mods {
            let shown = tilde(mods, home.as_deref());
            self.console.out(&format!("    {}", style.dim(&crate::render::clean(&format!("{shown} (the kael-claude mod)")))));
        }
        self.console.out(&format!("  {}", style.dim("settings, API key, sessions and the audit log stay")));
        let Some(confirm) = io.confirm.as_mut() else {
            self.console.out(&format!("{} Not uninstalled: asking needs a terminal. Run `kael uninstall --yes` in one.", Notice::NeedsYou.paint(style)));
            return;
        };
        if !confirm.confirm("Uninstall Kael now? [y/N] ") {
            self.console.out(&format!("  {}", style.dim("Left as it is.")));
            return;
        }
        match uninstall::apply(&plan) {
            Ok(outcome) => {
                let plural = if outcome.removed.len() == 1 { "program" } else { "programs" };
                self.console.out(&format!("{} removed {} {plural}{}", Notice::Done.paint(style), outcome.removed.len(), if outcome.mods_removed { " and the orchestrate mod" } else { "" }));
                if let Some(running) = outcome.running_left {
                    let shown = tilde(&running, home.as_deref());
                    self.console.out(&format!("  {}", style.dim(&format!("{} is the running program; close Kael and delete it to finish", crate::render::clean(&shown)))));
                }
                self.console.out(&format!("  {}", style.dim("Quit Kael now; settings, API key, sessions and the audit log were kept.")));
            }
            Err(why) => self.console.out(&format!("{} {why}", Notice::Failed.paint(style))),
        }
    }

    /// `/terminal-setup [install]`.
    pub(in crate::repl) fn terminal_setup(&mut self, install: bool, io: &mut Io<'_>) {
        let style = self.out_style();
        let terminal = termsetup::detect(&TermEnv::from_process());
        let config_home = std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| self.home.as_ref().map(|h| Path::new(h).join(".config")))
            .unwrap_or_else(|| PathBuf::from(".config"));
        let file = terminal.map(|t| t.config_file(&config_home));
        let facts = TerminalSetupFacts {
            terminal: terminal.map(|t| t.name().to_string()),
            file: file.as_deref().map(|f| tilde(f, self.home.as_deref())).unwrap_or_default(),
            snippet: terminal.map(|t| t.snippet().to_string()).unwrap_or_default(),
            reload: terminal.map(|t| t.reload_hint().to_string()).unwrap_or_default(),
            can_install: terminal.is_some_and(|t| t.can_append()),
        };
        if !install {
            self.page_out(&uifmt::terminal_setup_text(&facts, style));
            return;
        }
        let (Some(terminal), Some(file)) = (terminal, file) else {
            self.page_out(&uifmt::terminal_setup_text(&facts, style));
            return;
        };
        if !terminal.can_append() {
            self.console.out(&format!("{} {}'s config needs the lines placed by hand:", Notice::NeedsYou.paint(style), terminal.name()));
            self.page_out(&uifmt::terminal_setup_text(&facts, style));
            return;
        }
        let Some(confirm) = io.confirm.as_mut() else {
            self.console.out(&format!("{} Not changed: asking needs a terminal.", Notice::NeedsYou.paint(style)));
            return;
        };
        if !confirm.confirm(&format!("Add Shift-Enter to {}? [y/N] ", facts.file)) {
            self.console.out(&format!("  {}", style.dim("Left as it is.")));
            return;
        }
        match termsetup::install(terminal, &file) {
            Ok(Installed::Added { backup }) => {
                let kept = backup.map(|b| format!(" (the old one is {})", tilde(&b, self.home.as_deref()))).unwrap_or_default();
                self.console.out(&format!("{} added to {}{kept}. Then: {}.", Notice::Done.paint(style), facts.file, facts.reload));
            }
            Ok(Installed::AlreadyThere) => self.console.out(&format!("  {}", style.dim(&format!("{} has it already. {}.", facts.file, facts.reload)))),
            Err(e) => self.console.out(&format!("{} not changed: {e}", Notice::Failed.paint(style))),
        }
    }
}
