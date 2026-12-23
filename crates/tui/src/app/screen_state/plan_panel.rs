//! The plan beside the chat, kept in view above the box: Ctrl-O goes into it, where a step can
//! be rewritten, added, taken out, ticked and moved; Ctrl-G starts the build. The agent changes
//! the same plan meanwhile, so the person's place in it is a step and never a row number.

use std::sync::Arc;

use kael_session::application::ports::PlanStore;
use kael_session::domain::work_plan::{PersonChange, PlanDiff, PlanStep, StepState, WorkPlan};

use super::*;
use crate::plan_command::{self, PlanCmd};

/// A mode the person only passed on the way to another one stood shorter than this.
const MODE_STANDS: Duration = Duration::from_secs(2);

/// The plan of the open conversation, and what the person does to it.
#[derive(Default)]
pub struct PlanPanel {
    /// Where plans are kept; `None` when this session keeps none.
    pub store: Option<Arc<dyn PlanStore>>,
    /// The plan as last read; without steps there is none.
    pub plan: WorkPlan,
    /// The conversation it is of.
    of: Option<String>,
    /// As it was when the person last sent a message: what is new shows against it.
    before: Option<WorkPlan>,
    /// The person is in the plan, on this step (0 in one without steps).
    selected: Option<u32>,
    typing: Option<Typing>,
    /// The step the person was on is gone and the selected one took its place, which they may
    /// not have seen: the next key that would change it only makes them see.
    slipped: bool,
    /// The step a change that is being made was typed into, with what was typed, in case the
    /// plan refuses it.
    sent: Option<Typing>,
    modes: Modes,
}

/// A step being written in place.
#[derive(Debug, Default)]
pub struct Typing {
    /// The step it rewrites; `None` for a new one, under the selected.
    pub step: Option<u32>,
    pub editor: Editor,
}

/// The mode to go back to from Plan: the last other one the person stayed in.
#[derive(Default)]
struct Modes {
    now: Option<(Mode, Instant)>,
    before_plan: Option<Mode>,
}

impl PlanPanel {
    /// A message of the person's starts a turn with `plan`.
    pub fn begins(&mut self, plan: WorkPlan) {
        self.before = Some(plan.clone());
        self.is_now(plan);
    }

    /// The plan is `plan` now. The selection stays on its step, or goes to the one that took
    /// its place. In another plan none did, so a key meant for the old one changes nothing there.
    /// Words being written into a step that is gone stay, to be added as a step of their own.
    pub fn is_now(&mut self, plan: WorkPlan) {
        if plan == self.plan {
            return;
        }
        let old = std::mem::replace(&mut self.plan, plan);
        let Some(id) = self.selected.filter(|id| self.plan.step(*id).is_none()) else { return };
        let at = old.steps.iter().position(|s| s.id == id).unwrap_or(0);
        if self.typing.is_none() && id != 0 && old.number != self.plan.number {
            return self.leave();
        }
        self.selected = Some(self.plan.steps.get(at).or(self.plan.steps.last()).map_or(0, |s| s.id));
        self.slipped = self.typing.is_none() && id != 0;
        self.typing.take_if(|t| t.step == Some(id) && old.steps.iter().any(|s| s.id == id && s.text == t.editor.text()));
        if let Some(typing) = self.typing.as_mut().filter(|t| t.step == Some(id)) {
            typing.step = None;
        }
    }

    /// Read the plan of `conversation` again. Another conversation's plan is not news.
    pub fn read(&mut self, conversation: Option<&str>) {
        let Some(store) = &self.store else { return };
        let plan = match conversation.map(|c| store.load(c)) {
            Some(Ok(plan)) => plan.unwrap_or_default(),
            Some(Err(_)) if self.is_of(conversation) => return,
            Some(Err(_)) | None => WorkPlan::default(),
        };
        if self.of.as_deref() != conversation {
            self.of = conversation.map(String::from);
            self.before = Some(plan.clone());
            self.leave();
        }
        self.is_now(plan);
    }

