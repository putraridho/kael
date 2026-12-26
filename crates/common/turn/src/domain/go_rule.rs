//! What keeps a turn from OpenCode's Go plan. It gets no message that is security work, as far as
//! the person's words and Jev tell. Once a conversation had such work, Kael does not pick Go there
//! by itself either; a person who pins it still gets it. Nobody reads the answers for this.

use kael_judgment::domain::local_judge::is_security_work;
use kael_judgment::domain::security::security_reason;
use kael_session::domain::work_plan::WorkPlan;

/// Why Go takes no part in a turn, in words for the person.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeptFromGo {
    /// The message itself is security work.
    Work(String),
    /// The conversation had security work before.
    Before(String),
}

/// What helps when it is not security work after all.
pub const ANOTHER_WAY: &str = "; if it is none, say it another way";

impl KeptFromGo {
    /// As a sentence of its own.
    pub fn sentence(&self) -> String {
        match self {
            Self::Work(why) => format!("opencode-go never gets security work: {why}{ANOTHER_WAY}."),
            Self::Before(how) => format!("Kael leaves opencode-go out because this conversation had security work ({how}). `/model opencode-go` uses it anyway."),
        }
    }

    /// As a reason in brackets.
    pub fn clause(&self) -> String {
        match self {
            Self::Work(why) => format!("{why}, which opencode-go never gets"),
            Self::Before(how) => format!("this conversation had security work ({how})"),
        }
    }
}

/// Why the steps of the plan, open or done, are security work: they go with every message.
pub fn plan_shows(plan: &WorkPlan) -> Option<String> {
    let text = plan.steps.iter().flat_map(|step| [plan.title.as_str(), &step.text]).find(|text| is_security_work(text))?;
    Some(security_reason(text, "the plan", true))
}
