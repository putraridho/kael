//! The scenarios, in the order the suite runs them.

mod approvals;
mod ask_question;
mod commands;
mod forks;
mod grilling;
mod info_commands;
mod input_output;
mod key_setup;
mod own_chats;
mod panels;
mod party;
mod prelude;
mod project_commands;
mod screen;
mod session_commands;
mod startup;
mod turn_commands;
mod turn_input;
mod workers;

use super::Scenario;

/// Every scenario of the suite.
pub(super) fn all() -> Vec<Scenario> {
    [
        startup::SCENARIOS,
        input_output::SCENARIOS,
        approvals::SCENARIOS,
        commands::SCENARIOS,
        screen::SCENARIOS,
        panels::SCENARIOS,
        turn_input::SCENARIOS,
        turn_commands::SCENARIOS,
        workers::SCENARIOS,
        grilling::SCENARIOS,
        session_commands::SCENARIOS,
        forks::SCENARIOS,
        own_chats::SCENARIOS,
        project_commands::SCENARIOS,
        info_commands::SCENARIOS,
        ask_question::SCENARIOS,
        key_setup::SCENARIOS,
        party::SCENARIOS,
    ]
    .concat()
}
