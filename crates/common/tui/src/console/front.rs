//! The channel from the session (the [`crate::console::terminal_ui::Console`] and the commands that use it)
//! to the interactive front end ([`crate`]). With a front attached the console stops
//! drawing anything itself: finished lines, the turn's status and every question become
//! typed messages, and the front decides how they look and reads the keys that answer them.
//!
//! The session runs on its own task while the front keeps reading keys, so a question is a
//! message carrying the sender of its answer.

use std::sync::mpsc as std_mpsc;

use tokio::sync::{mpsc, oneshot};

use crate::input::line_editor::approval::AnswerKey;

/// A tool approval waiting for its answer.
#[derive(Debug)]
pub struct ApprovalAsk {
    /// The tool's name: `Bash`, `Edit`, ...
    pub tool: String,
    /// Facts about the call that are not part of its input (shown apart from it).
    pub notes: Vec<String>,
    /// The input, one entry per line, never cut.
    pub lines: Vec<String>,
    /// What "always" would save, in words; `None` when "always" is not on offer.
    pub always: Option<String>,
    /// Why "always" is not on offer, or what else it allows; shown under the choices.
    pub note: Option<String>,
    /// Where the answer goes. Dropped by the session when the CLI withdraws the call.
    pub reply: oneshot::Sender<AnswerKey>,
}

/// One thing the session tells the front.
#[derive(Debug)]
pub enum FrontMsg {
    /// Finished output, styled, possibly several lines: it goes above the live area, into
    /// the scrollback, and never changes again.
    Print(String),
    /// A collapsible block in the full-screen transcript (prints `body` inline).
    Collapsible { summary: String, body: String, collapsed: bool },
    /// A report or setting sheet (`/cost`, `/model`, …): full screen, a box over the screen
    /// until Esc closes it; inline, printed like [`FrontMsg::Print`].
    Sheet(String),
    /// A setting sheet to choose from (`/model`, `/mode`, …): full screen, a picker over the
    /// screen; inline, `text` is printed like [`FrontMsg::Sheet`].
    Pick { picker: Box<crate::render::picker::Picker>, text: String },
    /// More assistant text while the answer is being written. Transient: it is drawn in
    /// place and never enters the conversation; the finished answer arrives as a `Print`.
    AnswerDelta(String),
    /// Drop the answer being written: it was narration, a failed attempt, or the finished
    /// answer has just been printed.
    AnswerReset,
    /// A turn started: show the working row.
    TurnStarted,
    /// The turn is over: remove the working row.
    TurnEnded,
    /// The model the turn runs on, `provider · model`.
    Label(String),
    /// The run of tool calls going on now, laid out for the chat (its row with `● reading 1`,
    /// and the rows of commands that are done): drawn under the conversation until the run
    /// ends and prints for good. Empty: no run is going on.
    Run(Vec<String>),
    /// A step of a CLI's own native multi-agent feature this turn ([`kael_backend::Event::SubAgent`]):
    /// upserted by agent id into the sub-agents rows above the box, apart from jev's own tracked
    /// workers.
    SubAgent(crate::app::screen_state::SubAgentChip),
    /// A turn's CLI left process group `pgid` running, started by `command`.
    BackgroundGroup { pgid: u32, command: String },
    /// How many skipped calls wait in `/skipped` for this conversation.
    SkippedCount(usize),
    /// What the model is doing right now (the last tool call, "stopping...").
    Activity(String),
    /// A tool call waits for the person.
    Approval(Box<ApprovalAsk>),
    /// A server needs an answer while its tool call is running.
    Elicitation { request: kael_backend::ElicitationRequest, reply: oneshot::Sender<kael_backend::ElicitationAnswer> },
    ElicitationGone,
    /// The model asks questions (`AskUserQuestion`); the answers go back on `reply`, one per question.
    Questions { request: kael_approval::domain::question::QuestionRequest, reply: oneshot::Sender<Vec<kael_approval::domain::question::Answer>> },
    /// The pending questions were withdrawn by the CLI: take them off the screen.
    QuestionsGone,
    /// The pending approval was withdrawn by the CLI: take it off the screen.
    ApprovalGone,
    /// A yes/no question from a command (`/undo`); the answer goes back on `reply`.
    Confirm { question: String, reply: std_mpsc::Sender<bool> },
    /// A command needs the real terminal (an editor, a pager, a login): give it back and say
    /// so on `ack`; [`FrontMsg::Resume`] follows when the command is done.
    Suspend { ack: std_mpsc::Sender<()> },
    /// The terminal is the front's again.
    Resume,
    /// Clear the screen and the scrollback.
    ClearScreen,
    /// Ring the bell (a long turn is over).
    Bell,
    /// The model took this queued message into the running turn: it no longer waits.
    Steered(String),
    /// An interactive view over the full screen (`/diff`, `/skill`, …); its answer goes back
    /// through the view itself. Inline the front drops it and the command hears nothing.
    View(crate::views::interactive::ViewBox),
    /// A line that a command run beside the turn made for the session: the message written in
    /// `/edit`, the session picked in `/resume`. It goes on as if the person had sent it.
    Submit(String),
    /// The session's name changed (a model named it after its first answer): show it in the
    /// tab and the header. The engine has already saved it with the session.
    SessionTitle(String),
    /// A message of the person's starts a turn with this plan: what changes from here is new.
    PlanBegins(Box<kael_session::domain::work_plan::WorkPlan>),
    /// The plan beside the chat as it is now; one without steps is no plan.
    Plan(Box<kael_session::domain::work_plan::WorkPlan>),
}

