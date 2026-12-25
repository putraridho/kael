//! What an agent is told of the plan beside the chat, in front of the person's message.

use kael_session::domain::plan_text::{as_block, for_agent};
use kael_session::domain::work_plan::WorkPlan;

/// The message a front end sends when the person starts the build of the plan.
pub const BUILD: &str = "Build the plan.";

/// How the agent changes the plan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hand {
    /// With Kael's `plan` tool.
    Tool,
    /// Its CLI takes no tool of Kael's: it writes the plan at the end of its answer.
    Block,
}

const PLANNING: &str = "[plan mode] The user wants a plan, and nothing changed yet. Put its steps in the list they see beside the chat: one short line each, in the order of the work, each something that can be checked when it is done. \
In your answer say only what the steps do not: what you found, what you chose and why, risks, open questions. The user edits the list and starts the build from it, so do not ask whether to begin.";

const PLANNING_WITH_TOOL: &str = " Use the plan tool for the steps; you need no plan file and no ExitPlanMode.";

const HOW_BLOCK: &str = "You have no tool for that list. To make or change it, end your answer with all of it as a block, which Kael takes out of the answer and shows:\n```plan\n- [ ] first step\n- [ ] second step\n```\n\
The marks: [ ] to do, [~] being done, [x] done and checked, [!] failed and [-] skipped, these two with \" | why\" after the text. Keep the id a step has (s4) in front of its text; a new step gets none.";

/// What goes in front of a message, or nothing: the plan as it is with what the person changed
/// by hand (`untold`) while it is open, and what Plan mode asks for.
pub fn note(plan: &WorkPlan, untold: &[String], planning: bool, hand: Hand) -> Option<String> {
    let mut parts: Vec<String> = Vec::new();
    if !plan.is_empty() {
        parts.push(open(plan, hand));
    }
    if !untold.is_empty() {
        parts.push(format!("Since you last saw it, the user, by hand: {}. That stands.", untold.join("; ")));
    }
    if planning {
        let tool = if hand == Hand::Tool { PLANNING_WITH_TOOL } else { "" };
        parts.push(format!("{PLANNING}{tool}"));
    }
    if hand == Hand::Block && !parts.is_empty() {
        parts.push(HOW_BLOCK.to_string());
    }
    (!parts.is_empty()).then(|| parts.join("\n\n"))
}

fn open(plan: &WorkPlan, hand: Hand) -> String {
    let now = match hand {
        Hand::Tool => for_agent(plan),
        Hand::Block => as_block(plan),
    };
    format!(
        "[plan] The list of steps the user sees beside the chat, as it is now:\n{now}\n\
If this message changes the work, change the list first: add, edit or remove the steps it touches and leave the rest. \
A step is doing while you work on it, done only once its work is there and checked, and failed, with the reason, when it did not work. Do not write the steps in your answer."
    )
}

/// How the build of a plan opens as routing judges it.
pub const CARRY_OUT: &str = "Carry out this plan: ";

/// `prompt` as routing judges it: the build of a plan is as hard as its steps say.
pub fn for_judging(prompt: &str, plan: &WorkPlan) -> String {
    if prompt.trim() != BUILD || plan.is_empty() {
        return prompt.to_string();
    }
    let steps = plan.steps.iter().filter(|s| !s.state.settled()).map(|s| format!("\n- {}", s.text));
    format!("{CARRY_OUT}{}{}", plan.title, steps.collect::<String>())
}

#[cfg(test)]
mod tests {
    use super::*;
    use kael_session::domain::work_plan::{PersonChange, StepState};

    fn plan() -> WorkPlan {
        let mut plan = WorkPlan::default();
        plan.entitle("Rename it");
        for text in ["find it", "rename it"] {
            plan.change_by_person(&PersonChange::Add { after: None, text: text.into() }).unwrap();
        }
        plan
    }

    #[test]
    fn nothing_is_said_when_there_is_no_plan_and_none_is_asked_for() {
        assert_eq!(note(&WorkPlan::default(), &[], false, Hand::Tool), None);
        assert_eq!(note(&WorkPlan::default(), &[], false, Hand::Block), None);
    }

    #[test]
    fn an_open_plan_is_told_with_what_the_person_changed() {
        let mut plan = plan();
        let untold = plan.tell_again();
        let text = note(&plan, &untold, false, Hand::Tool).unwrap();
        assert!(text.contains("1. s1 [todo, the user's words] find it") && text.contains("added step s1: find it; added step s2: rename it"), "{text}");
        assert!(!text.contains("[plan mode]") && !text.contains("```"), "{text}");
    }

    #[test]
    fn an_agent_without_the_tool_is_told_how_to_write_the_plan() {
        let text = note(&plan(), &[], true, Hand::Block).unwrap();
        assert!(text.contains("- [ ] s1 find it") && text.contains("You have no tool") && text.contains("[plan mode]"), "{text}");
        assert!(!text.contains("Use the plan tool"), "{text}");
    }

    #[test]
    fn a_build_is_judged_by_the_steps_that_are_left() {
        let mut plan = plan();
        plan.change_by_person(&PersonChange::Set { id: 1, state: StepState::Done }).unwrap();
        assert_eq!(for_judging(BUILD, &plan), "Carry out this plan: Rename it\n- rename it");
        assert_eq!(for_judging("why?", &plan), "why?");
        assert_eq!(for_judging(BUILD, &WorkPlan::default()), BUILD);
    }
}
