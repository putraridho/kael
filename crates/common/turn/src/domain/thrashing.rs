//! Repeated failed edits or project checks justify one stronger attempt. Search failures,
//! unknown tools, and overlapping calls have no reliable attribution and never trigger it.

use kael_changes::domain::turn_activity::TurnActivity;
use super::turn_check::is_project_check;

#[derive(Clone, Copy)]
enum Work { Edit, Check }

#[derive(Default)]
pub struct Thrashing {
    pending: Option<Work>,
    in_flight: u32,
    edits: u8,
    checks: u8,
}

impl Thrashing {
    pub fn call(&mut self, line: &str) {
        self.in_flight = self.in_flight.saturating_add(1);
        self.pending = if self.in_flight != 1 { None }
            else if is_project_check(line) { Some(Work::Check) }
            else if !TurnActivity::from_tools(&[line.to_string()]).written.is_empty() { Some(Work::Edit) }
            else { None };
    }

    /// Three failed, unambiguously attributed edits or checks, with no intervening success
    /// of that kind. A successful edit does not erase a series of failing checks.
    pub fn result(&mut self, ok: bool) -> bool {
        self.in_flight = self.in_flight.saturating_sub(1);
        let Some(work) = self.pending.take().filter(|_| self.in_flight == 0) else { return false };
        let failures = match work { Work::Edit => &mut self.edits, Work::Check => &mut self.checks };
        *failures = if ok { 0 } else { failures.saturating_add(1) };
        *failures >= 3
    }

    /// The result that came is of a call that auto mode skipped, which says nothing about the model.
    pub fn not_run(&mut self) {
        self.in_flight = self.in_flight.saturating_sub(1);
        self.pending = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checks_and_edits_trigger_but_searches_and_parallel_results_do_not() {
        for tool in ["Edit src/a.rs", "Bash cargo test"] {
            let mut d = Thrashing::default();
            for expected in [false, false, true] {
                d.call(tool);
                assert_eq!(d.result(false), expected);
            }
            d.call(tool);
            assert!(!d.result(true));
            d.call(tool);
            assert!(!d.result(false));
        }
        let mut d = Thrashing::default();
        for _ in 0..5 {
            d.call("Edit .git/hooks/pre-commit");
            d.not_run();
        }
        d.call("Edit src/a.rs");
        assert!(!d.result(false), "a skipped edit is no failed one");
        let mut d = Thrashing::default();
        for _ in 0..5 {
            d.call("Grep absent");
            assert!(!d.result(false));
            d.call("Edit src/a.rs");
            d.call("Read src/a.rs");
            assert!(!d.result(false));
            assert!(!d.result(false));
        }
    }
}
