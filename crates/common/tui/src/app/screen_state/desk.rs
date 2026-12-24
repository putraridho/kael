//! Kael's own questions about grilling: whether to grill risky work, and what to do with work
//! two workers cannot agree on. They outlive the turn they came from, so the workers go on and
//! only a merge waits for the answer.
//!
//! Nobody asked for them just now, so they never come between the person and their message: the
//! card stands in the box's place only while the box is empty and has the keyboard, and what is
//! typed goes to the box.
//! Only Enter answers: Esc stops what runs, as everywhere. It gives way to every other card.

use kael_approval::domain::question::{Answer, Question, QuestionOption, QuestionRequest};
use kael_orchestration::domain::grilling::{Stuck, StuckAnswer};
use kael_turn::domain::team_choice::GrillQuestion;

use super::*;
use crate::views::agent_view::Layout;

/// How many problems a card names; the builder's steps have all of them.
const PROBLEMS_SHOWN: usize = 4;
/// How many parts of the work a card names, and how much of each.
const PARTS_SHOWN: usize = 3;
const PART_CHARS: usize = 60;
/// How much of one problem a card shows.
const PROBLEM_CHARS: usize = 220;

/// What one card is about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeskAsk {
    Grill(GrillQuestion),
    Stuck(Stuck),
}

/// The person's answer to whether to grill.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GrillChoice {
    Once,
    Always,
    Skip,
}

/// What the person answered, for the loop to leave on the workers' desk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeskAnswer {
    Grill(GrillQuestion, GrillChoice),
    Stuck(Stuck, StuckAnswer),
}

/// The questions of the conversation on screen.
#[derive(Debug, Default)]
pub struct Desk {
    /// The conversation all this was read of. Once another one is on screen, none of it is asked.
    pub of: Option<String>,
    /// Whether to grill, not answered yet, oldest first, as last read.
    pub grills: Vec<GrillQuestion>,
    /// Work out of rounds, as last read.
    pub stuck: Vec<Stuck>,
    /// What grillings came to, not printed yet.
    pub news: Vec<String>,
    /// The person answered "always" on a card: work handed out before that, whose question comes
    /// up later, is grilled without asking too, for as long as that is the setting.
    pub always: bool,
    card: Option<Card>,
}

#[derive(Debug)]
struct Card {
    about: DeskAsk,
    asking: Asking,
    answers: oneshot::Receiver<Vec<Answer>>,
    /// It was on screen when last looked at.
    up: bool,
    /// The number typed last, and the choice it moved away from: it is the start of a message when
    /// text follows it, and then moved nothing.
    number: Option<(char, usize)>,
}

const ONCE: &str = "once";
const ALWAYS: &str = "always";
const SKIP: &str = "skip";

fn option(value: &str, label: &str, description: &str) -> QuestionOption {
    QuestionOption { value: value.into(), label: label.into(), description: description.into() }
}

fn grill_question(q: &GrillQuestion) -> Question {
    let low = if q.plans_low() { "\nYour plans are nearly used up, and grilling uses more of them." } else { "" };
    let more = if q.parts.len() > PARTS_SHOWN { format!(" and {} more", q.parts.len() - PARTS_SHOWN) } else { String::new() };
    let parts = q.parts.iter().take(PARTS_SHOWN).map(|part| part.chars().take(PART_CHARS).collect::<String>()).collect::<Vec<_>>().join(", ");
    let about = if parts.is_empty() { "This job looks risky.".into() } else { format!("This job looks risky: {parts}{more}.") };
    Question {
        id: q.key.clone(),
        header: "Grill this work?".into(),
        text: format!("{about}\nShould another worker grill the code before it merges?{low}\nThe work goes on meanwhile. Only the merge waits for your answer."),
        options: vec![
            option(ONCE, "Grill it this time", "Another worker looks for problems, and they are fixed before anything merges."),
            option(ALWAYS, "Always grill risky work", "Kael stops asking. You can change it in /settings."),
            option(SKIP, "Skip it", "The code merges the usual way, with no extra check."),
        ],
        multi_select: false,
        allow_other: false,
    }
}

