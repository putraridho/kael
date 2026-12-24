//! The presentation layer of `kael`: every string the terminal UI prints is built
//! here, as a pure function from plain facts to a `String`, so the binary only decides
//! WHERE to print and each wording, colour and width rule is a unit test.
//!
//! Conventions, the same for every formatter:
//! - Input structs hold plain strings and numbers, never engine types, so the engine
//!   can change without touching the look.
//! - A [`Style`] that is disabled produces zero escape bytes. Colour is an addition to
//!   a line that already reads fine without it.
//! - Results have no trailing newline (except [`answer_text`], which keeps the line
//!   structure of the text it was given).
//! - Formatters that take a `width` clamp it to at least [`MIN_WIDTH`] columns (a width
//!   of 0 usually means "unknown"); the raw helpers ([`truncate_to_width`],
//!   [`wrap_to_width`], [`status_line`]) honour the width exactly.
//! - Widths are terminal columns, from the `unicode-width` crate: wide characters count
//!   2, combining marks 0, and ANSI escape sequences 0.
//!
//! The module is split by concern (`ansi`, `width`, `wrap`, `text`, `style` for the
//! plumbing; `route`, `failure`, `summary`, `changes`, `provider_view`, `screens`,
//! `markdown`, `status`, `complete` for what is shown; `commands` for the slash-command
//! table), and this file re-exports the whole public API, so callers only ever name
//! `uifmt::item`.



pub mod agents_list;
pub mod ansi;
pub mod autopsy;
pub mod boot;
pub mod changes;
pub mod collapse;
pub mod completion;
pub mod diffview;
pub mod extension_view;
pub mod failure;
pub mod gauge;
pub mod highlight;
pub mod color;
pub mod look;
#[cfg(test)]
pub(crate) mod look_tests;
pub mod markdown;
pub mod notice;
pub mod motion;
pub mod permissions;
pub mod picker;
pub mod provider_view;
pub mod provider_health;
pub mod provider_picker;
pub mod race;
pub mod roles;
pub mod route;
pub mod screens;
pub mod session;
pub mod sheet;
pub mod status;
pub mod style;
pub mod summary;
#[cfg(any(test, feature = "testing"))]
pub mod test_facts;
#[cfg(test)]
mod perf_tests;
pub mod text;
pub mod width;
pub mod workflows;
pub mod wrap;

