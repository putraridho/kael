//! `/plan` where no screen keeps the plan in view: it prints the plan, changes it, and starts
//! the build.

use kael_approval::domain::mode::Mode;
use kael_turn::domain::plan_notes::BUILD;

use crate::plan_command::{change, text, PlanCmd};
use crate::repl::session::{Flow, Io, Repl};

impl Repl {
    pub(super) async fn plan(&mut self, cmd: &PlanCmd, io: &mut Io<'_>) -> Flow {
        let plan = self.engine.plan().unwrap_or_default();
        if matches!(cmd, PlanCmd::Build | PlanCmd::Auto) {
            if plan.is_empty() || plan.finished() {
                self.console.out("  There is no step of a plan left to build.");
                return Flow::Continue;
            }
            if *cmd == PlanCmd::Auto {
                self.console.out("  Note: auto-build only continues across turns in the full-screen terminal; running one build turn here.");
            }
            if self.engine.mode() == Mode::Plan {
                let mode = self.adopt_mode(self.before_plan.unwrap_or(Mode::Edit));
                self.console.out(&format!("  mode: {}", crate::views::status_facts::prompt::mode_line(mode)));
            }
            return self.prompt(BUILD, io).await;
        }
        if *cmd == PlanCmd::Stop {
            self.console.out("  Auto-build is only active in the full-screen terminal.");
            return Flow::Continue;
        }
        let shown = match change(cmd, &plan) {
            Ok(None) => Ok(plan),
            Ok(Some(change)) => self.engine.change_plan(&change),
            Err(why) => Err(why),
        };
        match shown {
            Ok(plan) if plan.is_empty() => self.console.out("  No plan. Ask for one, or write its first step: /plan add <step>"),
            Ok(plan) => self.console.out(&text(&plan).lines().map(|l| format!("  {l}")).collect::<Vec<_>>().join("\n")),
            Err(why) => self.console.out(&format!("  {why}")),
        }
        Flow::Continue
    }
}