/// The full-screen layout is on (set once by the front before the session starts): commands
/// open interactive views only then.
pub static FULL_SCREEN: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The session's end of the channel. Cheap to clone.
#[derive(Debug, Clone)]
pub struct Front(mpsc::UnboundedSender<FrontMsg>);

impl Front {
    /// A front and the receiver the interactive loop reads.
    pub fn channel() -> (Self, mpsc::UnboundedReceiver<FrontMsg>) {
        let (tx, rx) = mpsc::unbounded_channel();
        (Self(tx), rx)
    }

    /// Tell the front; a front that is gone (the program is exiting) hears nothing.
    pub fn send(&self, msg: FrontMsg) {
        let _ = self.0.send(msg);
    }

    /// Ask a yes/no question and wait for the answer. Blocking: the session calls it from its
    /// own task (told to the runtime as blocking), while the front keeps running. A front
    /// that is gone answers no.
    pub fn confirm(&self, question: &str) -> bool {
        let (reply, answer) = std_mpsc::channel();
        self.send(FrontMsg::Confirm { question: question.to_string(), reply });
        block(|| answer.recv().unwrap_or(false))
    }

    /// Open `view` and wait for what the person chose. Blocking, like [`Front::confirm`]; a
    /// front that drops the view (inline, or gone) gives `None`.
    pub fn view<V: crate::views::interactive::Interactive>(&self, view: V) -> Option<V::Out> {
        use crate::views::interactive::{Hosted, ViewBox};
        let (reply, answer) = std_mpsc::channel();
        self.send(FrontMsg::View(ViewBox(Box::new(Hosted::new(view, reply)))));
        block(|| answer.recv().ok())
    }

    /// Run `f` with the real terminal (the front steps aside first and comes back after).
    pub fn with_terminal<T>(&self, f: impl FnOnce() -> T) -> T {
        let (ack, ready) = std_mpsc::channel();
        self.send(FrontMsg::Suspend { ack });
        block(|| {
            let _ = ready.recv();
        });
        let out = f();
        self.send(FrontMsg::Resume);
        out
    }
}

/// Run a blocking wait from code that may be on the async runtime.
fn block<T>(f: impl FnOnce() -> T) -> T {
    let multi_thread = tokio::runtime::Handle::try_current().is_ok_and(|h| h.runtime_flavor() == tokio::runtime::RuntimeFlavor::MultiThread);
    if multi_thread {
        tokio::task::block_in_place(f)
    } else {
        f()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(flavor = "multi_thread")]
    async fn a_confirm_waits_for_the_front_and_a_gone_front_says_no() {
        let (front, mut rx) = Front::channel();
        let answering = tokio::spawn(async move {
            match rx.recv().await {
                Some(FrontMsg::Confirm { question, reply }) => {
                    assert_eq!(question, "Revert 2 files?");
                    let _ = reply.send(true);
                }
                other => panic!("expected a confirm, got {other:?}"),
            }
        });
        assert!(front.confirm("Revert 2 files?"));
        answering.await.expect("the answering task ran");

        let (gone, rx) = Front::channel();
        drop(rx);
        assert!(!gone.confirm("anything?"));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn with_terminal_waits_for_the_front_to_step_aside_and_resumes_after() {
        let (front, mut rx) = Front::channel();
        let steps = tokio::spawn(async move {
            let mut seen = Vec::new();
            while let Some(msg) = rx.recv().await {
                match msg {
                    FrontMsg::Suspend { ack } => {
                        seen.push("suspend");
                        let _ = ack.send(());
                    }
                    FrontMsg::Resume => {
                        seen.push("resume");
                        break;
                    }
                    _ => {}
                }
            }
            seen
        });
        assert_eq!(front.with_terminal(|| 7), 7);
        assert_eq!(steps.await.expect("ran"), vec!["suspend", "resume"]);
    }
}