    /// Whether the plan read last is of `conversation`.
    pub fn is_of(&self, conversation: Option<&str>) -> bool {
        self.of.as_deref() == conversation
    }

    /// Do what the person asked while the session works; the turn learns of it from the store.
    pub fn change(&self, conversation: Option<&str>, change: &PersonChange) -> Result<WorkPlan, String> {
        let (Some(store), Some(conversation)) = (&self.store, conversation) else { return Err("the plan can change once this turn is over".to_string()) };
        let mut outcome = Ok(());
        let plan = store.change(conversation, &mut |plan| outcome = plan.change_by_person(change));
        outcome?;
        plan.map_err(|e| format!("the plan could not be saved: {e}"))
    }

    /// The person's own change to the plan of `conversation` is done: a step they added is
    /// selected. A first step may have started the conversation.
    pub fn changed(&mut self, conversation: Option<&str>, plan: WorkPlan) {
        self.of = conversation.map(String::from);
        self.sent = None;
        let added = plan.steps.iter().find(|s| self.plan.step(s.id).is_none()).map(|s| s.id);
        self.is_now(plan);
        self.slipped = false;
        if self.selected.is_some() {
            self.selected = added.or(self.selected);
        }
    }

    /// The person's change was refused: what they had typed is theirs to use again.
    pub fn refused(&mut self) {
        let Some(mut sent) = self.sent.take() else { return };
        sent.step = sent.step.filter(|id| self.plan.step(*id).is_some());
        self.typing = Some(sent);
    }

    /// What changed since the person's last message.
    pub fn news(&self) -> PlanDiff {
        self.plan.changes_since(self.before.as_ref())
    }

    /// The step the person is on, while they are in the plan.
    pub fn selected(&self) -> Option<u32> {
        self.selected
    }

    pub fn typing(&self) -> Option<&Typing> {
        self.typing.as_ref()
    }

    pub fn typing_mut(&mut self) -> Option<&mut Typing> {
        self.typing.as_mut()
    }

    fn selected_step(&self) -> Option<&PlanStep> {
        self.plan.step(self.selected?)
    }

    fn leave(&mut self) {
        self.selected = None;
        self.typing = None;
    }

    /// Whether a step is left to build.
    pub fn is_open(&self) -> bool {
        !self.plan.is_empty() && !self.plan.finished()
    }

    /// Note the mode that shows, once a frame.
    pub fn note_mode(&mut self, mode: Mode, now: Instant) {
        match self.modes.now {
            Some((shown, _)) if shown == mode => {}
            Some((shown, since)) => {
                if shown != Mode::Plan && now.saturating_duration_since(since) >= MODE_STANDS {
                    self.modes.before_plan = Some(shown);
                }
                self.modes.now = Some((mode, now));
            }
            None => {
                self.modes.before_plan = Some(mode).filter(|m| *m != Mode::Plan);
                self.modes.now = Some((mode, now));
            }
        }
    }

    /// The mode a build started in `mode` runs in.
    pub fn build_mode(&self, mode: Mode) -> Mode {
        if mode == Mode::Plan { self.modes.before_plan.unwrap_or(Mode::Edit) } else { mode }
    }
}

impl App {
    fn plan_notice(&mut self, text: &str) {
        self.notice = Some((text.to_string(), Instant::now()));
    }

    /// Ctrl-O: go into the plan, on the step at work. Without a plan, write its first step.
    pub(super) fn enter_plan(&mut self, _now: Instant) {
        if self.plan_panel.store.is_none() {
            return self.plan_notice("no plan is kept in this session");
        }
        let panel = &mut self.plan_panel;
        panel.selected = Some(panel.plan.current().or(panel.plan.steps.first()).map_or(0, |s| s.id));
        panel.typing = panel.plan.is_empty().then(Typing::default);
        self.team_focus = None;
    }

