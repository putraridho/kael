//! The STOP menu: what Esc offers while workers run, instead of stopping at once.
//!
//! A planner's turn and its workers stop apart: the workers run in the delegate daemon and
//! outlive the turn, unless the daemon is off. Stopping one worker is `s` in `/agents`.

use kael_shared::domain::kbd::{cap, text};
use crate::render::look::{dashed, list_row, menu_top, Look};
use crate::render::width::pad_to_width;
use crate::render::{display_width, truncate_to_width, Style};

/// One thing the menu offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    /// Stop the running turn; the workers go on.
    Turn,
    /// Stop every worker, and the turn when one runs.
    Everything,
    KeepGoing,
}

/// What can be stopped, in order, the choice that loses least first: `busy` while a turn runs,
/// `apart` when workers outlive the turn that started them.
pub fn choices(busy: bool, apart: bool) -> &'static [Choice] {
    match (busy, apart) {
        (true, true) => &[Choice::Turn, Choice::Everything, Choice::KeepGoing],
        _ => &[Choice::Everything, Choice::KeepGoing],
    }
}

/// The keys the menu answers.
pub fn keys(busy: bool) -> [(&'static str, &'static str); 3] {
    [(cap::UP_DOWN, "choose"), (cap::ENTER, "pick"), (cap::ESC, if busy { text!(cap::ESC, " again stops the turn") } else { "close" })]
}

/// The menu's rows: `━━ STOP ─── opus working · 2 workers running` (only the workers when no
/// turn runs), the choices with the selected one marked (in alert when it loses work), then
/// what stops. `planner` is who works on the running turn.
pub fn stop_menu_text(selected: usize, planner: Option<&str>, apart: bool, running: usize, width: usize, style: Style) -> String {
    let lk = Look::new(style);
    let width = width.clamp(20, 72);
    let noun = if running == 1 { "worker" } else { "workers" };
    let who = planner.map_or(String::new(), |planner| format!("{planner} working · "));
    let mut rows = vec![menu_top("stop", &format!("{who}{running} {noun} running"), width, &lk), String::new()];
    let lose = if running == 1 { "loses" } else { "lose" };
    let words = |choice: Choice| match choice {
        Choice::Turn => ("stop this turn", format!("the {noun} keep{} going", if running == 1 { "s" } else { "" })),
        Choice::Everything if planner.is_some() => ("stop everything", format!("{running} {noun} {lose} unfinished work")),
        Choice::Everything => ("stop the workers", format!("{running} {noun} {lose} unfinished work")),
        Choice::KeepGoing => ("keep going", "close this".into()),
    };
    let offered = choices(planner.is_some(), apart);
    let what_w = offered.iter().map(|c| display_width(words(*c).0)).max().unwrap_or(0) + 4;
    for (i, choice) in offered.iter().enumerate() {
        let (what, means) = words(*choice);
        let row = list_row(i == selected, &format!("{}{means}", pad_to_width(what, what_w)), width, &lk);
        rows.push(if i == selected && *choice == Choice::Everything { lk.alert(&crate::render::strip_ansi(&row)) } else { row });
    }
    rows.push(String::new());
    rows.push(dashed(width, &lk));
    for line in ["Nothing a worker did lands until its work is collected.", "To stop one worker, press s on it in /agents."] {
        rows.push(truncate_to_width(&lk.secondary(line), width));
    }
    rows.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render::strip_ansi;

    #[test]
    fn the_stop_menu_offers_the_turn_and_the_workers_apart() {
        let text = stop_menu_text(0, Some("opus"), true, 2, 60, Style::off());
        let rows: Vec<&str> = text.lines().collect();
        assert!(rows[0].starts_with("━━ STOP ─") && rows[0].ends_with("opus working · 2 workers running"), "{text}");
        assert_eq!(rows[2], "▸ stop this turn     the workers keep going");
        assert_eq!(rows[3], "  stop everything    2 workers lose unfinished work");
        assert_eq!(rows[4], "  keep going         close this");
        assert!(stop_menu_text(2, Some("opus"), true, 1, 60, Style::off()).contains("▸ keep going"));
        let on = stop_menu_text(1, Some("opus"), true, 2, 60, Style::on());
        assert_eq!(strip_ansi(&on), stop_menu_text(1, Some("opus"), true, 2, 60, Style::off()));
        assert!(on.lines().nth(3).unwrap().contains("\x1b["), "the choice that loses work is in alert");
    }

    #[test]
    fn workers_that_stop_with_their_turn_are_offered_together() {
        let text = stop_menu_text(0, Some("opus"), false, 1, 60, Style::off());
        assert!(text.contains("▸ stop everything    1 worker loses unfinished work") && !text.contains("this turn"), "{text}");
    }

    #[test]
    fn without_a_turn_only_the_workers_are_offered() {
        let text = stop_menu_text(0, None, true, 2, 60, Style::off());
        assert!(text.lines().next().unwrap().ends_with("─ 2 workers running"), "{text}");
        assert!(text.contains("▸ stop the workers    2 workers lose unfinished work") && !text.contains("stop everything"), "{text}");
    }
}
