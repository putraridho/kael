//! The conversation as context: `/compact`, `/context`, `/cost`, `/export`, `/copy`.

use crate::render::Notice;
use std::io::IsTerminal;
use super::{resolve};

use crate::repl::session::turn_race::{run_turn, TurnEnd};
use crate::repl::session::{Flow, Io, Repl};
use jev_catalog::domain::model_table as catalog;
use crate::app::host;
use crate::app::host::clipboard::Copied;
use jev_shared::domain::utc::utc_stamp;
use jev_session::domain::turn_status::TurnStatus;
use crate::render as uifmt;
use crate::render::{ContextFacts, CostRow};
use jev_turn::infrastructure::canned::{compact_note, compact_prompt};
#[cfg(test)]
use jev_turn::infrastructure::canned::{compact_excerpt, COMPACT_HISTORY_BYTES};

impl Repl {
    /// `/compact`: ask for a summary (read-only), then start fresh with it waiting for the
    /// next message.
    pub(in crate::repl) async fn compact(&mut self, focus: Option<&str>, io: &mut Io<'_>) -> Flow {
        let style = self.out_style();
        if self.log.is_empty() {
            self.console.out(&format!("  {}", style.dim("Nothing to compact yet: no turns in this session.")));
            return Flow::Continue;
        }
        let prompt = compact_prompt(focus, &self.engine.sessions);
        let end = {
            let context = self.engine.summary_context();
            run_turn(context.engine, &self.console, &prompt, io.interrupt).await
        };
        let TurnEnd::Done(report, elapsed) = end else { return Flow::Aborted };
        self.finish(&report, elapsed);
        if report.status != TurnStatus::Answered || report.text.trim().is_empty() {
            self.console.out(&format!("{} Not compacted: no summary came back, so the session is as it was.", Notice::Failed.paint(style)));
            return Flow::Continue;
        }
        let turns = self.log.turns().len();
        let waiting = std::mem::take(&mut self.carry);
        self.fresh_session();
        self.carry.push(compact_note(&report.text));
        self.carry.extend(waiting);
        let noun = if turns == 1 { "turn" } else { "turns" };
        self.console.out(&format!("{} compacted {turns} {noun}: your next message starts a fresh session from the summary above", Notice::Done.paint(style)));
        Flow::Continue
    }

    /// How full the last model's context window is, in percent, when known.
    pub fn context_percent(&self) -> Option<u8> {
        let last = self.log.turns().iter().rev().find(|t| t.usage.is_some())?;
        let usage = last.usage.unwrap_or_default();
        let window = last.route.as_ref().and_then(|(p, m)| catalog::find(*p, m)).map(|s| self.engine.runtime.window_of(s))?;
        let used = usage.context_tokens?;
        (window > 0).then(|| ((used.saturating_mul(100)) / window).min(100) as u8)
    }

    /// `/context`.
    pub(in crate::repl) fn context_text(&self) -> String {
        let last = self.log.turns().iter().rev().find(|t| t.usage.is_some());
        let facts = last.map(|t| {
            let usage = t.usage.unwrap_or_default();
            let window = t.route.as_ref().and_then(|(p, m)| catalog::find(*p, m)).map(|s| self.engine.runtime.window_of(s));
            ContextFacts {
                model: t.model.clone(),
                used: usage.context_tokens,
                window,
                turns: self.log.turns().len(),
                carried: self.carry.len(),
            }
        });
        self.context_breakdown(facts.as_ref())
    }

    /// `/cost`.
    pub(in crate::repl) fn cost_text(&self) -> String {
        let (rows, total) = self.log.totals();
        let to_row = |t: &jev_session::domain::session_log::ModelTotal| CostRow {
            model: t.model.clone(),
            turns: t.turns,
            in_tokens: t.in_tokens,
            cached_tokens: t.cached_tokens,
            out_tokens: t.out_tokens,
            elapsed_ms: t.elapsed_ms,
            unreported_turns: t.unreported_turns,
        };
        let rows: Vec<CostRow> = rows.iter().map(to_row).collect();
        let facts = crate::views::status_facts::providers::status_facts(&self.engine, self.last_summary.as_ref(), self.home.as_deref(), self.now());
        let plans: Vec<(String, String, f64)> = facts.ready.iter().filter_map(|r| r.plan_used.map(|u| (r.provider.clone(), r.plan_window.clone().unwrap_or_default(), u))).collect();
        let mut extra = Vec::new();
        if !self.engine.guards.meter.is_empty() {
            extra.push(("model attempts (includes failures)".to_string(),
                jev_turn::domain::budget::meter_text(&self.engine.guards.meter, &self.engine.guards.budget, &[])));
        }
        let cache = jev_turn::domain::cache::cost_lines(&self.log);
        if !cache.is_empty() {
            extra.push(("cache by provider".to_string(), cache.join("\n")));
        }
        uifmt::cost_text(&rows, &to_row(&total), &plans, &extra, self.console.width(), self.out_style())
    }

