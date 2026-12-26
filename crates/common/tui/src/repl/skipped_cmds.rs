//! `/skipped`: what auto mode left out because nobody was there to say yes, and the person's yes to
//! one of those calls, which has the model make it now.

use kael_approval::domain::auto_skip::Skipped;
use kael_approval::domain::mode::Mode;
use kael_turn::application::turn_report::TurnReport;

use crate::render::look::{keys, menu_top, Look};
use crate::render::permissions::wrap_hard;
use crate::render::picker::{Choice, Picker};
use crate::render::sheet::{sheet_width, Tone};
use crate::render::Notice;
use crate::repl::session::{Flow, Io, Repl};

/// What to do with the list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkippedCmd {
    /// `/skipped`: show it.
    List,
    /// `/skipped <number>`: allow that call once and have the model make it.
    Run(usize),
    /// `/skipped clear`: empty it.
    Clear,
}

pub const USAGE: &str = "usage: /skipped [<number> | clear]";

impl SkippedCmd {
    /// What follows `/skipped` on the line: its first word, and whether there are more.
    pub fn parse(word: Option<&str>, more: bool) -> Result<Self, String> {
        match (word, more) {
            (None, _) => Ok(Self::List),
            (Some("clear"), false) => Ok(Self::Clear),
            (Some(n), false) => n.parse().ok().filter(|n| *n > 0).map(Self::Run).ok_or_else(|| USAGE.to_string()),
            _ => Err(USAGE.to_string()),
        }
    }
}

/// The rows of a call that the open picker shows. A longer one is shown whole, and asked about,
/// once it is picked.
const PICKER_ROWS: usize = 4;

/// Everything a yes covers, behind a gutter that marks where a line starts and where one only goes
/// on: wrapped, never cut.
fn call_rows(skipped: &Skipped, width: usize, lk: &Look) -> Vec<String> {
    let room = width.saturating_sub(5).max(1);
    let row = |(i, text): (usize, String)| format!("   {}{}", lk.faint(if i == 0 { "\u{2502} " } else { "\u{2506} " }), lk.ink(&text));
    skipped.shown().iter().flat_map(|line| wrap_hard(line, room).into_iter().enumerate().map(row).collect::<Vec<_>>()).collect()
}

/// Who wanted it: `Bash`, or `Bash · worker Release notes`.
fn wanted_by(skipped: &Skipped) -> String {
    let tool = crate::render::text::one_line(&skipped.tool);
    skipped.worker.as_ref().map_or_else(|| tool.clone(), |w| format!("{tool} \u{b7} worker {}", crate::render::text::one_line(w)))
}

/// Why it was left out, and for what cannot run from here, that it cannot.
fn why(skipped: &Skipped) -> String {
    let what = crate::render::text::one_line(&skipped.what);
    let not_here = match (&skipped.worker, skipped.can_run()) {
        (_, true) => "",
        (Some(_), _) => " (a worker's call cannot be run from here)",
        (None, _) => " (ask for it again while you are here)",
    };
    format!("it {what}{not_here}")
}

/// The printed list: every call whole, with its number, newest last.
fn skipped_sheet(rows: &[(usize, Skipped)], width: usize, lk: &Look) -> String {
    let w = sheet_width(width);
    let mut out = vec![menu_top("skipped", "", w, lk), lk.secondary("What auto mode left out in this conversation.")];
    for (number, skipped) in rows {
        out.push(String::new());
        out.push(format!("{} {}", lk.ink(&format!("{number:>2}")), lk.secondary(&wanted_by(skipped))));
        out.extend(call_rows(skipped, w, lk));
        out.extend(wrap_hard(&why(skipped), w.saturating_sub(3)).iter().map(|l| format!("   {}", lk.secondary(l))));
    }
    out.push(String::new());
    let mut hints = vec![("/skipped clear", "empties the list")];
    if rows.iter().any(|(_, skipped)| skipped.can_run()) {
        hints.insert(0, ("/skipped <number>", "runs it once"));
    }
    out.push(keys(&hints, w, lk));
    out.join("\n")
}

