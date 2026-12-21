//! Deliver the model's questions (`AskUserQuestion`) to the full-screen UI.

use super::*;
use kael_approval::domain::question::{Answer, QuestionRequest};
use kael_turn::application::ports::QuestionReply;

impl Console {
    /// Whether the model's questions can be shown: only the full-screen UI has a card for them.
    pub fn can_question(&self) -> bool {
        self.lock().front.is_some()
    }

    pub(super) fn put_questions(&self, req: &QuestionRequest) -> QuestionReply {
        let front = self.front().filter(|_| !req.questions.is_empty());
        let Some(front) = front else {
            return Box::pin(std::future::ready(vec![if req.questions.is_empty() { Answer::Declined } else { Answer::NobodyThere }]));
        };
        let (reply, answers) = tokio::sync::oneshot::channel();
        self.lock().asking = Some(0);
        front.send(FrontMsg::Questions { request: req.clone(), reply });
        let console = self.clone();
        Box::pin(async move {
            let answers = answers.await.unwrap_or_else(|_| vec![Answer::Cancelled]);
            console.lock().asking = None;
            answers
        })
    }
}
