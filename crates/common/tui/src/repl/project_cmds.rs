//! `/project` (kind, map, checks with a fix loop, notes) and the context helpers that go
//! with it: project memory in front of a session's first message, and auto-compaction.
//! The rules live in [`kael_orchestration::infrastructure::project_kind`], [`kael_session::infrastructure::repository_map`], [`kael_session::infrastructure::project_memory`] and
//! [`kael_session::domain::context_intelligence`]; this maps them onto the screen.

use kael_shared::domain::kbd::{cap, text};
use crate::repl::session::{Flow, Io, Repl};
use crate::repl::session_cmds::Compacted;
use kael_session::domain::context_intelligence as ctxintel;
use kael_session::domain::context_intelligence::AutoCompact;
use kael_shared::infrastructure::env_file as envfile;
use crate::app::host;
use crate::render::look::{dashed, menu_top, Look};
use crate::render::sheet::{self, Sheet};
use crate::render::text::count;
use crate::repl::project_command::ProjectCmd;
use kael_orchestration::infrastructure::project_kind as projectkind;
use kael_orchestration::infrastructure::project_kind::{Check, Project};
use kael_session::infrastructure::project_memory::Memory;
use kael_session::infrastructure::repository_map as repomap;

/// How many times `/project check ... fix` asks the model to fix and reruns.
pub(super) const FIX_ROUNDS: usize = 3;

/// Characters of repo map a `/project map` puts in front of the model.
const MAP_BUDGET: usize = 6_000;

/// What the model is told when a check failed and it is to fix it.
pub(super) fn fix_prompt(check: Check, command: &str, round: usize) -> String {
    format!(
        "The {check} check (`{command}`) failed; its output is above (attempt {round} of {FIX_ROUNDS}). Fix the cause in the code, \
without weakening or deleting the check. I will run it again when you are done."
    )
}

/// What the model is asked after a fix made the check pass: make the correction permanent.
pub(super) fn persist_prompt(check: Check, command: &str) -> String {
    format!(
        "The {check} check (`{command}`) failed and your fix made it pass. Now make the correction permanent: add a regression \
check that would have caught this failure (a test, a lint rule, or a tightened existing check) so it cannot recur."
    )
}

impl Repl {
    pub(super) async fn project(&mut self, cmd: ProjectCmd, io: &mut Io<'_>) -> Flow {
        match cmd {
            ProjectCmd::Overview => self.page_out(&self.project_overview()),
            ProjectCmd::Map(words) => self.repo_map(&words),
            ProjectCmd::Check { check, fix } => return self.run_check(check, fix, io).await,
            ProjectCmd::Note(text) => self.add_note(&text),
            ProjectCmd::Notes => self.page_out(&self.notes_text()),
            ProjectCmd::Forget(n) => self.forget_note(n),
        }
        Flow::Continue
    }

    fn memory_store(&self) -> Option<Memory> {
        self.engine.state_dir().map(|state| Memory::load(state, self.engine.dir()))
    }

    /// The project memory a session's first message starts with.
    pub(super) fn memory_note(&self) -> Option<String> {
        self.memory_store().and_then(|m| m.as_note())
    }

    /// The look and the width cards and pages of this module are drawn in.
    fn card_look(&self) -> (Look, usize) {
        (Look::new(self.out_style()), sheet::sheet_width(self.console.width()))
    }

    fn project_overview(&self) -> String {
        let (lk, width) = self.card_look();
        let found = projectkind::detect(self.engine.dir());
        let notes = self.memory_store().map_or(0, |m| m.notes().len());
        let mut lines = vec![menu_top("project", &count(notes, "note"), width, &lk)];
        if found.is_empty() {
            lines.push(lk.secondary("No Cargo.toml, package.json, pyproject.toml or go.mod here, so no checks to run."));
        }
        for p in &found {
            lines.push(lk.ink(&p.kind.to_string()));
            for check in [Check::Test, Check::Lint, Check::Build, Check::FeatureMap, Check::Comments] {
                if let Some(command) = p.command(check) {
                    lines.push(format!("  {}{}", lk.faint(&format!("{check:<11}")), lk.secondary(command)));
                }
            }
        }
        lines.push(dashed(width, &lk));
        lines.push(lk.faint("/project map · /project check [test|lint|build|feature_map|comments] [fix] · /project note <text>"));
        lines.join("\n")
    }

