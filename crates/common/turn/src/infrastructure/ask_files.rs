//! The [`AskBoard`] in the state folder, which Flashboard's Agents monitor reads: one file per
//! open question (`asks/<pid>-<n>.json`), the answer Flashboard leaves beside it
//! (`<pid>-<n>.answer.json`, created only if absent, so only the first answer exists), and a
//! note of who settled it (`<pid>-<n>.settled.json`) that Flashboard shows for a moment.
//!
//! This is the wire format both apps agree on (version 1). Every file is private (0600) and
//! written atomically; the question holds the same one-line summary the terminal shows.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};

use kael_approval::domain::question::Answer as QuestionAnswer;
use kael_shared::infrastructure::private_file::{real_dir, write_atomic};

use crate::application::ports::AskBoard;
use crate::domain::open_ask::{AnsweredBy, AskId, AskKind, OpenAsk, RemoteAnswer};

const VERSION: u32 = 1;
/// The folder under the state folder.
pub const FOLDER: &str = "asks";
/// How long a "settled" note stays for Flashboard to show; older ones are swept on the next post.
const SETTLED_KEEP: Duration = Duration::from_secs(60);

#[derive(Serialize, Deserialize)]
struct WireQuestion {
    text: String,
    choices: Vec<String>,
    #[serde(default)]
    multi: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum WireKind {
    Approval {
        tool: String,
        summary: String,
        /// `ask`, `edit`, `plan` or `auto`.
        mode: String,
        #[serde(default)]
        blocked_path: Option<String>,
        #[serde(default)]
        always: Option<String>,
    },
    Questions { questions: Vec<WireQuestion> },
}

#[derive(Serialize, Deserialize)]
struct WireAsk {
    v: u32,
    pid: u32,
    n: u64,
    asked_ms: u64,
    #[serde(flatten)]
    kind: WireKind,
}

#[derive(Serialize, Deserialize)]
#[serde(untagged)]
enum WireQuestionAnswer {
    Picked {
        labels: Vec<String>,
        #[serde(default)]
        other: Option<String>,
    },
    /// Any string ("declined"): the person skipped it.
    Declined(#[allow(dead_code)] String),
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "answer", rename_all = "snake_case")]
enum WireAnswer {
    AllowOnce,
    AllowAlways,
    Deny {
        #[serde(default)]
        note: String,
    },
    Questions { answers: Vec<WireQuestionAnswer> },
}

#[derive(Serialize)]
struct WireSettled {
    v: u32,
    by: &'static str,
}

fn to_wire(ask: &OpenAsk) -> WireAsk {
    let kind = match &ask.kind {
        AskKind::Approval { tool, summary, mode, blocked_path, always } => {
            WireKind::Approval { tool: tool.clone(), summary: summary.clone(), mode: mode.name().to_owned(), blocked_path: blocked_path.clone(), always: always.clone() }
        }
        AskKind::Questions(qs) => WireKind::Questions { questions: qs.iter().map(|q| WireQuestion { text: q.text.clone(), choices: q.choices.clone(), multi: q.multi }).collect() },
    };
    WireAsk { v: VERSION, pid: ask.id.pid, n: ask.id.n, asked_ms: ask.asked_ms, kind }
}

/// The answer in `text`, or `None` while it is unreadable (a newer format, a partial copy).
pub fn parse_answer(text: &str) -> Option<RemoteAnswer> {
    Some(match serde_json::from_str::<WireAnswer>(text).ok()? {
        WireAnswer::AllowOnce => RemoteAnswer::AllowOnce,
        WireAnswer::AllowAlways => RemoteAnswer::AllowAlways,
        WireAnswer::Deny { note } => RemoteAnswer::Deny { note },
        WireAnswer::Questions { answers } => RemoteAnswer::Questions(
            answers
                .into_iter()
                .map(|a| match a {
                    WireQuestionAnswer::Picked { labels, other } => QuestionAnswer::Picked { labels, other },
                    WireQuestionAnswer::Declined(_) => QuestionAnswer::Declined,
                })
                .collect(),
        ),
    })
}

/// `ask` as posted, or `None` for a file this version cannot read.
fn from_wire(ask: WireAsk) -> Option<OpenAsk> {
    if ask.v != VERSION {
        return None;
    }
    let kind = match ask.kind {
        WireKind::Approval { tool, summary, mode, blocked_path, always } => {
            let mode = kael_approval::domain::mode::Mode::ALL.into_iter().find(|m| m.name() == mode)?;
            AskKind::Approval { tool, summary, mode, blocked_path, always }
        }
        WireKind::Questions { questions } => AskKind::Questions(questions.into_iter().map(|q| crate::domain::open_ask::AskedQuestion { text: q.text, choices: q.choices, multi: q.multi }).collect()),
    };
    Some(OpenAsk { id: AskId { pid: ask.pid, n: ask.n }, kind, asked_ms: ask.asked_ms })
}

/// The questions the turn in process `pid`, started at `since_ms`, has posted in
/// `<state>/asks` and nobody has answered yet, oldest first: what another app may show and
/// answer with [`give`]. A question asked before `since_ms` was left by an earlier process
/// given the same pid, and is not shown.
pub fn posted(state_dir: &Path, pid: u32, since_ms: u64) -> Vec<OpenAsk> {
    let dir = state_dir.join(FOLDER);
    let Ok(entries) = std::fs::read_dir(&dir) else { return Vec::new() };
    let prefix = format!("{pid}-");
    let mut asks: Vec<OpenAsk> = entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let stem = name.strip_suffix(".json").filter(|s| s.starts_with(&prefix) && !s.contains('.'))?.to_owned();
            if dir.join(format!("{stem}.answer.json")).exists() {
                return None;
            }
            let ask: WireAsk = serde_json::from_str(&std::fs::read_to_string(e.path()).ok()?).ok()?;
            from_wire(ask).filter(|a| a.id.pid == pid && a.asked_ms >= since_ms)
        })
        .collect();
    asks.sort_by_key(|a| (a.asked_ms, a.id.n));
    asks
}

