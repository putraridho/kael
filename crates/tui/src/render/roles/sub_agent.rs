//! A step of a CLI's own native multi-agent feature (Codex's `spawn_agent`/`wait`/`close_agent`
//! tools), as its own row: `» Jason spawned · you are a READ-ONLY UI/UX auditor…`, later rows
//! for the same agent `» Jason running` then `» Jason done · <its own final reply>`. Not jev's
//! `⇉` delegate mark: these agents are the CLI's own, not jev's tracked, worktree-based workers
//! (see [`kael_backend::SubAgentStep`]'s own doc comment), so they get their own glyph and no
//! file list, merge or review state.

use kael_backend::{SubAgentKind, SubAgentStep};

use super::tool::step_line;
use crate::render::look::Look;
use crate::render::text::one_line;
use crate::render::width::clamp_width;

/// A thread id's own short tag (`01a281df-ac87-…` → `ac87`), for an agent whose nickname is
/// not back yet: short and stable (the same four characters every row), never the whole id.
pub(crate) fn short_agent_id(id: &str) -> &str {
    id.split('-').nth(1).filter(|s| !s.is_empty()).unwrap_or(id)
}

/// The agent's name as a row names it: its nickname once resolved, else its short id.
fn who(step: &SubAgentStep) -> String {
    step.nickname.clone().unwrap_or_else(|| short_agent_id(&step.agent_id).to_string())
}

/// What a step says happened, after the agent's name: the brief on a spawn, nothing more on a
/// plain "still running" row, its own final reply once it is done or stopped.
fn said(step: &SubAgentStep) -> Option<String> {
    match &step.kind {
        SubAgentKind::Spawned => step.prompt.as_deref().map(one_line),
        SubAgentKind::Running => None,
        SubAgentKind::Done { message } => Some(one_line(message)),
        SubAgentKind::Stopped { message } => message.as_deref().map(one_line),
    }
}

/// The word a step's state reads as, painted the way a worker's state is elsewhere (done in
/// added, stopped in alert, otherwise secondary): never colour alone, the word always says it.
fn state_word(kind: &SubAgentKind, lk: &Look) -> String {
    match kind {
        SubAgentKind::Spawned => lk.secondary("spawned"),
        SubAgentKind::Running => lk.secondary("running"),
        SubAgentKind::Done { .. } => lk.added("done"),
        SubAgentKind::Stopped { .. } => lk.alert("stopped"),
    }
}

/// What the working row says this agent is doing, in words alone (no colour, for
/// [`crate::app::screen_state::Working::activity`]'s plain text).
pub fn activity_word(kind: &SubAgentKind) -> &'static str {
    match kind {
        SubAgentKind::Spawned => "spawned",
        SubAgentKind::Running => "running",
        SubAgentKind::Done { .. } => "done",
        SubAgentKind::Stopped { .. } => "stopped",
    }
}

/// One step of a CLI's native sub-agent as a row: `       » Jason spawned · you are a…`, a
/// faint `»` (never jev's own `⇉`), the agent's name in ink, its state word, then what it said
/// in secondary (alert when it stopped).
pub fn sub_agent_row(step: &SubAgentStep, style: crate::render::style::Style, width: usize) -> String {
    sub_agent_row_in(step, &Look::new(style), width)
}

pub(crate) fn sub_agent_row_in(step: &SubAgentStep, lk: &Look, width: usize) -> String {
    let mut body = format!("{} {}", lk.ink(&who(step)), state_word(&step.kind, lk));
    if let Some(text) = said(step) {
        let painted = if matches!(step.kind, SubAgentKind::Stopped { .. }) { lk.alert(&text) } else { lk.secondary(&text) };
        body.push_str(&format!(" {} {painted}", lk.faint("·")));
    }
    step_line(&lk.faint("»"), &body, clamp_width(width))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::style::Style;

    fn step(agent_id: &str, nickname: Option<&str>, kind: SubAgentKind) -> SubAgentStep {
        SubAgentStep { agent_id: agent_id.into(), nickname: nickname.map(String::from), model: None, prompt: None, kind }
    }

    #[test]
    fn a_spawn_names_the_agent_by_its_short_id_until_a_nickname_is_known_and_shows_its_brief() {
        let mut s = step("01a281df-ac87-7443-8140-fd5d28a9a8af", None, SubAgentKind::Spawned);
        s.prompt = Some("  you are a   READ-ONLY auditor  ".into());
        assert_eq!(sub_agent_row(&s, Style::off(), 80), "       » ac87 spawned · you are a READ-ONLY auditor");
        s.nickname = Some("Jason".into());
        assert_eq!(sub_agent_row(&s, Style::off(), 80), "       » Jason spawned · you are a READ-ONLY auditor");
    }

    #[test]
    fn running_names_the_agent_and_says_nothing_else() {
        let s = step("sub1", Some("Jason"), SubAgentKind::Running);
        assert_eq!(sub_agent_row(&s, Style::off(), 80), "       » Jason running");
    }

    #[test]
    fn done_shows_the_agents_own_final_reply_not_a_summary() {
        let s = step("sub1", Some("Jason"), SubAgentKind::Done { message: "Audit complete. 29 findings.".into() });
        assert_eq!(sub_agent_row(&s, Style::off(), 80), "       » Jason done · Audit complete. 29 findings.");
    }

    #[test]
    fn stopped_without_a_message_still_says_it_stopped() {
        let s = step("sub1", Some("Jason"), SubAgentKind::Stopped { message: None });
        assert_eq!(sub_agent_row(&s, Style::off(), 80), "       » Jason stopped");
        let with = step("sub1", Some("Jason"), SubAgentKind::Stopped { message: Some("lost".into()) });
        assert_eq!(sub_agent_row(&with, Style::off(), 80), "       » Jason stopped · lost");
    }

    #[test]
    fn a_long_row_is_cut_to_width_like_any_other_step() {
        let s = step("sub1", Some("Jason"), SubAgentKind::Done { message: "x".repeat(300) });
        assert!(crate::render::display_width(&sub_agent_row(&s, Style::off(), 40)) <= 40);
    }
}
