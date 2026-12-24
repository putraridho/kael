//! What a worker carries (its part of the plan, which try it is, whom it took over from) and
//! the state the person sees it in.

/// The most words a part title keeps when it is made from the brief.
const TITLE_WORDS: usize = 5;
/// The most characters a part title keeps.
const TITLE_CHARS: usize = 40;

/// The part of the plan a worker carries.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Part {
    /// A short name for the piece of work: `tests for the empty case`.
    pub title: String,
    /// 1 for the first worker on this part, 2 for the one that took over after it failed.
    pub attempt: u32,
    /// The worker this one took over from, on a retry.
    pub took_over: Option<TakeOver>,
    /// What the message it is for asked not to use, in routing's words: whoever takes its work
    /// up later keeps to that.
    pub asked: Vec<String>,
}

/// The worker a retry took over from, and why it stopped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TakeOver {
    pub worker_id: String,
    pub provider: String,
    /// It hit its plan limit (as opposed to failing some other way).
    pub limit: bool,
}

impl Part {
    /// The first try at a part: the planner's own title when it gave one, else one made from
    /// the brief.
    pub fn first(given: Option<&str>, brief: &str) -> Self {
        Self { title: part_title(given, brief), attempt: 1, took_over: None, asked: Vec::new() }
    }

    /// The next try at the same part, taking over from `from`.
    pub fn retry(&self, from: TakeOver) -> Self {
        Self { title: self.title.clone(), attempt: self.attempt + 1, took_over: Some(from), asked: self.asked.clone() }
    }
}

/// A part's title: the planner's (trimmed, one line, cut to [`TITLE_CHARS`]) when it gave a
/// non-empty one, else the brief's first sentence cut to [`TITLE_WORDS`] words.
pub fn part_title(given: Option<&str>, brief: &str) -> String {
    let one_line = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    if let Some(t) = given.map(one_line).filter(|t| !t.is_empty()) {
        return cut(&t);
    }
    let first = brief.trim().lines().find(|l| !l.trim().is_empty()).unwrap_or("");
    let sentence = first.split_terminator(['.', ':', ';']).next().unwrap_or(first);
    let words: Vec<&str> = sentence.split_whitespace().take(TITLE_WORDS).collect();
    let mut title = words.join(" ");
    if let Some(c) = title.get(..1) {
        title = c.to_lowercase() + &title[1..];
    }
    cut(&title)
}

fn cut(s: &str) -> String {
    if s.chars().count() <= TITLE_CHARS {
        return s.to_string();
    }
    let mut out: String = s.chars().take(TITLE_CHARS - 1).collect();
    out.push('…');
    out
}

/// Where a worker is, as the side panel, the team strip and the worker view show it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum WorkerState {
    /// Its CLI is starting and has made no tool call yet.
    Starting,
    #[default]
    Running,
    /// Finished; its work waits for the planner to merge or discard it.
    Done,
    /// Its attempt failed (the planner may have retried the part on another worker).
    Failed,
    /// Its server is gone (the turn was stopped) while it still ran.
    Stopped,
}

impl WorkerState {
    /// The state of a worker on record: `running` as saved, whether the server that owns it
    /// is still alive, and how many tool calls it has made.
    pub fn of_record(running: bool, owner_alive: bool, tools: usize) -> Self {
        match (running, owner_alive) {
            (true, false) => Self::Stopped,
            (true, true) if tools == 0 => Self::Starting,
            (true, true) => Self::Running,
            (false, _) => Self::Done,
        }
    }

    /// Still working: starting or running.
    pub fn live(self) -> bool {
        matches!(self, Self::Starting | Self::Running)
    }

    /// The word for it: `starting`, `running`, `done`, `failed`, `stopped`.
    pub fn word(self) -> &'static str {
        match self {
            Self::Starting => "starting",
            Self::Running => "running",
            Self::Done => "done",
            Self::Failed => "failed",
            Self::Stopped => "stopped",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_part_title_is_the_planners_or_made_from_the_brief() {
        assert_eq!(part_title(Some("  tests for\nthe empty case "), "whatever"), "tests for the empty case");
        assert_eq!(part_title(Some("   "), "Write the retry docs. Use book/src."), "write the retry docs");
        assert_eq!(part_title(None, "\n\nAdd tests for the empty importer case and the retry path"), "add tests for the empty");
        assert_eq!(part_title(None, "Goal: make it fast"), "goal");
        assert_eq!(part_title(None, ""), "");
        let long = "x".repeat(60);
        assert_eq!(part_title(Some(&long), "").chars().count(), TITLE_CHARS);
    }

    #[test]
    fn a_retry_keeps_the_title_and_counts_the_try() {
        let first = Part::first(Some("docs"), "");
        let next = first.retry(TakeOver { worker_id: "w1-0".into(), provider: "gemini".into(), limit: true });
        assert_eq!((next.title.as_str(), next.attempt), ("docs", 2));
        assert_eq!(next.took_over.unwrap().provider, "gemini");
    }

    #[test]
    fn a_recorded_worker_is_starting_running_done_or_stopped() {
        assert_eq!(WorkerState::of_record(true, true, 0), WorkerState::Starting);
        assert_eq!(WorkerState::of_record(true, true, 3), WorkerState::Running);
        assert_eq!(WorkerState::of_record(false, true, 3), WorkerState::Done);
        assert_eq!(WorkerState::of_record(false, false, 3), WorkerState::Done);
        assert_eq!(WorkerState::of_record(true, false, 3), WorkerState::Stopped);
        assert!(WorkerState::Starting.live() && !WorkerState::Failed.live());
    }
}