/// Answer the posted question `id`. Only the first answer exists: `false` when one was already
/// given (here or by another app) or the question is gone. The turn that asked settles it. The
/// answer is written whole beside it, then linked into place: the link fails when an answer is
/// there, so the first answer stays and a reader never sees half of one.
pub fn give(state_dir: &Path, id: &AskId, answer: &RemoteAnswer) -> bool {
    let dir = state_dir.join(FOLDER);
    if !dir.join(format!("{}.json", id.stem())).exists() {
        return false;
    }
    let wire = match answer {
        RemoteAnswer::AllowOnce => WireAnswer::AllowOnce,
        RemoteAnswer::AllowAlways => WireAnswer::AllowAlways,
        RemoteAnswer::Deny { note } => WireAnswer::Deny { note: note.clone() },
        RemoteAnswer::Questions(answers) => WireAnswer::Questions {
            answers: answers
                .iter()
                .map(|a| match a {
                    QuestionAnswer::Picked { labels, other } => WireQuestionAnswer::Picked { labels: labels.clone(), other: other.clone() },
                    QuestionAnswer::Declined | QuestionAnswer::Cancelled | QuestionAnswer::NobodyThere | QuestionAnswer::PickYourself => WireQuestionAnswer::Declined("declined".into()),
                })
                .collect(),
        },
    };
    let Ok(text) = serde_json::to_string(&wire) else { return false };
    let tmp = dir.join(format!(".{}.{}.answer.tmp", id.stem(), std::process::id()));
    if write_atomic(&tmp, &text).is_err() {
        return false;
    }
    let linked = std::fs::hard_link(&tmp, dir.join(format!("{}.answer.json", id.stem()))).is_ok();
    let _ = std::fs::remove_file(&tmp);
    linked
}

/// The board in `<state>/asks`.
pub struct AskFiles {
    state_dir: PathBuf,
}

impl AskFiles {
    pub fn new(state_dir: &Path) -> Self {
        Self { state_dir: state_dir.to_path_buf() }
    }