fn stuck_question(s: &Stuck) -> Question {
    let part = if s.part.is_empty() { String::new() } else { format!(" ({})", s.part) };
    let times = if s.rounds == 1 { "once".into() } else { format!("{} times", s.rounds) };
    let mut lines = vec![format!("{} grilled {}'s work{part} {times} and says this is still wrong:", s.reviewer, s.builder)];
    lines.extend(s.wrong.iter().take(PROBLEMS_SHOWN).map(|p| {
        let one = p.split_whitespace().collect::<Vec<_>>().join(" ");
        let cut: String = one.chars().take(PROBLEM_CHARS).collect();
        if cut.len() < one.len() { format!("- {cut}…") } else { format!("- {cut}") }
    }));
    if s.wrong.len() > PROBLEMS_SHOWN {
        lines.push(format!("… and {} more, in /worker {}", s.wrong.len() - PROBLEMS_SHOWN, s.builder));
    }
    Question {
        id: s.worker_id.clone(),
        header: format!("{} and {} do not agree", s.reviewer, s.builder),
        text: lines.join("\n"),
        options: vec![
            option(StuckAnswer::KeepFixing.word(), "Keep fixing", &format!("They go on for up to {} more rounds.", kael_orchestration::domain::grilling::MAX_ROUNDS)),
            option(StuckAnswer::MergeAnyway.word(), "Merge it anyway", &match s.wrong.len() {
                1 => "The problem above stays in the code.".to_string(),
                all => format!("All {all} problems stay in the code."),
            }),
            option(StuckAnswer::Drop.word(), "Drop it", &format!("None of {}'s changes are kept.", s.builder)),
        ],
        multi_select: false,
        allow_other: false,
    }
}

fn question_about(about: &DeskAsk) -> Question {
    match about {
        DeskAsk::Grill(q) => grill_question(q),
        DeskAsk::Stuck(s) => stuck_question(s),
    }
}

impl DeskAsk {
    /// Whether the two put the same question, whatever more is known about it now.
    fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Grill(a), Self::Grill(b)) => a.key == b.key,
            (Self::Stuck(a), Self::Stuck(b)) => a == b,
            _ => false,
        }
    }
}

impl Card {
    fn new(about: DeskAsk, now: Instant) -> Self {
        let question = question_about(&about);
        let (reply, answers) = oneshot::channel();
        let request = QuestionRequest { id: question.id.clone(), questions: vec![question], input: Default::default() };
        Self { about, asking: Asking::new(request, reply, now).confirmed_with_enter(), answers, up: false, number: None }
    }

    /// What the person picked.
    fn answer(mut self) -> DeskAnswer {
        let picked = match self.answers.try_recv() {
            Ok(answers) => match answers.into_iter().next() {
                Some(Answer::Picked { labels, .. }) => labels.into_iter().next(),
                _ => None,
            },
            Err(_) => None,
        };
        match self.about {
            DeskAsk::Grill(q) => {
                let choice = match picked.as_deref() {
                    Some(ONCE) => GrillChoice::Once,
                    Some(ALWAYS) => GrillChoice::Always,
                    _ => GrillChoice::Skip,
                };
                DeskAnswer::Grill(q, choice)
            }
            DeskAsk::Stuck(s) => {
                let answer = picked.and_then(|word| StuckAnswer::parse(&word)).unwrap_or(StuckAnswer::AskPlanner);
                DeskAnswer::Stuck(s, answer)
            }
        }
    }
}

impl App {
    /// The keys of the questions whether to grill that this conversation's person is asked now.
    pub fn grill_keys(&self) -> Vec<&str> {
        self.desk.grills.iter().filter(|_| self.desk.of == self.conversation).map(|q| q.key.as_str()).collect()
    }

    /// The question to put to the person now: finished work that waits for them, then whether to
    /// grill work that is still being made.
    fn desk_asks(&self) -> Option<DeskAsk> {
        if self.desk.of.is_none() || self.desk.of != self.conversation {
            return None;
        }
        let stuck = self.desk.stuck.first().cloned().map(DeskAsk::Stuck);
        stuck.or_else(|| self.desk.grills.first().cloned().map(DeskAsk::Grill))
    }

    /// Bring the card up to date with what there is to ask. A new one waits until the box is empty.
    pub fn lay_out_desk(&mut self, now: Instant) {
        let asks = self.desk_asks();
        let now_asked = |about: &DeskAsk| match about {
            DeskAsk::Grill(q) => self.desk.grills.iter().filter(|_| asks.is_some()).cloned().map(DeskAsk::Grill).find(|new| new.same(&DeskAsk::Grill(q.clone()))),
            DeskAsk::Stuck(s) => self.desk.stuck.iter().filter(|_| asks.is_some()).any(|now| now == s).then(|| about.clone()),
        };
        let kept = self.desk.card.as_ref().and_then(|card| now_asked(&card.about));
        match (self.desk.card.as_mut(), kept) {
            (Some(card), Some(about)) if card.about != about => {
                card.asking.request.questions = vec![question_about(&about)];
                card.about = about;
            }
            (_, None) => self.desk.card = None,
            _ => {}
        }
        if self.desk.card.is_none() && self.editor.is_empty() && !self.command_over_card && !self.in_a_list() {
            self.desk.card = asks.map(|about| Card::new(about, now));
        }
        let up = !self.other_card_up() && !self.box_is_used();
        if let Some(card) = self.desk.card.as_mut() {
            if up && !card.up {
                card.asking.shown_at = now;
                card.asking.cursor = 0;
                card.number = None;
            }
            card.up = up;
        }
    }

