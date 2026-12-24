/// A calendar day, for when a source published or last updated its figures.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Day {
    pub year: u16,
    pub month: u8,
    pub day: u8,
}

impl Day {
    pub const fn new(year: u16, month: u8, day: u8) -> Self {
        Self { year, month, day }
    }

    /// `Dec 2026`, the short form the route line uses.
    pub fn month_year(&self) -> String {
        const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
        let month = MONTHS.get(usize::from(self.month.saturating_sub(1))).copied().unwrap_or("?");
        format!("{month} {}", self.year)
    }
}

/// Who measured a figure. A vendor (any model maker, about its own models or a rival's) has a
/// stake in the result; an independent evaluator does not.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Origin {
    Independent,
    Vendor,
}

/// Where a figure, price or cost came from.
#[derive(Debug, PartialEq, Eq)]
pub struct Source {
    /// The evaluator or vendor, as the route line names it.
    pub evaluator: &'static str,
    pub url: &'static str,
    /// The page's own date (published or last updated), else the day it was read.
    pub date: Day,
    pub origin: Origin,
    /// The benchmark's version the page measured, when the benchmark has versions:
    /// `Some("4.1")` for a Terminal-Bench 4.1 leaderboard.
    pub edition: Option<&'static str>,
}

impl Source {
    /// The same source, naming the version of the benchmark it measured.
    pub const fn of_edition(self, edition: &'static str) -> Self {
        Self { edition: Some(edition), ..self }
    }

    /// `Vals AI, Dec 2026`, plus `vendor-reported` when it is.
    pub fn credit(&self) -> String {
        match self.origin {
            Origin::Independent => format!("{}, {}", self.evaluator, self.date.month_year()),
            Origin::Vendor => format!("{}, {}, vendor-reported", self.evaluator, self.date.month_year()),
        }
    }
}