    fn dir(&self) -> Option<PathBuf> {
        real_dir(&self.state_dir, &[FOLDER]).ok()
    }

    fn path(&self, id: &AskId, suffix: &str) -> PathBuf {
        self.state_dir.join(FOLDER).join(format!("{}{suffix}", id.stem()))
    }

    fn take_down(&self, id: &AskId) {
        let _ = std::fs::remove_file(self.path(id, ".json"));
        let _ = std::fs::remove_file(self.path(id, ".answer.json"));
    }

    /// Removes "settled" notes older than [`SETTLED_KEEP`].
    fn sweep(dir: &Path) {
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        let now = SystemTime::now();
        for entry in entries.flatten() {
            let name = entry.file_name();
            if !name.to_string_lossy().ends_with(".settled.json") {
                continue;
            }
            let old = entry.metadata().and_then(|m| m.modified()).ok().and_then(|t| now.duration_since(t).ok()).is_some_and(|age| age > SETTLED_KEEP);
            if old {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
}

impl AskBoard for AskFiles {
    fn post(&self, ask: &OpenAsk) -> bool {
        let Some(dir) = self.dir() else { return false };
        Self::sweep(&dir);
        let Ok(text) = serde_json::to_string(&to_wire(ask)) else { return false };
        write_atomic(&self.path(&ask.id, ".json"), &text).is_ok()
    }

    fn answer(&self, id: &AskId) -> Option<RemoteAnswer> {
        parse_answer(&std::fs::read_to_string(self.path(id, ".answer.json")).ok()?)
    }

    fn settle(&self, id: &AskId, by: AnsweredBy) {
        let by = match by {
            AnsweredBy::Terminal => "terminal",
            AnsweredBy::Flashboard => "flashboard",
        };
        if let Ok(text) = serde_json::to_string(&WireSettled { v: VERSION, by }) {
            let _ = write_atomic(&self.path(id, ".settled.json"), &text);
        }
        self.take_down(id);
    }

    fn withdraw(&self, id: &AskId) {
        self.take_down(id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::open_ask::AskedQuestion;

    #[test]
    fn another_app_reads_a_turns_asks_and_only_the_first_answer_counts() {
        let state = scratch("give");
        let board = AskFiles::new(&state);
        assert!(board.post(&ask()));
        let mut other = ask();
        other.id.pid += 1;
        assert!(board.post(&other));
        let shown = posted(&state, ask().id.pid, 0);
        assert_eq!(shown, vec![ask()], "only the asking turn's questions, read back as posted");
        let first = RemoteAnswer::AllowAlways;
        assert!(give(&state, &ask().id, &first));
        assert!(!give(&state, &ask().id, &RemoteAnswer::Questions(vec![QuestionAnswer::Declined])), "a second answer is refused");
        assert_eq!(board.answer(&ask().id), Some(first));
        assert!(posted(&state, ask().id.pid, 0).is_empty(), "an answered question is no longer shown");
        board.settle(&ask().id, AnsweredBy::Flashboard);
        assert!(!give(&state, &ask().id, &RemoteAnswer::AllowOnce), "a settled question takes no answer");
        let picked = RemoteAnswer::Questions(vec![QuestionAnswer::Picked { labels: vec!["B".into()], other: Some("and C".into()) }, QuestionAnswer::Declined]);
        assert!(give(&state, &other.id, &picked));
        assert_eq!(board.answer(&other.id), Some(picked), "picks and a skipped question read back as given");
    }

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("jev-ask-files-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn ask() -> OpenAsk {
        OpenAsk { id: AskId { pid: 4, n: 1 }, kind: AskKind::Approval { tool: "Bash".into(), summary: "rm -rf x".into(), mode: kael_approval::domain::mode::Mode::Auto, blocked_path: Some("/home/u/.local".into()), always: Some("Bash(rm:*)".into()) }, asked_ms: 5 }
    }

    #[test]
    fn a_question_left_by_an_earlier_process_with_the_same_pid_is_not_shown() {
        let state = scratch("earlier");
        let board = AskFiles::new(&state);
        assert!(board.post(&ask()));
        assert!(posted(&state, ask().id.pid, ask().asked_ms + 1).is_empty(), "asked before this turn started");
        assert_eq!(posted(&state, ask().id.pid, ask().asked_ms), vec![ask()]);
    }

    #[test]
    fn a_posted_question_is_one_file_in_the_wire_format() {
        let state = scratch("post");
        let board = AskFiles::new(&state);
        assert!(board.post(&ask()));
        let text = std::fs::read_to_string(state.join("asks/4-1.json")).unwrap();
        let v: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(v["v"], 1);
        assert_eq!(v["kind"], "approval");
        assert_eq!(v["summary"], "rm -rf x");
        assert_eq!(v["always"], "Bash(rm:*)");
        assert_eq!(v["mode"], "auto");
        assert_eq!(v["blocked_path"], "/home/u/.local");
        let q = OpenAsk { id: AskId { pid: 4, n: 2 }, kind: AskKind::Questions(vec![AskedQuestion { text: "Release?".into(), choices: vec!["Yes".into()], multi: false }]), asked_ms: 6 };
        assert!(board.post(&q));
        let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(state.join("asks/4-2.json")).unwrap()).unwrap();
        assert_eq!(v["kind"], "questions");
        assert_eq!(v["questions"][0]["choices"][0], "Yes");
    }

    #[test]
    fn answers_are_read_and_a_partial_one_waits() {
        let state = scratch("answer");
        let board = AskFiles::new(&state);
        board.post(&ask());
        let id = ask().id;
        assert_eq!(board.answer(&id), None);
        std::fs::write(state.join("asks/4-1.answer.json"), r#"{"answer":"deny","no"#).unwrap();
        assert_eq!(board.answer(&id), None, "half a file is no answer yet");
        std::fs::write(state.join("asks/4-1.answer.json"), r#"{"v":1,"answer":"deny","note":"use /tmp"}"#).unwrap();
        assert_eq!(board.answer(&id), Some(RemoteAnswer::Deny { note: "use /tmp".into() }));
        assert_eq!(parse_answer(r#"{"answer":"allow_always"}"#), Some(RemoteAnswer::AllowAlways));
        assert_eq!(parse_answer(r#"{"answer":"questions","answers":[{"labels":["Yes"]},"declined"]}"#), Some(RemoteAnswer::Questions(vec![QuestionAnswer::label("Yes"), QuestionAnswer::Declined])));
        assert_eq!(parse_answer(r#"{"answer":"launch_rockets"}"#), None);
    }

    #[test]
    fn settling_takes_the_question_down_and_says_who_answered() {
        let state = scratch("settle");
        let board = AskFiles::new(&state);
        board.post(&ask());
        std::fs::write(state.join("asks/4-1.answer.json"), r#"{"answer":"allow_once"}"#).unwrap();
        board.settle(&ask().id, AnsweredBy::Flashboard);
        assert!(!state.join("asks/4-1.json").exists() && !state.join("asks/4-1.answer.json").exists());
        let v: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(state.join("asks/4-1.settled.json")).unwrap()).unwrap();
        assert_eq!(v["by"], "flashboard");
        board.post(&OpenAsk { id: AskId { pid: 4, n: 3 }, ..ask() });
        board.withdraw(&AskId { pid: 4, n: 3 });
        assert!(!state.join("asks/4-3.json").exists());
        assert!(!state.join("asks/4-3.settled.json").exists(), "a withdrawn question was not answered");
    }

    #[cfg(unix)]
    #[test]
    fn a_symlinked_folder_posts_nothing() {
        let state = scratch("link");
        let elsewhere = scratch("link-target");
        std::os::unix::fs::symlink(&elsewhere, state.join(FOLDER)).unwrap();
        assert!(!AskFiles::new(&state).post(&ask()));
        assert!(std::fs::read_dir(&elsewhere).unwrap().next().is_none());
    }
}