    /// `/export [file]`: the conversation as Markdown, in the project unless a path says
    /// otherwise. An existing file is never overwritten.
    pub(in crate::repl) fn export(&mut self, path: Option<&str>) {
        let style = self.out_style();
        if self.log.is_empty() {
            self.console.out(&format!("  {}", style.dim("Nothing to export yet: no turns in this session.")));
            return;
        }
        let (when, stamp) = utc_stamp(self.now());
        let target = match path {
            Some(p) => resolve(p, self.engine.dir(), self.home.as_deref()),
            None => self.engine.dir().join(format!("jev-session-{stamp}.md")),
        };
        let text = jev_session::application::export::render(&self.log, jev_session::application::export::Format::of_path(&target), &self.engine.dir().display().to_string(), &when);
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let written = options.open(&target).and_then(|mut f| std::io::Write::write_all(&mut f, text.as_bytes()));
        match written {
            Ok(()) => {
                self.audit_event(jev_shared::domain::audit::Event::Export { path: target.display().to_string() });
                self.console.out(&format!("{} saved {} turns to {} (secrets masked)", Notice::Done.paint(style), self.log.turns().len(), target.display()));
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
                self.console.out(&format!("{} {} exists already; give another name: /export <file>", Notice::NeedsYou.paint(style), target.display()));
            }
            Err(e) => self.console.out(&format!("{} cannot write {}: {e}", Notice::Failed.paint(style), target.display())),
        }
    }

    /// `/copy`: the last answer to the clipboard.
    pub(in crate::repl) fn copy(&mut self) {
        let style = self.out_style();
        let Some(answer) = self.log.last_answer().map(str::to_string) else {
            self.console.out(&format!("  {}", style.dim("No answer to copy yet.")));
            return;
        };
        let lines = answer.lines().count();
        match host::clipboard::copy_to_clipboard(answer.trim_end(), std::io::stderr().is_terminal()) {
            Ok(Copied::By(tool)) => self.console.out(&format!("{} copied the last answer ({lines} lines) with {tool}", Notice::Done.paint(style))),
            Ok(Copied::Terminal) => self.console.out(&format!("{} sent the last answer ({lines} lines) to the terminal's clipboard", Notice::Done.paint(style))),
            Err(e) => self.console.out(&format!("{} not copied: {e}", Notice::Failed.paint(style))),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::{review_prompt, INIT_PROMPT};

    #[test]
    fn canned_prompts_say_what_to_do_and_take_a_focus() {
        assert!(review_prompt(None).contains("Do not edit any file"));
        assert!(review_prompt(Some("the parser")).ends_with("Focus on: the parser."));
        assert!(compact_prompt(Some("API"), &jev_session::domain::session::Sessions::new()).contains("Pay special attention to: API."));
        assert!(compact_note(" s \n").ends_with("not sent again):\n\ns"));
        assert!(INIT_PROMPT.contains("AGENTS.md") && INIT_PROMPT.contains("`@AGENTS.md`"));
    }

    #[test]
    fn compact_history_is_bounded_and_keeps_unicode_at_both_ends() {
        let text = format!("original goal\n{}\nlatest next step", "日本語🦀".repeat(20_000));
        let excerpt = compact_excerpt(&text, COMPACT_HISTORY_BYTES);
        assert!(excerpt.len() <= COMPACT_HISTORY_BYTES);
        assert!(excerpt.starts_with("original goal") && excerpt.ends_with("latest next step"));
        assert!(excerpt.contains("omitted to fit"));
        assert_eq!(compact_excerpt("small history", COMPACT_HISTORY_BYTES), "small history");
    }
}