pub use ansi::{clear_line, hide_cursor, restore_cursor, save_cursor, show_cursor, strip_ansi, up_row};
pub use changes::{changes_block, diff_colorize, relativize_paths, FileChange, MAX_CHANGE_ROWS};
pub use crate::command_table::{command_names, command_usage, Cmd, Group, COMMANDS, KEYS};
pub use completion::{complete, completion_start, hint, Candidate, CompleteCtx, SkillChoice};
pub use diffview::word_diff::{word_diff, Piece};
pub use diffview::{render_diff, render_hunk, DiffOpts, Fold, Layout, FOLD_AFTER, SPLIT_MIN_WIDTH};
pub use failure::{error_block, failover_block, failover_note, next_steps_for, no_route_message, no_route_message_for, problem_block};
pub use color::{ColorDepth, Rgb};
pub use notice::{notice, Notice};
pub use markdown::{answer_text, AnswerLayout};
pub use permissions::{allowed_by_setting, answered_elsewhere, questions_answered_elsewhere, auto_allowed, denied_without_asking, remembered_allowed, permission_answered, permission_prompt, permissions_text, Prompt, Question};
pub use provider_view::{provider_glyphs, providers_table, AvailRow, ProviderStatus};
pub use roles::edit::{edit_preview, edit_preview_at, EDIT_PREVIEW_LINES};
pub use roles::group::{tool_group_live_row, tool_group_row, ToolGroup, ToolKind};
pub use roles::shell::{folded_kind, shell_row, shell_row_unfinished, took_label};
pub use roles::prose::{answer_block, answer_panel, answer_row, narration, thinking_block, THOUGHT_LINE_ROWS};
pub use roles::result::{tool_failed, tool_failure_rows, tool_output_fold, tool_result_row, FOLD_KEEP};
pub use roles::sent::{route_row, sent_block};
pub use roles::sub_agent::sub_agent_row;
pub use roles::tool::{display_tool, tool_name, tool_row};
pub use route::{brief_reason, route_line, short_reason, worth_announcing};
pub use kael_turn::domain::route_facts::RouteFacts;
pub use screens::{doctor_report, doctor_summary, help_text, status_text, DoctorItem, ReadyProvider, Severity, StatusFacts};
pub use session::{config_text, context_text, cost_text, mcp_text, terminal_setup_text, why_text, ConfigRow, ContextFacts, CostRow, TerminalSetupFacts, COMPACT_SUGGEST_AT};
pub use status::{input_row, status_line};
pub use style::{background_from_env, light_background, set_light_background, stderr_is_tty, stdout_is_tty, Style};
pub use summary::{turn_closing, turn_summary, SummaryFacts};
pub use text::{clock_12h, grouped, human_count, human_duration, local_clock};
pub use width::{char_width, clean, clean_keep_tabs, display_width, fold_to_width, printable, set_no_colour_anywhere, terminal_width, truncate_to_width, width_from_env, wrap_styled, DEFAULT_WIDTH, MIN_WIDTH};
pub use wrap::wrap_to_width;
pub use workflows::{workflows_text, DelegationRow, OpenWorkerRow, WorkflowFacts};
pub use agents_list::{agents_list_text, AgentRow};

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::time::Duration;

    use kael_backend::ErrorKind;

    use super::*;
    use crate::render::test_facts::*;

    #[test]
    fn a_disabled_style_never_emits_escapes() {
        let all_rows = rows();
        let kinds = all_kinds();
        for kind in &kinds {
            no_esc(&failover_note("claude", "opus", kind, Some(("codex", "g")), true, OFF));
            no_esc(&error_block(kind, "message", &next_steps_for(kind, "claude"), OFF));
        }
        no_esc(&route_line(&RouteFacts { provider: "codex".into(), model: "m".into(), reason: "task: a (0.2) → b; first turn".into(), ..Default::default() }, OFF));
        no_esc(&no_route_message("security", &[], &all_rows, OFF));
        no_esc(&turn_summary(&facts(), OFF));
        no_esc(&changes_block(&[fc('M', "a", 1, 1)], OFF, 40));
        no_esc(&diff_colorize("+a\n-b\n@@ x\n", OFF));
        no_esc(&tool_row("Edit a", Path::new("/p"), OFF, 40));
        for kind in [Notice::Done, Notice::Failed, Notice::NeedsYou] {
            no_esc(&notice(kind, "text", OFF));
        }
        let lines = ["ls".to_string(), "- old".to_string(), "+ new".to_string()];
        for tool in ["Bash", "Edit"] {
            let p = permission_prompt(&Question { tool, notes: &["x=1".to_string()], lines: &lines, always: Some("Bash(ls:*)"), note: Some("n"), style: OFF, width: 40 });
            no_esc(&p.text);
            no_esc(&p.tail);
        }
        no_esc(&help_text(OFF, 100));
        no_esc(&status_text(&StatusFacts::default(), OFF, 80));
        no_esc(&providers_table(&all_rows, OFF, 80));
        no_esc(&doctor_report(&[item(Severity::Fail, "t", "d", &["c"])], OFF, 80));
        no_esc(&doctor_summary(&[item(Severity::Fail, "t", "d", &["c"])], OFF));
        no_esc(&status_line("m", Duration::from_secs(1), Some("a"), 40, OFF));
    }

    #[test]
    fn styling_only_adds_escapes_never_words() {
        let all_rows = rows();
        let pairs: Vec<(String, String)> = vec![
            (
                no_route_message("security", &[], &all_rows, ON),
                no_route_message("security", &[], &all_rows, OFF),
            ),
            (
                error_block(&ErrorKind::Auth, "bad\nthing", &["Do `x`".to_string()], ON),
                error_block(&ErrorKind::Auth, "bad\nthing", &["Do `x`".to_string()], OFF),
            ),
            (changes_block(&[fc('M', "a", 1, 1)], ON, 40), changes_block(&[fc('M', "a", 1, 1)], OFF, 40)),
            (tool_row("Edit a", Path::new("/p"), ON, 40), tool_row("Edit a", Path::new("/p"), OFF, 40)),
            (help_text(ON, 100), help_text(OFF, 100)),
            (doctor_summary(&[item(Severity::Warn, "t", "", &[])], ON), doctor_summary(&[item(Severity::Warn, "t", "", &[])], OFF)),
            (status_line("m", Duration::from_millis(180), Some("a"), 40, ON), status_line("m", Duration::from_millis(180), Some("a"), 40, OFF)),
        ];
        for (styled, plain) in pairs {
            assert_eq!(strip_ansi(&styled), plain);
        }
    }
}