    fn repo_map(&mut self, words: &[String]) {
        let (lk, _) = self.card_look();
        let map = repomap::build(self.engine.dir());
        if map.is_empty() {
            return self.console.out(&format!("  {}", lk.secondary("No source files with symbols found (Rust, Python, JS/TS and Go are read).")));
        }
        let text = repomap::render(&map, words, MAP_BUDGET);
        self.carry.push(repomap::note(&text));
        self.console.out(&text);
        self.console.out(&format!("  {}", lk.faint(&format!("{} mapped · the map goes with your next message", count(map.len(), "file")))));
    }

    /// The command for `check`, or why there is none.
    fn check_command(&self, check: Check) -> Result<(Project, String), String> {
        let found = projectkind::detect(self.engine.dir());
        if found.is_empty() {
            return Err("This folder is not a Cargo, npm, Python or Go project.".into());
        }
        found
            .into_iter()
            .find_map(|p| p.command(check).map(str::to_string).map(|c| (p, c)))
            .ok_or_else(|| format!("No {check} command known for this project; /project lists what is."))
    }

    /// Run the check; with `fix`, ask the model to repair each failure and rerun, up to
    /// [`FIX_ROUNDS`] times.
    async fn run_check(&mut self, check: Check, fix: bool, io: &mut Io<'_>) -> Flow {
        let (lk, _) = self.card_look();
        match self.check_command(check) {
            Ok((_, command)) => self.run_check_command(check, &command, fix, io).await,
            Err(why) => {
                self.console.out(&format!("  {}", lk.secondary(&why)));
                Flow::Continue
            }
        }
    }

    /// The card a check opens with: the check, the command behind the rule, and the fix loop.
    fn check_card(&self, check: Check, command: &str, fix: bool) -> Vec<String> {
        let (lk, width) = self.card_look();
        let about = if fix { format!("a failure goes to the model to fix, then it runs again, up to {FIX_ROUNDS} times") } else { "a failure's output goes with your next message".to_string() };
        let card = Sheet { title: "check", right: check.to_string(), about: Some(about), body: vec![crate::render::clean(command).into_owned()], ..Sheet::default() };
        sheet::sheet(&card, width, &lk)
    }

    pub(super) async fn run_check_command(&mut self, check: Check, command: &str, fix: bool, io: &mut Io<'_>) -> Flow {
        let (lk, _) = self.card_look();
        self.check_card(check, command, fix).iter().for_each(|r| self.console.out(r));
        for round in 1..=FIX_ROUNDS {
            if self.console.is_beside() {
                self.console.out(&format!("  {}", lk.faint(text!("it runs beside the answer; ", cap::CTRL_C, " stops both, ", cap::ESC, " the answer alone"))));
            }
            self.console.out(&format!("  {}  {}", lk.faint("→ run"), lk.secondary(&format!("{}{}", crate::render::clean(command), if round > 1 { format!("   attempt {round} of {FIX_ROUNDS}") } else { String::new() }))));
            let run = self.run_stoppable(command, move |line| format!("    {}", lk.faint(&crate::render::clean(line))), io).await;
            if run.failed.is_none() && run.code == Some(0) {
                self.console.out(&format!("{} {}", lk.added("✓"), lk.ink(&format!("{check} passed"))));
                if fix && round > 1 {
                    let answered = self.prompt(&persist_prompt(check, command), io).await;
                    if !matches!(answered, Flow::Continue) {
                        return answered;
                    }
                }
                return Flow::Continue;
            }
            self.carry.push(host::shell::shell_note(&run));
            if run.stopped {
                self.console.out(&format!("{} {}", lk.alert("■"), lk.ink(&format!("{check} stopped"))));
                return Flow::Continue;
            }
            if !fix {
                self.console.out(&format!("{} {} {}", lk.alert("✗"), lk.ink(&format!("{check} failed")), lk.faint("· the output goes with your next message; /project check fix repairs and reruns")));
                return Flow::Continue;
            }
            if round == FIX_ROUNDS {
                self.console.out(&format!("{} {} {}", lk.alert("✗"), lk.ink(&format!("{check} still fails after {FIX_ROUNDS} fix attempts")), lk.faint("· the output goes with your next message")));
                return Flow::Continue;
            }
            self.engine.set_waits_for_workers(true);
            let answered = self.prompt(&fix_prompt(check, command, round), io).await;
            self.engine.set_waits_for_workers(false);
            if !matches!(answered, Flow::Continue) || self.carry_waiting() {
                return answered;
            }
        }
        Flow::Continue
    }

