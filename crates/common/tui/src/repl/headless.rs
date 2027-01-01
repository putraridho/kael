//! `-p --output-format json`: the same one turn as [`Repl::one_shot`], with the result as a
//! JSON object on stdout instead of the answer text. (Its test is in `repl.rs`, with the rig.)

use kael_shared::domain::kbd::word;
use crate::render::Notice;
use std::future::Future;
use std::pin::Pin;
use std::time::Duration;

use crate::repl::session::turn_race::{run_turn, Interrupt, TurnEnd};
use crate::repl::session::Repl;
use crate::app::headless_output::{JsonResult, OutputFormat};
use kael_turn::domain::schedule::Repeat;
use crate::views::status_facts as views;

/// Where a one-shot turn sends the person for a command.
pub const TO_TYPE_AT: &str = "run kael in this folder, then ";

/// Waits for a delay; the real one sleeps, a test's returns at once.
pub type Pause = Box<dyn FnMut(Duration) -> Pin<Box<dyn Future<Output = ()> + Send>> + Send>;

/// The real pause: sleep.
pub fn sleeper() -> Pause {
    Box::new(|d| Box::pin(tokio::time::sleep(d)))
}

impl Repl {
    /// `-p ... --every <schedule>`: the same prompt again and again, each run a turn of this
    /// session, until `repeat.times` runs are done or Ctrl-C (also while waiting). The exit
    /// code is the last run's; a run that failed does not stop the loop, as a watcher must
    /// outlive one bad run. Each looks at the project's servers and plugins anew, and says what is new there.
    pub async fn repeat_shot(&mut self, prompt: &str, format: OutputFormat, repeat: &Repeat, interrupt: &mut dyn Interrupt, pause: &mut Pause) -> i32 {
        let style = self.console.err_style();
        let mut run = 0u32;
        loop {
            run += 1;
            let code = self.one_shot_as(prompt, format, interrupt).await;
            if code == 130 || repeat.times.is_some_and(|t| run >= t) {
                return code;
            }
            let Some(delay) = repeat.schedule.delay_from(kael_shared::infrastructure::jsonl_log::now_ms() / 1000) else {
                self.console.err(&format!("  {} the schedule never fires again", Notice::NeedsYou.paint(style)));
                return code;
            };
            self.console.err(&style.dim(&format!("  run {run} {}; next in {}s ({ctrl_c} stops)", if code == 0 { "answered" } else { "failed" }, delay.as_secs(), ctrl_c = word::CTRL_C)));
            interrupt.drain();
            let stopped = tokio::select! {
                () = (pause)(delay) => false,
                () = interrupt.wait() => true,
            };
            if stopped {
                return 130;
            }
            for news in self.project_servers_news(TO_TYPE_AT) {
                self.console.err(&crate::render::notice(Notice::NeedsYou, &news, style));
            }
        }
    }

    /// One turn printed in `format`. The process exit code, as for [`Repl::one_shot`].
    pub async fn one_shot_as(&mut self, prompt: &str, format: OutputFormat, interrupt: &mut dyn Interrupt) -> i32 {
        if format == OutputFormat::Text {
            return self.one_shot(prompt, interrupt).await;
        }
        let Some(prompt) = self.begin_shot(prompt) else { return 1 };
        match run_turn(&mut self.engine, &self.console, &prompt, interrupt).await {
            TurnEnd::Aborted => 130,
            TurnEnd::Done(mut report, elapsed) => {
                report.skipped.extend(self.hear_workers());
                self.console.out(&JsonResult::of(&report, elapsed.as_millis() as u64).line());
                self.finish(&report, elapsed);
                self.name_saved_session().await;
                views::turns::exit_code(report.status)
            }
        }
    }
}
