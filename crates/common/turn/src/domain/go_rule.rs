//! What keeps a turn from OpenCode's Go plan. It never gets security work. Once a conversation had
//! some, Kael does not pick it there again by itself either, since the next model is told what was
//! said and done; a person who pins it still gets it.

use kael_judgment::domain::local_judge::is_security_work;
use kael_judgment::domain::security::{security_level, security_reason, security_word, Security};
use kael_judgment::domain::want::SECURITY_REASONS;
use kael_session::domain::session::Sessions;
use kael_session::domain::turn_record::TurnRecord;
use kael_session::domain::work_plan::WorkPlan;

/// Why Go takes no part in a turn, in words for the person.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeptFromGo {
    /// The turn itself is security work.
    Work(String),
    /// The conversation had security work before.
    Before(String),
}

impl KeptFromGo {
    /// As a sentence of its own.
    pub fn sentence(&self) -> String {
        match self {
            Self::Work(why) => format!("opencode-go never gets security work: {why}."),
            Self::Before(how) => format!("Kael leaves opencode-go out because this conversation had security work: {how}. `/model opencode-go` uses it anyway."),
        }
    }

    /// As a reason in brackets.
    pub fn clause(&self) -> String {
        match self {
            Self::Work(why) => format!("{why}, which opencode-go never gets"),
            Self::Before(how) => format!("this conversation had security work: {how}"),
        }
    }
}

/// How routing begins the route line of a turn that was security work, and how one without a
/// judged task does: the model, a dash and the reason.
const JUDGED: &str = "task: security";
const UNJUDGED: &str = " \u{2014} ";

/// How a logged turn shows that it was security work: a strong word in what the person wrote, also
/// while it ran, or its route.
fn turn_shows(turn: &TurnRecord) -> Option<String> {
    if security_level(&turn.prompt) == Security::Strong {
        return security_word(&turn.prompt).map(|word| format!("\"{word}\" in an earlier message"));
    }
    let route = &turn.shown.route;
    let judged = route.starts_with(JUDGED) || route.split_once(UNJUDGED).is_some_and(|(_, why)| SECURITY_REASONS.iter().any(|r| why.contains(r)));
    judged.then(|| "an earlier message was judged so".to_string())
}

/// How the last `turns` of the conversation show that it had security work; all of them with what
/// a compacted one had before.
pub fn earlier(sessions: &Sessions, turns: usize) -> Option<String> {
    let log = sessions.log();
    let from = log.len().saturating_sub(turns);
    let carried = sessions.security_before().filter(|_| from == 0).map(String::from);
    carried.or_else(|| log[from..].iter().find_map(turn_shows))
}

/// Why the open steps of the plan, which go with every message, are security work.
pub fn plan_shows(plan: &WorkPlan) -> Option<String> {
    let open = plan.steps.iter().filter(|s| !s.state.settled());
    let text = open.flat_map(|step| [plan.title.as_str(), &step.text]).find(|text| is_security_work(text))?;
    Some(security_reason(text, "the plan"))
}
