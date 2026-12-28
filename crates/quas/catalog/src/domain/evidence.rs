//! Measured evidence about the catalog's models, and the rule that turns it into each task's
//! default order.
//!
//! Nothing here is a judgement call about a model. Each figure is a score on a named benchmark,
//! copied from a cited source with its date and whether the source is independent or a vendor
//! (`figures`, `sources`); each measured model has its cost per task and price per token, also
//! cited (`families`). `predictors` maps every task type, and the video and long-context
//! situations, to the benchmarks that predict that work. `rank` scores and orders the models;
//! `standing` says in a few words why one came first.
//!
//! To update the evidence: add the page to `sources` (evaluator, URL, the page's date, origin),
//! add or change rows in `figures` (and costs or prices in `families`) naming that source, and
//! run the catalog tests, which check that every figure names a known model and source. Never
//! enter a number the page does not show: a model without a figure ranks as unmeasured, which
//! is the honest answer.

mod benchmark;
mod families;
mod figures;
mod predictors;
mod rank;
mod seating;
mod source;
mod sources;
mod standing;

pub use benchmark::Benchmark;
pub use families::{family_of, CostPerTask, Family, Price, FAMILIES, GO_FAMILIES};
pub use figures::{Figure, FIGURES};
pub use predictors::{predictors, tiers, Basis, Predictors, Situation};
pub use rank::{counted, measured, rank, Measured, Unmeasured, VENDOR_DISCOUNT};
pub use source::{Day, Origin, Source};
pub use standing::{standing, Cheaper, Standing};

#[cfg(test)]
pub(crate) use sources::ALL as ALL_SOURCES;

#[cfg(test)]
mod tests;