    fn other_card_up(&self) -> bool {
        self.approval.is_some() || self.elicitation.is_some() || self.asking.is_some() || self.confirm.is_some()
    }

    /// The person types elsewhere: a message in the box (a command typed over the card is not
    /// one), or in the plan, the list of workers or the list of agents.
    fn box_is_used(&self) -> bool {
        (!self.editor.is_empty() && !self.command_over_card) || self.in_a_list()
    }

    /// Another part of the screen has the keyboard.
    pub fn in_a_list(&self) -> bool {
        let lists_agents = self.agent_view.as_ref().is_some_and(|view| !matches!(view.layout, Layout::SplitChat | Layout::Chat));
        self.plan_panel.selected().is_some() || self.team_selected().is_some() || lists_agents
    }

    /// The card to draw in the box's place; `None` while another card or a message has it.
    pub fn desk_card(&self) -> Option<&Asking> {
        self.desk.card.as_ref().filter(|_| !self.other_card_up() && !self.box_is_used()).map(|card| &card.asking)
    }

    /// A question waits behind the message the person is writing.
    pub fn desk_waits(&self) -> bool {
        self.desk_card().is_none() && self.desk_asks().is_some()
    }

    /// One line about what the card asks, for the bell's hook.
    pub fn desk_summary(&self) -> Option<(String, String)> {
        let card = self.desk.card.as_ref()?;
        Some(match &card.about {
            DeskAsk::Grill(q) => (q.key.clone(), "Kael asks whether to grill risky work".into()),
            DeskAsk::Stuck(s) => (format!("{} {}", s.worker_id, s.rounds), format!("Kael asks what to do with {}'s work", s.builder)),
        })
    }

    /// The person was away from the card for a moment (a command typed over it): give it its
    /// grace again.
    pub(super) fn desk_card_is_back(&mut self, now: Instant) {
        if let Some(card) = self.desk.card.as_mut() {
            card.asking.shown_at = now;
        }
    }

    /// The number typed over the card just now, as the start of the text that follows it.
    pub(super) fn number_into_box(&mut self) {
        let Some(card) = self.desk.card.as_mut() else { return };
        if let Some((number, before)) = card.number.take() {
            card.asking.cursor = before;
            self.editor.insert_char(number);
        }
    }

    /// A key on the card. `None` when it is not the card's: a shortcut goes where it always does,
    /// and text goes to the box, with the number typed just before it.
    pub(super) fn desk_key(&mut self, key: &KeyEvent, now: Instant) -> Option<Vec<Action>> {
        self.desk_card()?;
        if self.worker_view.is_some() && matches!(key.code, KeyCode::Left | KeyCode::Right) {
            return None;
        }
        if ctrl(key) || alt(key) || matches!(key.code, KeyCode::BackTab | KeyCode::Esc) || matches!(key.code, KeyCode::PageUp | KeyCode::PageDown) {
            return None;
        }
        let card = self.desk.card.as_mut()?;
        if let KeyCode::Char(c) = key.code {
            let row = c.to_digit(10).and_then(|n| (n as usize).checked_sub(1)).filter(|row| *row < card.asking.other_row());
            return match (row, card.number.take()) {
                (Some(row), None) => {
                    card.number = Some((c, card.asking.cursor));
                    card.asking.cursor = row;
                    Some(Vec::new())
                }
                (None, None) if c == ' ' => Some(Vec::new()),
                (_, number) => {
                    card.number = number;
                    self.number_into_box();
                    None
                }
            };
        }
        card.number = None;
        if !card.up || now.saturating_duration_since(card.asking.shown_at) < CARD_GRACE || !card.asking.settles(key) {
            return Some(Vec::new());
        }
        let answer = self.desk.card.take()?.answer();
        match &answer {
            DeskAnswer::Grill(_, GrillChoice::Always) => {
                self.desk.grills.clear();
                self.desk.always = true;
            }
            DeskAnswer::Grill(q, _) => self.desk.grills.retain(|other| other.key != q.key),
            DeskAnswer::Stuck(s, _) => self.desk.stuck.retain(|other| other != s),
        }
        Some(vec![Action::Desk(answer)])
    }
}