    /// Ctrl-G: leave Plan mode and have the agent build what is open.
    pub(super) fn build_plan(&mut self, _now: Instant) -> Vec<Action> {
        if !self.plan_panel.is_open() {
            let why = if self.plan_panel.plan.is_empty() { "there is no plan to build yet" } else { "every step of the plan is done" };
            self.plan_notice(why);
        } else if self.working.is_some() || self.ending {
            self.plan_notice("the build can start once this turn is over");
        } else {
            self.plan_panel.leave();
            return vec![Action::BuildPlan(self.plan_panel.build_mode(self.mode))];
        }
        Vec::new()
    }

    /// `/plan …` typed in the box; `None` when `line` is not this command.
    pub(super) fn plan_command(&mut self, line: &str) -> Option<Vec<Action>> {
        let rest = line.strip_prefix("/plan").filter(|r| r.is_empty() || r.starts_with(char::is_whitespace))?;
        let now = Instant::now();
        let cmd = match plan_command::parse_args(rest) {
            Ok(PlanCmd::Show) if self.plan_panel.plan.is_empty() => {
                self.plan_notice("no plan yet: ask for one, or write its first step with ctrl o");
                return Some(Vec::new());
            }
            Ok(PlanCmd::Show) => {
                self.enter_plan(now);
                return Some(Vec::new());
            }
            Ok(PlanCmd::Build) => return Some(self.build_plan(now)),
            Ok(cmd) => cmd,
            Err(_) => return Some(vec![Action::Explain(line.to_string())]),
        };
        Some(match plan_command::change(&cmd, &self.plan_panel.plan) {
            Ok(change) => change.map(Action::Plan).into_iter().collect(),
            Err(why) => {
                self.plan_notice(&why);
                Vec::new()
            }
        })
    }

    /// A key while the person is in the plan. `None` lets the key through: they are not in it,
    /// or it is a key of the whole screen (Ctrl-C, a page).
    pub(super) fn plan_key(&mut self, k: &KeyEvent) -> Option<Vec<Action>> {
        self.plan_panel.selected?;
        if ctrl(k) && matches!(k.code, KeyCode::Char('o' | 'c')) {
            self.plan_panel.leave();
            return Some(Vec::new());
        }
        if self.plan_panel.typing.is_some() {
            return Some(self.plan_typing_key(k));
        }
        if ctrl(k) || matches!(k.code, KeyCode::PageUp | KeyCode::PageDown | KeyCode::BackTab) {
            return None;
        }
        Some(self.plan_list_key(k))
    }

    fn plan_list_key(&mut self, k: &KeyEvent) -> Vec<Action> {
        let shift = k.modifiers.contains(KeyModifiers::SHIFT);
        let panel = &mut self.plan_panel;
        let step = panel.selected_step().map(|s| (s.id, s.state, s.text.clone()));
        if std::mem::take(&mut panel.slipped) && step.is_some() && !matches!(k.code, KeyCode::Esc | KeyCode::Up | KeyCode::Down | KeyCode::Home | KeyCode::End | KeyCode::Char('k' | 'j' | 'a')) {
            self.plan_notice("the agent took that step out; this is the one after it");
            return Vec::new();
        }
        let toggled = |to: StepState, now: StepState| if now == to { StepState::Todo } else { to };
        let change = match (k.code, step) {
            (KeyCode::Esc, _) => {
                panel.leave();
                None
            }
            (KeyCode::Char('a'), _) => {
                panel.typing = Some(Typing::default());
                None
            }
            (_, None) => None,
            (KeyCode::Up, Some((id, ..))) if shift => Some(PersonChange::Move { id, up: true }),
            (KeyCode::Down, Some((id, ..))) if shift => Some(PersonChange::Move { id, up: false }),
            (KeyCode::Char('K'), Some((id, ..))) => Some(PersonChange::Move { id, up: true }),
            (KeyCode::Char('J'), Some((id, ..))) => Some(PersonChange::Move { id, up: false }),
            (KeyCode::Up | KeyCode::Char('k'), Some((id, ..))) => panel.go(id, -1),
            (KeyCode::Down | KeyCode::Char('j'), Some((id, ..))) => panel.go(id, 1),
            (KeyCode::Home, Some((id, ..))) => panel.go(id, isize::MIN),
            (KeyCode::End, Some((id, ..))) => panel.go(id, isize::MAX),
            (KeyCode::Enter | KeyCode::Char('e'), Some((id, _, text))) => {
                let mut typing = Typing { step: Some(id), ..Typing::default() };
                typing.editor.set(&text);
                panel.typing = Some(typing);
                None
            }
            (KeyCode::Char('d') | KeyCode::Delete | KeyCode::Backspace, Some((id, ..))) => Some(PersonChange::Remove(id)),
            (KeyCode::Char(' '), Some((id, state, _))) => Some(PersonChange::Set { id, state: toggled(StepState::Done, state) }),
            (KeyCode::Char('s'), Some((id, state, _))) => Some(PersonChange::Set { id, state: toggled(StepState::Skipped, state) }),
            _ => None,
        };
        change.map(Action::Plan).into_iter().collect()
    }

