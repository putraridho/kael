//! `/plan`: the plan beside the chat from the box. Steps are named by their place in the list.

use kael_session::domain::plan_text::with_notes;
use kael_session::domain::work_plan::{PersonChange, StepState, WorkPlan};

/// What `/plan` was asked to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlanCmd {
    Show,
    Build,
    Auto,
    Stop,
    Clear,
    Add(String),
    Edit(usize, String),
    Remove(usize),
    Set(usize, StepState),
}

pub const USAGE: &str = "usage: /plan [build | auto | stop | add <step> | edit <n> <step> | remove <n> | done <n> | skip <n> | todo <n> | clear]";

/// The text after `/plan`.
pub fn parse_args(rest: &str) -> Result<PlanCmd, String> {
    let rest = rest.trim();
    let (head, arg) = rest.split_once(char::is_whitespace).map_or((rest, ""), |(h, a)| (h, a.trim()));
    let place = |word: &str| word.trim_end_matches('.').parse::<usize>().ok().filter(|n| *n > 0).ok_or(USAGE.to_string());
    match (head.to_ascii_lowercase().as_str(), arg) {
        ("", _) | ("show" | "list", "") => Ok(PlanCmd::Show),
        ("build" | "start" | "go", "") => Ok(PlanCmd::Build),
        ("auto" | "fly", "") => Ok(PlanCmd::Auto),
        ("stop", "") => Ok(PlanCmd::Stop),
        ("clear", "") => Ok(PlanCmd::Clear),
        ("add", text) if !text.is_empty() => Ok(PlanCmd::Add(text.to_string())),
        ("edit", arg) => {
            let (n, text) = arg.split_once(char::is_whitespace).ok_or(USAGE)?;
            Ok(PlanCmd::Edit(place(n)?, text.trim().to_string()))
        }
        ("remove" | "rm" | "delete", n) => place(n).map(PlanCmd::Remove),
        ("done", n) => Ok(PlanCmd::Set(place(n)?, StepState::Done)),
        ("skip", n) => Ok(PlanCmd::Set(place(n)?, StepState::Skipped)),
        ("todo", n) => Ok(PlanCmd::Set(place(n)?, StepState::Todo)),
        _ => Err(USAGE.to_string()),
    }
}

/// The change `cmd` makes to `plan`; `Err` when it names a step that is not there, `Ok(None)`
/// when it changes nothing.
pub fn change(cmd: &PlanCmd, plan: &WorkPlan) -> Result<Option<PersonChange>, String> {
    let at = |n: usize| plan.steps.get(n - 1).map(|s| s.id).ok_or(format!("the plan has no step {n}"));
    Ok(Some(match cmd {
        PlanCmd::Show | PlanCmd::Build | PlanCmd::Auto | PlanCmd::Stop => return Ok(None),
        PlanCmd::Clear => PersonChange::Clear,
        PlanCmd::Add(text) => PersonChange::Add { after: None, text: text.clone() },
        PlanCmd::Edit(n, text) => PersonChange::Edit { id: at(*n)?, text: text.clone() },
        PlanCmd::Remove(n) => PersonChange::Remove(at(*n)?),
        PlanCmd::Set(n, state) => PersonChange::Set { id: at(*n)?, state: *state },
    }))
}

/// The plan as plain lines, where no screen keeps it in view.
pub fn text(plan: &WorkPlan) -> String {
    let title = if plan.title.is_empty() { "Plan" } else { &plan.title };
    let mut out = format!("{title} · {}", plan.tally());
    for (n, step) in plan.steps.iter().enumerate() {
        out.push_str(&format!("\n  {} {}  {}", glyph(step.state), n + 1, with_notes(step)));
    }
    out
}

/// A state's mark; its shape tells it, not only its colour.
pub fn glyph(state: StepState) -> &'static str {
    match state {
        StepState::Todo => "○",
        StepState::Doing => "●",
        StepState::Done => "✓",
        StepState::Failed => "✗",
        StepState::Skipped => "–",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_command_line_is_parsed() {
        assert_eq!(parse_args(""), Ok(PlanCmd::Show));
        assert_eq!(parse_args("build"), Ok(PlanCmd::Build));
        assert_eq!(parse_args("auto"), Ok(PlanCmd::Auto));
        assert_eq!(parse_args("fly"), Ok(PlanCmd::Auto));
        assert_eq!(parse_args("stop"), Ok(PlanCmd::Stop));
        assert_eq!(parse_args("add  write the docs "), Ok(PlanCmd::Add("write the docs".into())));
        assert_eq!(parse_args("edit 2. test on Linux"), Ok(PlanCmd::Edit(2, "test on Linux".into())));
        assert_eq!(parse_args("rm 3"), Ok(PlanCmd::Remove(3)));
        assert_eq!(parse_args("skip 1"), Ok(PlanCmd::Set(1, StepState::Skipped)));
        for bad in ["add", "edit 2", "edit x y", "remove", "remove 0", "done all", "nope", "clear all", "auto now", "stop now"] {
            assert_eq!(parse_args(bad), Err(USAGE.to_string()), "{bad}");
        }
    }

    #[test]
    fn steps_are_named_by_their_place() {
        let mut plan = WorkPlan::default();
        for text in ["one", "two", "three"] {
            plan.change_by_person(&PersonChange::Add { after: None, text: text.into() }).unwrap();
        }
        plan.change_by_person(&PersonChange::Remove(1)).unwrap();
        assert_eq!(change(&PlanCmd::Remove(1), &plan), Ok(Some(PersonChange::Remove(2))));
        assert_eq!(change(&PlanCmd::Remove(3), &plan), Err("the plan has no step 3".into()));
        assert_eq!(text(&plan), "Plan · 0 of 2 done\n  ○ 1  two\n  ○ 2  three");
    }
}