/// The list to choose from on the full screen: ⏎ runs `/skipped <number>`.
fn skipped_picker(rows: &[(usize, Skipped)], width: usize, lk: &Look) -> Picker {
    let w = sheet_width(width.saturating_sub(2));
    let choices = rows
        .iter()
        .map(|(number, skipped)| {
            let mut detail = call_rows(skipped, w, lk);
            let more = detail.len().saturating_sub(PICKER_ROWS);
            detail.truncate(PICKER_ROWS);
            if more > 0 {
                detail.push(lk.decide(&format!("   {more} more rows: Enter shows all of it and asks first")));
            }
            detail.push(format!("   {}", lk.secondary(&why(skipped))));
            let choice = Choice::new(number.to_string(), skipped.shown().join(" "), false).right(wanted_by(skipped)).detail(detail);
            if skipped.can_run() { choice.runs(format!("/skipped {number}")) } else { choice.tone(Tone::Off) }
        })
        .collect();
    Picker {
        title: "skipped".into(),
        about: Some("What auto mode left out in this conversation.".into()),
        choices,
        enter: "run it once".into(),
        esc: "close".into(),
        ..Picker::default()
    }
}

/// `2 things skipped in auto`.
fn count(skipped: usize) -> String {
    format!("{skipped} {} skipped in auto", if skipped == 1 { "thing" } else { "things" })
}

impl Repl {
    pub(super) async fn skipped(&mut self, cmd: SkippedCmd, io: &mut Io<'_>) -> Flow {
        match cmd {
            SkippedCmd::List => {
                let rows = self.engine.skips().rows();
                if rows.is_empty() {
                    self.say_dim("Nothing was skipped in this conversation. In auto mode, what is too risky to run with nobody there is listed here.");
                } else {
                    let (width, lk) = (self.console.width(), Look::new(self.out_style()));
                    self.pick_out(skipped_picker(&rows, width, &lk), &skipped_sheet(&rows, width, &lk));
                }
            }
            SkippedCmd::Clear => {
                let cleared = self.engine.skips().clear();
                self.console.out(&format!("{} the list of skipped calls is empty ({cleared} dropped)", Notice::Done.paint(self.out_style())));
            }
            SkippedCmd::Run(number) => return self.run_skipped(number, io).await,
        }
        Flow::Continue
    }

    /// Allow call `number` once, and send the model back to it. The yes ends with that turn, so one
    /// the model did not use cannot let something run hours later.
    async fn run_skipped(&mut self, number: usize, io: &mut Io<'_>) -> Flow {
        let label = format!("/skipped {number}");
        let Some(skipped) = self.engine.skips().get(number) else {
            self.say_dim(&format!("There is no {number} on the list of skipped calls: /skipped shows it."));
            return Flow::Continue;
        };
        if !skipped.can_run() {
            self.say_dim(&format!("{number} cannot be run from here: {}.", why(&skipped)));
            return Flow::Continue;
        }
        if self.engine.mode() == Mode::Plan {
            self.say_dim("Plan mode changes nothing. Leave it first (Shift-Tab or /mode), then run this again.");
            return Flow::Continue;
        }
        if self.hands_over(&label) {
            return Flow::Continue;
        }
        let rows = call_rows(&skipped, sheet_width(self.console.width()), &Look::new(self.out_style()));
        self.console.out(&rows.join("\n"));
        if rows.len() > PICKER_ROWS && io.confirm.as_mut().is_some_and(|c| !c.confirm("Run this once? [y/N] ")) {
            self.say_dim("Left as it is.");
            return Flow::Continue;
        }
        if self.engine.skips().allow(number).is_none() {
            return Flow::Continue;
        }
        let ask = skipped.go_ahead();
        let flow = self.canned(&ask, &ask, &label, None, io).await;
        self.engine.skips().end_pass();
        if self.engine.skips().get(number).is_some() {
            self.say_dim(&format!("The model did not make this call, so it is still {number} on the /skipped list."));
        }
        flow
    }