    fn plan_typing_key(&mut self, k: &KeyEvent) -> Vec<Action> {
        let panel = &mut self.plan_panel;
        let Some(typing) = panel.typing.as_mut() else { return Vec::new() };
        match k.code {
            KeyCode::Esc => {
                panel.typing = None;
                if panel.plan.is_empty() {
                    panel.leave();
                }
            }
            KeyCode::Enter => return panel.typed().map(Action::Plan).into_iter().collect(),
            KeyCode::Char('u') if ctrl(k) => typing.editor.kill_to_start(),
            KeyCode::Char('w') if ctrl(k) => typing.editor.delete_word_back(),
            KeyCode::Char('a') if ctrl(k) => typing.editor.home(),
            KeyCode::Char('e') if ctrl(k) => typing.editor.end(),
            KeyCode::Char('k') if ctrl(k) => typing.editor.kill_to_end(),
            KeyCode::Char(c) if !ctrl(k) && !alt(k) && !c.is_control() => typing.editor.insert_char(c),
            KeyCode::Backspace if ctrl(k) || alt(k) => typing.editor.delete_word_back(),
            KeyCode::Backspace => typing.editor.backspace(),
            KeyCode::Delete => typing.editor.delete(),
            KeyCode::Left if ctrl(k) || alt(k) => typing.editor.word_left(),
            KeyCode::Right if ctrl(k) || alt(k) => typing.editor.word_right(),
            KeyCode::Left => typing.editor.left(),
            KeyCode::Right => typing.editor.right(),
            KeyCode::Home => typing.editor.home(),
            KeyCode::End => typing.editor.end(),
            _ => {}
        }
        Vec::new()
    }
}

impl PlanPanel {
    /// Select the step `by` rows from `id`, as far as there are steps.
    fn go(&mut self, id: u32, by: isize) -> Option<PersonChange> {
        let at = self.plan.steps.iter().position(|s| s.id == id)?;
        let to = at.saturating_add_signed(by).min(self.plan.steps.len() - 1);
        self.selected = Some(self.plan.steps[to].id);
        None
    }

    /// Enter: what was typed becomes the step. After a new one the next can be typed at once;
    /// an empty line ends that.
    fn typed(&mut self) -> Option<PersonChange> {
        let typing = self.typing.take()?;
        let text = typing.editor.text().trim().to_string();
        if text.is_empty() {
            if self.plan.is_empty() {
                self.leave();
            }
            return None;
        }
        let change = match typing.step {
            Some(id) => PersonChange::Edit { id, text: self.plan.step(id).filter(|s| s.text != text).map(|_| text)? },
            None => {
                self.typing = Some(Typing::default());
                PersonChange::Add { after: self.selected.filter(|id| *id != 0), text }
            }
        };
        self.sent = Some(typing);
        Some(change)
    }
}
