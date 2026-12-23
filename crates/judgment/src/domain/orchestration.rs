use super::thresholds::{GRILL_RISK_P, SEQUENTIAL_VETO_P, SWARM_P};

/// Jev's judgment of whether a request should be orchestrated: the two raw answers and the
/// veto they imply. The veto is a decision of its own, not a lowered score: a cutoff set
/// at or under any cap would let a sequence through, so the gate ([`kael_orchestration::domain::orchestration_gate::orch_gate`])
/// refuses a vetoed request whatever the cutoff is.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Orchestration {
    /// Jev's `multi_part` answer: what the cutoff is compared with.
    pub multi_part_p: f64,
    /// Jev's `sequential` answer; `None` when it was not asked (orchestration is off) or
    /// could not be read, which leaves no veto information: only `multi_part` decides.
    pub sequential_p: Option<f64>,
    /// The request is a sequence of dependent steps (`sequential_p` at [`SEQUENTIAL_VETO_P`]
    /// or more): parallel workers gain nothing, so it is never orchestrated.
    pub vetoed: bool,
    /// Jev's `swarm` answer: many small independent pieces. `None` when it was not asked or
    /// could not be read, which never makes a swarm.
    pub swarm_p: Option<f64>,
    /// Jev's `risky` answer: a mistake would be costly. `None` when it was not asked or could
    /// not be read, which never asks about grilling.
    pub risky_p: Option<f64>,
}

impl Orchestration {
    pub fn new(multi_part_p: f64, sequential_p: f64) -> Self {
        Self::judged(multi_part_p, Some(sequential_p))
    }

    /// The judgment from the answers there are: without a `sequential` answer nothing is vetoed.
    pub fn judged(multi_part_p: f64, sequential_p: Option<f64>) -> Self {
        Self { multi_part_p, sequential_p, vetoed: sequential_p.is_some_and(|p| p >= SEQUENTIAL_VETO_P), swarm_p: None, risky_p: None }
    }

    /// The same judgment with Jev's answers on how wide the work is and how risky.
    #[must_use]
    pub fn with_team(self, swarm_p: Option<f64>, risky_p: Option<f64>) -> Self {
        Self { swarm_p, risky_p, ..self }
    }

    /// Whether Jev is very sure the request is many small independent pieces. Only says how
    /// wide a team works; whether there is a team at all is the gate's.
    pub fn wants_swarm(&self) -> bool {
        !self.vetoed && self.swarm_p.is_some_and(|p| p >= SWARM_P)
    }

    /// Whether Jev calls the work risky enough to ask about grilling it.
    pub fn risky(&self) -> bool {
        self.risky_p.is_some_and(|p| p >= GRILL_RISK_P)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_parallel_request_is_not_vetoed_and_no_answer_logs_nulls() {
        let j = Orchestration::new(0.9, 0.2);
        assert_eq!((j.multi_part_p, j.vetoed), (0.9, false));
        assert_eq!(j.sequential_p, Some(0.2));
        assert!(!Orchestration::judged(0.9, None).vetoed, "no sequential answer, no veto");
    }

    #[test]
    fn a_sequence_is_vetoed_and_parallel_work_is_not() {
        assert!(!Orchestration::new(0.89, 0.10).vetoed, "independent pieces");
        assert!(!Orchestration::new(0.89, 0.69).vetoed, "below the veto");
        assert!(Orchestration::new(0.89, 0.90).vetoed, "do 1 -> 2 -> 3 is not orchestrated");
        assert_eq!(Orchestration::new(0.89, 0.90).multi_part_p, 0.89, "the raw answer is never rewritten");
    }

    #[test]
    fn a_swarm_needs_a_very_sure_answer_and_no_sequence() {
        let wide = |p: f64| Orchestration::new(0.9, 0.1).with_team(Some(p), None).wants_swarm();
        assert!(wide(0.95) && wide(SWARM_P) && !wide(SWARM_P - 0.01));
        assert!(!Orchestration::new(0.9, 0.9).with_team(Some(0.99), None).wants_swarm(), "a sequence is never a swarm");
        assert!(!Orchestration::new(0.9, 0.1).wants_swarm() && !Orchestration::new(0.9, 0.1).risky(), "no answer, nothing picked");
        assert!(Orchestration::new(0.9, 0.1).with_team(None, Some(0.8)).risky());
        assert!(!Orchestration::new(0.9, 0.1).with_team(None, Some(0.5)).risky());
    }
}
