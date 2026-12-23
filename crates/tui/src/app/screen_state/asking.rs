//! The model's questions: one card per question, in order. Never
//! touches the message box, the queue or permission rules.
//!
//! A single choice is picked with its number or with the arrows and Enter. A multiple choice
//! toggles rows with Space (or their number) and Enter sends them. The last row is "Other":
//! it takes free text. Esc declines every question.

use super::*;
use kael_approval::domain::question::{Answer, Question, QuestionRequest};

#[derive(Debug)]
pub struct Asking {
    pub request: QuestionRequest,
    reply: Option<oneshot::Sender<Vec<Answer>>>,
    /// The question on screen.
    pub at: usize,
    answers: Vec<Answer>,
    /// The highlighted row: an option, or "Other" after the last option.
    pub cursor: usize,
    /// Which options a multiple choice has toggled on.
    pub picked: Vec<bool>,
    /// The "Other" text typed so far for this question; empty when none.
    pub other: String,
    /// Typing the "Other" text now.
    pub typing: bool,
    pub editor: Editor,
    /// Only Enter picks: a number moves to its row, and any other text is a message.
    pub enter_only: bool,
    pub(super) shown_at: Instant,
}

impl Asking {
    pub(super) fn new(request: QuestionRequest, reply: oneshot::Sender<Vec<Answer>>, now: Instant) -> Self {
        let mut asking = Self { request, reply: Some(reply), at: 0, answers: Vec::new(), cursor: 0, picked: Vec::new(), other: String::new(), typing: false, editor: Editor::default(), enter_only: false, shown_at: now };
        asking.start_question();
        asking
    }

    pub(super) fn confirmed_with_enter(self) -> Self {
        Self { enter_only: true, ..self }
    }

    /// Take a key that is meant for the list of choices. True when it ends the questions.
    pub(super) fn settles(&mut self, key: &KeyEvent) -> bool {
        self.list_key(key)
    }

    /// When the card first appeared.
    pub fn shown_at(&self) -> Instant {
        self.shown_at
    }

    pub(super) fn withdrawn(&self) -> bool {
        self.reply.as_ref().is_none_or(oneshot::Sender::is_closed)
    }

    /// The question on screen.
    pub fn question(&self) -> &Question {
        &self.request.questions[self.at.min(self.request.questions.len() - 1)]
    }

    /// The row of "Other": after the last option.
    pub fn other_row(&self) -> usize {
        self.question().options.len()
    }

    fn rows(&self) -> usize {
        self.other_row() + usize::from(self.question().allow_other)
    }

    /// Whether row `i` is on: a toggled option, or "Other" with text.
    pub fn is_on(&self, i: usize) -> bool {
        if i == self.other_row() { !self.other.is_empty() } else { self.picked.get(i).copied().unwrap_or(false) }
    }

    fn start_question(&mut self) {
        self.cursor = 0;
        self.picked = vec![false; self.question().options.len()];
        self.other.clear();
        self.typing = false;
        self.editor.set("");
    }

    fn finish(&mut self, answers: Vec<Answer>) {
        if let Some(reply) = self.reply.take() {
            let _ = reply.send(answers);
        }
    }

    /// The answer to the question on screen, then the next question, or all of them.
    /// True when there are no more questions.
    fn answered(&mut self, answer: Answer) -> bool {
        self.answers.push(answer);
        self.at += 1;
        if self.at >= self.request.questions.len() {
            let answers = std::mem::take(&mut self.answers);
            self.finish(answers);
            return true;
        }
        self.start_question();
        false
    }

    /// The labels toggled on, in the order of the options, and the "Other" text.
    fn picks(&self) -> Answer {
        let labels = self.question().options.iter().zip(&self.picked).filter(|(_, on)| **on).map(|(o, _)| o.value.clone()).collect();
        Answer::Picked { labels, other: Some(self.other.clone()).filter(|t| !t.is_empty()) }
    }

    /// Row `i` was pressed (its number, Space, or Enter on a single choice). True when the
    /// questions are over.
    fn press(&mut self, i: usize) -> bool {
        self.cursor = i;
        if i == self.other_row() {
            if self.question().multi_select && !self.other.is_empty() {
                self.other.clear(); // toggled off
            } else {
                self.typing = true;
                self.editor.set(&self.other);
            }
            return false;
        }
        if self.question().multi_select {
            self.picked[i] = !self.picked[i];
            return false;
        }
        let label = self.question().options[i].value.clone();
        self.answered(Answer::label(&label))
    }

    /// Enter on a multiple choice: send what is on. Nothing on yet: nothing happens, except
    /// that Enter on "Other" starts typing.
    fn confirm(&mut self) -> bool {
        let answer = self.picks();
        if matches!(&answer, Answer::Picked { labels, other } if labels.is_empty() && other.is_none()) {
            if self.cursor == self.other_row() {
                self.typing = true;
                self.editor.set(&self.other);
            }
            return false;
        }
        self.answered(answer)
    }

    /// Enter while typing "Other": keep the text (a multiple choice goes on toggling) or answer.
    fn commit_other(&mut self) -> bool {
        let text = self.editor.text().trim().to_string();
        self.typing = false;
        self.other = text;
        if self.other.is_empty() || self.question().multi_select {
            return false;
        }
        let text = self.other.clone();
        self.answered(Answer::other(&text))
    }

    fn typing_key(&mut self, key: &KeyEvent) -> bool {
        match key.code {
            KeyCode::Esc => self.typing = false,
            KeyCode::Enter => return self.commit_other(),
            KeyCode::Char(c) if !key.modifiers.intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) && !c.is_control() => self.editor.insert_char(c),
            KeyCode::Backspace => self.editor.backspace(),
            KeyCode::Delete => self.editor.delete(),
            KeyCode::Left => self.editor.left(),
            KeyCode::Right => self.editor.right(),
            KeyCode::Home => self.editor.home(),
            KeyCode::End => self.editor.end(),
            _ => {}
        }
        false
    }

    fn list_key(&mut self, key: &KeyEvent) -> bool {
        let rows = self.rows();
        match key.code {
            KeyCode::Up | KeyCode::BackTab => self.cursor = (self.cursor + rows - 1) % rows,
            KeyCode::Down | KeyCode::Tab => self.cursor = (self.cursor + 1) % rows,
            KeyCode::Char(d @ '1'..='9') => {
                let i = d as usize - '1' as usize;
                if i < rows {
                    return self.press(i);
                }
            }
            KeyCode::Char(' ') => return self.press(self.cursor),
            KeyCode::Enter if self.question().multi_select => return self.confirm(),
            KeyCode::Enter => return self.press(self.cursor),
            _ => {}
        }
        false
    }

    /// Declined: every question is skipped.
    fn decline(&mut self) {
        self.finish(vec![Answer::Declined]);
    }
}

impl App {
    pub(super) fn asking_key(&mut self, key: KeyEvent, now: Instant) -> Vec<Action> {
        let Some(a) = self.asking.as_mut() else { return Vec::new() };
        let stop = key.code == KeyCode::Char('c') && ctrl(&key);
        if !stop && now.saturating_duration_since(a.shown_at) < CARD_GRACE {
            return Vec::new();
        }
        let over = if stop || (key.code == KeyCode::Esc && !a.typing) {
            if stop { a.finish(vec![Answer::Cancelled]); } else { a.decline(); }
            true
        } else if a.typing {
            a.typing_key(&key)
        } else {
            a.list_key(&key)
        };
        if over {
            self.asking = None;
        }
        if stop { self.stop_once().into_iter().collect() } else { Vec::new() }
    }
}