    /// Put what `skipped` says on the conversation's list, and say so: what workers could not do
    /// comes this way ([`Skipped::by_worker`]). Works on the session and on a copy of it.
    pub fn add_skipped(&self, skipped: Vec<Skipped>) {
        if skipped.is_empty() {
            return;
        }
        self.say_skipped(skipped.len());
        for one in skipped {
            self.engine.skips().add(one);
        }
    }

    fn say_skipped(&self, how_many: usize) {
        self.console.err(&format!("  {}", Look::new(self.console.err_style()).decide(&format!("{} \u{b7} /skipped", count(how_many)))));
    }

    /// At the end of a turn: that auto mode skipped something. A one-shot run lists it all, for
    /// nobody can type `/skipped` there.
    pub(super) fn tell_skipped(&self, report: &TurnReport) {
        if report.skipped.is_empty() {
            return;
        }
        if !self.one_shot {
            return self.say_skipped(report.skipped.len());
        }
        let lk = Look::new(self.console.err_style());
        self.console.err(&format!("  {}", lk.decide(&format!("{}:", count(report.skipped.len())))));
        for skipped in &report.skipped {
            self.console.err(&format!("  - {}: {} \u{2014} {}", wanted_by(skipped), skipped.shown().join("\n    "), why(skipped)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::{ColorDepth, Style};
    use kael_approval::domain::auto_skip::{Refusal, Why};
    use kael_approval::domain::permission_request::PermissionRequest;
    use kael_approval::domain::tool_input::{InputValue, ToolInput};

    fn call(command: &str) -> Skipped {
        let input = ToolInput::from_fields(vec![("command".into(), InputValue::Text(command.into()))]);
        Skipped::of(&PermissionRequest { id: "1".into(), tool: "Bash".into(), summary: command.into(), input, blocked_path: None }, &Refusal::new(Why::CannotUndo, "force-pushes"))
    }

    fn plain() -> Look {
        Look::with(Style::off(), ColorDepth::TrueColor, crate::render::look::DARK)
    }

    #[test]
    fn the_words_after_the_command() {
        assert_eq!(SkippedCmd::parse(None, false), Ok(SkippedCmd::List));
        assert_eq!(SkippedCmd::parse(Some("2"), false), Ok(SkippedCmd::Run(2)));
        assert_eq!(SkippedCmd::parse(Some("clear"), false), Ok(SkippedCmd::Clear));
        for (word, more) in [("0", false), ("x", false), ("2", true), ("-1", false)] {
            assert_eq!(SkippedCmd::parse(Some(word), more), Err(USAGE.into()), "{word}");
        }
    }

    #[test]
    fn the_list_shows_a_call_whole_and_offers_only_what_can_run() {
        let long = format!("git push --force origin {}\nrm\u{1b}[2K x", "a".repeat(100));
        let rows = [(1, call(&long)), (4, Skipped::request("linear", "Sign in")), (5, call("npm publish").by_worker("Release"))];
        let text = skipped_sheet(&rows, 80, &plain());
        assert!(!text.contains('\u{1b}') && text.contains("rm\u{241b}[2K x"), "{text}");
        let joined: String = text.lines().map(|l| l.trim_start_matches([' ', '\u{2502}', '\u{2506}'])).collect();
        assert!(joined.contains(&"a".repeat(100)), "wrapped, not cut: {text}");
        assert!(text.contains(" 4 linear") && text.contains(" 5 Bash \u{b7} worker Release") && text.contains("it force-pushes"), "{text}");
        assert!(text.contains("/skipped <number>"), "{text}");
        assert!(!skipped_sheet(&rows[1..], 80, &plain()).contains("<number>"), "nothing here can run");

        let picker = skipped_picker(&rows, 80, &plain());
        let runs: Vec<bool> = picker.choices.iter().map(|c| c.action(crate::render::picker::PickKey::Enter).is_some()).collect();
        assert_eq!(runs, [true, false, false]);
        let huge = skipped_picker(&[(1, call(&"x\n".repeat(50)))], 80, &plain());
        assert!(huge.choices[0].detail.len() == PICKER_ROWS + 2 && huge.choices[0].detail[PICKER_ROWS].contains("asks first"), "{:?}", huge.choices[0].detail);
    }
}