    /// Whether notes are still waiting: a turn that answered clears them.
    fn carry_waiting(&self) -> bool {
        !self.carry.is_empty()
    }

    fn add_note(&mut self, text: &str) {
        let (lk, _) = self.card_look();
        let Some(mut memory) = self.memory_store() else {
            return self.console.out(&format!("  {}", lk.secondary("Saving is switched off, so there is nowhere to keep notes.")));
        };
        match memory.add(text) {
            Ok(()) => self.console.out(&format!("{} {} {}", lk.ink("✓"), lk.ink(&format!("noted ({} for this project)", memory.notes().len())), lk.faint("· every new session starts with it"))),
            Err(e) => self.console.out(&format!("{} {}", lk.alert("✗"), lk.ink(&e.to_string()))),
        }
    }

    fn notes_text(&self) -> String {
        let (lk, width) = self.card_look();
        let notes = self.memory_store().map(|m| m.notes().to_vec()).unwrap_or_default();
        if notes.is_empty() {
            return format!("  {}", lk.secondary("No notes. /project note <text> keeps one that every session of this project starts with."));
        }
        let mut lines = vec![menu_top("project notes", &count(notes.len(), "note"), width, &lk)];
        lines.extend(notes.iter().enumerate().map(|(i, n)| format!("{} {}", lk.faint(&format!("{:>2}.", i + 1)), lk.secondary(n))));
        lines.push(lk.faint("/project forget <number> drops one"));
        lines.join("\n")
    }

    fn forget_note(&mut self, n: usize) {
        let (lk, _) = self.card_look();
        let Some(mut memory) = self.memory_store() else {
            return self.console.out(&format!("  {}", lk.secondary("Saving is switched off, so there are no notes.")));
        };
        match memory.forget(n) {
            Ok(gone) => self.console.out(&format!("{} {}", lk.ink("✓"), lk.ink(&format!("forgot \u{201c}{gone}\u{201d}")))),
            Err(e) => self.console.out(&format!("{} {}", lk.alert("✗"), lk.ink(&e.to_string()))),
        }
    }


    pub(super) fn auto_compact(&self) -> AutoCompact {
        AutoCompact::parse(envfile::lookup("JEV_AUTOCOMPACT").as_deref())
    }

    /// Before a message: compact first when the window is nearly full. `Some` when the
    /// person interrupted it and the message must not go.
    pub(super) async fn auto_compact_first(&mut self, io: &mut Io<'_>) -> Option<Flow> {
        if !self.auto_compact().due(self.context_percent(), self.log.turns().len()) {
            return None;
        }
        let (lk, width) = self.card_look();
        let card = Sheet { title: "compact", right: "auto".into(), about: Some(format!("context is {}% full: compacting before this message", self.context_percent().unwrap_or(100))), ..Sheet::default() };
        sheet::sheet(&card, width, &lk).iter().for_each(|r| self.console.out(r));
        match self.compact_session(None, io).await {
            Compacted::Aborted => Some(Flow::Aborted),
            Compacted::Stopped => {
                self.console.out(&format!("  {}", lk.faint("your message was not sent; ↑ brings it back")));
                Some(Flow::Continue)
            }
            Compacted::Ended => None,
        }
    }

    /// The `/context` sheet: the window from `facts`, shaded by what fills it.
    pub(super) fn context_breakdown(&self, facts: Option<&crate::render::ContextFacts>) -> String {
        let memory = self.memory_note();
        let b = ctxintel::breakdown(self.log.turns(), &self.carry, memory.as_deref());
        crate::views::context_breakdown::breakdown_text(facts, &b, self.auto_compact(), self.console.width(), self.out_style())
    }
}
