/// A named measurement the evidence table records. Each one is a capability that predicts
/// how well a model does some kind of work (see `predictors`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Benchmark {
    /// Artificial Analysis Coding Agent Index v1.1: a model in its own agent harness.
    CodingAgentIndex,
    /// Terminal-Bench: agentic work in a terminal. Its version comes from the source.
    TerminalBench,
    /// FrontierSWE v2: long, hard software-engineering tasks.
    FrontierSwe,
    /// LMArena WebDev: people's votes on web apps the models build.
    WebDevArena,
    /// LMArena Text: people's votes on written answers.
    TextArena,
    /// Artificial Analysis Intelligence Index v5: a broad reasoning and knowledge average.
    IntelligenceIndex,
    /// AA-Omniscience hallucination rate: wrong answers where the model should have abstained.
    Hallucination,
    /// Vals AI CyberBench: security tasks.
    CyberBench,
    /// GraphWalks BFS at 256K to 1M tokens: reading a long context accurately.
    GraphWalks,
    /// LVBench: understanding long videos.
    LvBench,
    /// Whether the model takes a video file as input itself (1) or not (0).
    VideoInput,
}

/// How a benchmark's numbers read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Scale {
    /// A share of tasks passed, 0 to 100, higher is better.
    Percent,
    /// Index points, higher is better.
    Points,
    /// An Elo rating from pairwise votes.
    Elo,
    /// A share of failures, 0 to 100, lower is better.
    LowerPercent,
    /// 1 for yes, 0 for no.
    YesNo,
}

impl Benchmark {
    pub fn name(self) -> &'static str {
        match self {
            Self::CodingAgentIndex => "Coding Agent Index",
            Self::TerminalBench => "Terminal-Bench",
            Self::FrontierSwe => "FrontierSWE v2",
            Self::WebDevArena => "WebDev Arena",
            Self::TextArena => "Text Arena",
            Self::IntelligenceIndex => "Intelligence Index",
            Self::Hallucination => "hallucination rate",
            Self::CyberBench => "CyberBench",
            Self::GraphWalks => "GraphWalks 256K-1M",
            Self::LvBench => "LVBench",
            Self::VideoInput => "native video input",
        }
    }

    fn scale(self) -> Scale {
        match self {
            Self::CodingAgentIndex | Self::IntelligenceIndex | Self::LvBench => Scale::Points,
            Self::TerminalBench | Self::FrontierSwe | Self::CyberBench | Self::GraphWalks => Scale::Percent,
            Self::WebDevArena | Self::TextArena => Scale::Elo,
            Self::Hallucination => Scale::LowerPercent,
            Self::VideoInput => Scale::YesNo,
        }
    }

    /// Whether an unmeasured model on this benchmark may be floored at the worst observed
    /// score instead of 0. Binary capability flags (`YesNo`) stay 0: an unverified capability
    /// is never assumed present.
    pub fn has_observed_floor(self) -> bool {
        !matches!(self.scale(), Scale::YesNo)
    }

    /// Whether `a` is a better result than `b` on this benchmark.
    pub fn better(self, a: f64, b: f64) -> bool {
        match self.scale() {
            Scale::LowerPercent => a < b,
            _ => a > b,
        }
    }

    /// `value` on a 0 to 100 scale where `best` (the best figure in the table) is 100.
    /// Percentages and points are a share of the best; a rate of failures is a share of the
    /// best success rate; an Elo gap is twice the expected share of votes won against the
    /// best, so a tie with the best is 100.
    pub fn normalized(self, value: f64, best: f64) -> f64 {
        let share = match self.scale() {
            Scale::Percent | Scale::Points => ratio(value, best),
            Scale::LowerPercent => ratio(100.0 - value, 100.0 - best),
            Scale::Elo => 2.0 / (1.0 + 10f64.powf((best - value) / 400.0)),
            Scale::YesNo => value.clamp(0.0, 1.0),
        };
        (share * 100.0).clamp(0.0, 100.0)
    }

    /// `Terminal-Bench 4.1 66%`, `WebDev Arena 1822`, `native video input: yes`; `edition` is
    /// the version the figure's source measured.
    pub fn shown(self, value: f64, edition: Option<&str>) -> String {
        let name = match edition {
            Some(edition) => format!("{} {edition}", self.name()),
            None => self.name().to_string(),
        };
        match self.scale() {
            Scale::Percent | Scale::LowerPercent => format!("{name} {value:.0}%"),
            Scale::Points | Scale::Elo => format!("{name} {value:.0}"),
            Scale::YesNo => format!("{name}: {}", if value >= 0.5 { "yes" } else { "no" }),
        }
    }
}

fn ratio(value: f64, best: f64) -> f64 {
    if best > 0.0 { value / best } else { 0.0 }
}
