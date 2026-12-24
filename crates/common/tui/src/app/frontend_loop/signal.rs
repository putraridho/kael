//! Telling the person, outside the screen, that something waits on them: the planner's own
//! card (an approval, a yes or no, a question, a form) or a worker's question. The window
//! title says `?` while anything waits; when a new wait starts, the bell rings if the person
//! has been quiet a while (and `JEV_BELL` is not off) and the `needs_you` hooks run.
//!
//! A worker's question is counted even while its view is open: the view keeps the worker
//! asking, so a person who left Kael on that view is exactly who needs the bell.

use std::collections::HashSet;
use std::time::Duration;

use crate::app::screen_state::App;
use crate::tty::title::Blocked;

/// A new wait rings the bell only after the person has not typed or clicked for this long:
/// a card that comes up while they type is seen, a bell then is noise.
pub(super) const QUIET_FOR: Duration = Duration::from_secs(15);

/// One thing waiting on the person.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Wait {
    /// What tells this wait from another: the same key on the next read is the same wait.
    key: String,
    /// The tool it is about, when there is one (`Bash`).
    pub tool: Option<String>,
    /// One line about it, for a hook: who waits and on what (`w2: Bash rm -rf target`).
    pub summary: String,
    /// Why it waits on the person, as OSC 7501 says it: a tool wants permission, or the
    /// person is asked a question or a form.
    pub kind: Blocked,
}

/// What waits on the person now: the planner's card first, then each running worker's
/// question, in the order the workers are listed.
pub(super) fn waits(app: &App) -> Vec<Wait> {
    let mut out = Vec::new();
    if let Some(a) = &app.approval {
        let line = a.lines.iter().map(|l| l.trim()).find(|l| !l.is_empty()).unwrap_or_default();
        out.push(Wait { key: format!("approval\n{}\n{line}", a.tool), tool: Some(a.tool.clone()), summary: first_line(&format!("{} {line}", a.tool)), kind: Blocked::Permission });
    } else if let Some(c) = &app.confirm {
        out.push(Wait { key: format!("confirm\n{}", c.question), tool: None, summary: first_line(&c.question), kind: Blocked::Question });
    } else if let Some(q) = &app.asking {
        out.push(Wait { key: format!("asking\n{}", q.request.id), tool: None, summary: "the model asks you a question".to_string(), kind: Blocked::Question });
    } else if let Some(e) = &app.elicitation {
        out.push(Wait { key: format!("form\n{}", e.request.id), tool: None, summary: format!("{} asks you to fill in a form", first_line(&e.request.server)), kind: Blocked::Question });
    }
    if let Some((key, summary)) = app.desk_summary() {
        out.push(Wait { key: format!("desk\n{key}"), tool: None, summary, kind: Blocked::Question });
    }
    for w in app.workers.iter().filter(|w| w.running) {
        if let Some(q) = &w.asks {
            let what = first_line(&format!("{} {}", q.tool, q.detail));
            out.push(Wait { key: format!("worker\n{}\n{}\n{}", w.id, q.tool, q.detail), tool: Some(q.tool.clone()), summary: format!("{}: {what}", w.short_id()), kind: Blocked::Permission });
        }
    }
    out
}

/// The first line of `text`, trimmed, with no control characters (a hook may show it).
fn first_line(text: &str) -> String {
    text.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or_default().chars().filter(|c| !c.is_control()).collect()
}

/// Which waits are new since the last read. The first read only learns what already waits
/// (a resumed session's question is not news), so nothing is new on it.
#[derive(Debug, Default)]
pub(super) struct Seen {
    keys: Option<HashSet<String>>,
}

impl Seen {
    /// The waits in `now` that were not there on the last read; `now` becomes what was seen.
    pub(super) fn news<'a>(&mut self, now: &'a [Wait]) -> Vec<&'a Wait> {
        let keys: HashSet<String> = now.iter().map(|w| w.key.clone()).collect();
        let news = match &self.keys {
            Some(before) => now.iter().filter(|w| !before.contains(&w.key)).collect(),
            None => Vec::new(),
        };
        self.keys = Some(keys);
        news
    }
}

/// Whether a new wait rings the bell: the person has been quiet for [`QUIET_FOR`] and
/// `JEV_BELL` (`setting`) is not off.
pub(super) fn rings(quiet: Duration, setting: Option<&str>) -> bool {
    quiet >= QUIET_FOR && !crate::tty::title::bell_off(setting)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::screen_state::{Asked, WorkerChip};

    fn worker(id: &str, asks: Option<(&str, &str)>) -> WorkerChip {
        WorkerChip { id: id.into(), running: true, asks: asks.map(|(tool, detail)| Asked { tool: tool.into(), detail: detail.into(), answers_in_ms: None }), ..WorkerChip::default() }
    }

    fn app(workers: Vec<WorkerChip>) -> App {
        let mut a = App::new(std::path::PathBuf::from("/nonexistent"), crate::input::history::History::default(), kael_approval::domain::mode::Mode::Edit, "auto".into(), Vec::new());
        a.workers = workers;
        a
    }

    #[test]
    fn a_workers_question_waits_on_the_person_while_it_runs() {
        let mut a = app(vec![worker("w3-1", Some(("Bash", "rm -rf target\nand more"))), worker("w4-2", None)]);
        let w = waits(&a);
        assert_eq!(w.len(), 1);
        assert_eq!(w[0].tool.as_deref(), Some("Bash"));
        assert_eq!(w[0].summary, "w1: Bash rm -rf target");
        a.workers[0].running = false;
        assert!(waits(&a).is_empty(), "a worker that stopped asks nobody");
    }

    #[test]
    fn only_a_new_wait_is_news_and_the_first_read_is_not() {
        let mut seen = Seen::default();
        let one = waits(&app(vec![worker("w3-1", Some(("Bash", "ls")))]));
        assert!(seen.news(&one).is_empty(), "what waits at start was already there");
        assert!(seen.news(&one).is_empty(), "the same question is not news twice");
        let two = waits(&app(vec![worker("w3-1", Some(("Bash", "ls"))), worker("w4-2", Some(("Edit", "a.rs")))]));
        assert_eq!(seen.news(&two).iter().map(|w| w.summary.as_str()).collect::<Vec<_>>(), ["w2: Edit a.rs"]);
        let next = waits(&app(vec![worker("w3-1", Some(("Bash", "rm x"))), worker("w4-2", Some(("Edit", "a.rs")))]));
        assert_eq!(seen.news(&next).len(), 1, "w1's next question is a new wait");
        assert!(seen.news(&[]).is_empty());
        assert_eq!(seen.news(&next).len(), 2, "once answered, asking again is new");
    }

    #[test]
    fn the_bell_rings_only_after_the_person_was_quiet_and_not_when_it_is_off() {
        assert!(rings(QUIET_FOR, None));
        assert!(rings(Duration::from_secs(600), Some("on")));
        assert!(!rings(Duration::from_secs(3), None), "they were typing: they see the card");
        for off in ["off", "0", "false", "no", " OFF "] {
            assert!(!rings(Duration::from_secs(600), Some(off)), "{off}");
        }
    }

    #[test]
    fn a_hooks_summary_carries_no_control_characters() {
        let a = app(vec![worker("w3-1", Some(("Bash", "echo \x1b]0;x\x07 hi")))]);
        assert!(!waits(&a)[0].summary.chars().any(char::is_control), "{:?}", waits(&a)[0].summary);
    }
}
