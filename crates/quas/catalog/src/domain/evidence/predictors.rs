//! What predicts each kind of work: the one place that maps a task type, or a situation a turn
//! is in, to the benchmarks that measure it, their weights, the tie band, and the tiers a task
//! draws its models from.
//!
//! | work | benchmarks (weight) | tie band | tiers |
//! |---|---|---|---|
//! | feature | Coding Agent Index (0.6), Terminal-Bench (0.4) | 2 | everyday |
//! | unclear | Coding Agent Index (0.5), Intelligence Index (0.5) | 2 | everyday |
//! | hard debug | Terminal-Bench (0.7), FrontierSWE v2 (0.3) | 2 | top |
//! | frontend | WebDev Arena (0.7), Coding Agent Index (0.3) | 2 | everyday |
//! | review | Coding Agent Index (0.7), hallucination rate (0.3) | 2 | top |
//! | security | Coding Agent Index (0.35), Terminal-Bench (0.35), CyberBench (0.3) | 2 | top |
//! | docs | Text Arena (0.6), Intelligence Index (0.4) | 2 | everyday |
//! | explain, current info | Intelligence Index (0.6), hallucination rate (0.4) | 10 | light to everyday |
//! | simple edit | Coding Agent Index (0.5), Terminal-Bench (0.5) | 20 | light to everyday |
//! | video attached | native video input (0.5), LVBench (0.5) | 2 | the task's |
//! | long context | GraphWalks 256K-1M (1.0) | 2 | the task's |
//!
//! The tie band is in points of the 0 to 100 score. 2 points is a statistical tie: the
//! evaluators' own margins are about that size (Vals AI states ±1.2 to ±1.3 on its index;
//! LMArena's ±9 Elo is about 2.6 points here). Quick questions and simple edits do not need the
//! best model, so their wider band treats every model within 10 or 20 points of the best as good
//! enough, and the cheapest per task among them wins.

use std::ops::RangeInclusive;

use super::benchmark::Benchmark::{self, *};
use crate::domain::model_table::{TaskType, Tier};

/// A situation of the turn, beyond its task type, that changes which model is best placed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Situation {
    /// The prompt attaches a video.
    Video,
    /// A reading turn over a long session context.
    LongContext,
}

/// What a ranking is for: a task type, or a situation the turn is in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Basis {
    Task(TaskType),
    Situation(Situation),
}

impl Basis {
    /// The words for the route line: `hard debug`, `video`, `long context`.
    pub fn label(self) -> String {
        match self {
            Self::Task(task) => task.as_str().replace('_', " "),
            Self::Situation(Situation::Video) => "video".into(),
            Self::Situation(Situation::LongContext) => "long context".into(),
        }
    }
}

/// The benchmarks that predict one kind of work, and how close two scores must be to tie.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Predictors {
    pub weights: &'static [(Benchmark, f64)],
    pub tie_band: f64,
}

const STATISTICAL_TIE: f64 = 2.0;
const GOOD_ENOUGH_ANSWER: f64 = 10.0;
const GOOD_ENOUGH_EDIT: f64 = 20.0;

const fn by(weights: &'static [(Benchmark, f64)], tie_band: f64) -> Predictors {
    Predictors { weights, tie_band }
}

pub fn predictors(basis: Basis) -> Predictors {
    match basis {
        Basis::Task(task) => match task {
            TaskType::Feature => by(&[(CodingAgentIndex, 0.6), (TerminalBench, 0.4)], STATISTICAL_TIE),
            TaskType::Unclear => by(&[(CodingAgentIndex, 0.5), (IntelligenceIndex, 0.5)], STATISTICAL_TIE),
            TaskType::HardDebug => by(&[(TerminalBench, 0.7), (FrontierSwe, 0.3)], STATISTICAL_TIE),
            TaskType::Frontend => by(&[(WebDevArena, 0.7), (CodingAgentIndex, 0.3)], STATISTICAL_TIE),
            TaskType::Review => by(&[(CodingAgentIndex, 0.7), (Hallucination, 0.3)], STATISTICAL_TIE),
            TaskType::Security => {
                by(&[(CodingAgentIndex, 0.35), (TerminalBench, 0.35), (CyberBench, 0.3)], STATISTICAL_TIE)
            }
            TaskType::Docs => by(&[(TextArena, 0.6), (IntelligenceIndex, 0.4)], STATISTICAL_TIE),
            TaskType::Explain | TaskType::CurrentInfo => {
                by(&[(IntelligenceIndex, 0.6), (Hallucination, 0.4)], GOOD_ENOUGH_ANSWER)
            }
            TaskType::SimpleEdit => by(&[(CodingAgentIndex, 0.5), (TerminalBench, 0.5)], GOOD_ENOUGH_EDIT),
        },
        Basis::Situation(Situation::Video) => by(&[(VideoInput, 0.5), (LvBench, 0.5)], STATISTICAL_TIE),
        Basis::Situation(Situation::LongContext) => by(&[(GraphWalks, 1.0)], STATISTICAL_TIE),
    }
}

/// The tiers a task's default chain draws from: the work's needed tier, and for quick
/// questions and simple edits also the light models below it.
pub fn tiers(task: TaskType) -> RangeInclusive<Tier> {
    match task {
        TaskType::Security | TaskType::HardDebug | TaskType::Review => Tier::Top..=Tier::Top,
        TaskType::Feature | TaskType::Frontend | TaskType::Docs | TaskType::Unclear => Tier::Everyday..=Tier::Everyday,
        TaskType::Explain | TaskType::CurrentInfo | TaskType::SimpleEdit => Tier::Light..=Tier::Everyday,
    }
}
