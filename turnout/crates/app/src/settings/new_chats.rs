//! The New chats page: what a new chat starts with. These are the choices that a chat keeps for the
//! next one, so the page and the message box change the same thing.

use gpui::{div, prelude::*, Context, Div, Entity, Focusable, Subscription, Window};
use turnout_core::application::{Command, Steer, SteerPart};
use turnout_core::domain::session::{Check, Mode, Pick};
use turnout_core::domain::settings::Setting;
use turnout_core::infrastructure::prefs::standard;

use super::dropdown::Drop;
use super::parts::{buttons, card, choice, group, one_line, padded, row, says, small, failure};
use crate::input::{FieldEvent, TextArea};
use crate::sessions::folder_name;
use crate::theme::{Palette, Type};
use crate::ui::Kind;
use crate::window::Workspace;

/// The field for the person's own check, and what it last had from outside.
pub(crate) struct CheckField {
    field: Entity<TextArea>,
    _events: Subscription,
    from: String,
    /// It had the keyboard in the last frame.
    typing: bool,
}

#[cfg(test)]
impl CheckField {
    pub(super) fn field(&self) -> Entity<TextArea> {
        self.field.clone()
    }
}

/// `words` as they go on in a sentence.
fn lower(words: &str) -> String {
    let mut letters = words.chars();
    letters.next().map(|first| first.to_lowercase().to_string() + letters.as_str()).unwrap_or_default()
}

/// Every part of a [`Steer`].
const PARTS: [SteerPart; 6] =
    [SteerPart::Mode, SteerPart::Model, SteerPart::Effort, SteerPart::Helpers, SteerPart::Reasoning, SteerPart::Check];

/// The person's own check in `check`.
fn own(check: &Check) -> Option<&str> {
    match check {
        Check::Command(command) => Some(command),
        Check::Off | Check::Auto => None,
    }
}

impl Workspace {
    /// What a new chat starts with. Until that is known, which it is a moment after the start, what
    /// the open chat has.
    pub(super) fn for_new_chats(&self) -> Steer {
        self.chats.for_new().cloned().unwrap_or_else(|| self.steer())
    }

    /// Has new chats start with what `change` makes of `part`, also the ones that are open and still
    /// empty.
    pub(super) fn set_for_new_chats(&mut self, part: SteerPart, change: impl FnOnce(&mut Steer), cx: &mut Context<Self>) {
        let was = self.for_new_chats();
        let mut steer = was.clone();
        change(&mut steer);
        if steer == was {
            return;
        }
        self.start_new_with(steer, part, cx);
        cx.notify();
    }

    fn start_new_with(&mut self, steer: Steer, part: SteerPart, cx: &mut Context<Self>) {
        self.chats.know(&self.for_new_chats());
        self.take_steer(steer.clone(), self.chats.keeps(), cx);
        let keeps = self.chats.keep(&steer, part);
        self.host.send(Command::Keep { steer, choice: part, keeps });
    }

    fn reset_new_chats(&mut self, to: Steer, cx: &mut Context<Self>) {
        let was = self.for_new_chats();
        self.remember_own_check(&to.check);
        for part in PARTS {
            let mut next = self.for_new_chats();
            next.take(part, &to);
            if next != self.for_new_chats() {
                self.start_new_with(next, part, cx);
            }
        }
        self.prefs.undo = Some(super::Undo::NewChats { was, now: self.for_new_chats() });
    }

    /// Keeps the person's own check for when it is picked again: `next`, or the one that goes for it.
    fn remember_own_check(&mut self, next: &Check) {
        let kept = self.for_new_chats().check;
        let command = own(next).or_else(|| own(&kept)).map(str::to_owned);
        if let Some(command) = command.filter(|command| self.own_check.as_ref() != Some(command)) {
            // A failure only means that it isn't offered after a restart.
            let aside = crate::settings::file::keep_own_check(&command).ok().flatten();
            self.also_say(aside);
            self.own_check = Some(command);
        }
    }

    fn set_check(&mut self, check: Check, cx: &mut Context<Self>) {
        self.remember_own_check(&check);
        self.prefs.own_check = false;
        if let Some(field) = self.prefs.check.as_mut().filter(|_| own(&check).is_none()) {
            // What was being typed isn't what was picked.
            field.typing = false;
            field.from.clear();
            field.field.update(cx, |area, cx| area.set_text("", cx));
        }
        self.set_for_new_chats(SteerPart::Check, |steer| steer.check = check, cx);
    }

    /// Before a frame of the page: the field has the check that counts, unless one is being typed.
    pub(super) fn check_field_frame(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let kept = self.for_new_chats().check;
        let kept = own(&kept).unwrap_or_default().to_owned();
        if self.prefs.check.is_none() {
            let field = one_line("For example, npm test", cx);
            let events = cx.subscribe_in(&field, window, |this, field, event: &FieldEvent, window, cx| match event {
                FieldEvent::Submit => this.save_check(cx),
                FieldEvent::Escape => {
                    let from = this.prefs.check.as_ref().map(|check| check.from.clone()).unwrap_or_default();
                    this.prefs.own_check = false;
                    field.update(cx, |area, cx| area.set_text(&from, cx));
                    window.focus(&this.focus_handle(cx), cx);
                    cx.notify();
                }
                FieldEvent::Changed => cx.notify(),
                FieldEvent::Files => {}
            });
            self.prefs.check = Some(CheckField { field, _events: events, from: String::new(), typing: false });
        }
        if let Some(check) = self.prefs.check.as_mut().filter(|check| check.from != kept) {
            check.from.clone_from(&kept);
            check.field.update(cx, |area, cx| area.set_text(&kept, cx));
        }
        let typing = self.prefs.check.as_ref().is_some_and(|check| check.field.read(cx).focus_handle(cx).is_focused(window));
        // Cmd-K only borrows the keyboard.
        if !typing && self.palette.is_none() {
            self.leave_check_field(cx);
        }
        if let Some(check) = &mut self.prefs.check {
            check.typing |= typing;
        }
    }

    /// The field was left: what is in it counts, as in every other setting. An empty one is as it
    /// was before.
    pub(super) fn leave_check_field(&mut self, cx: &mut Context<Self>) {
        let Some(check) = self.prefs.check.as_mut().filter(|check| check.typing) else { return };
        check.typing = false;
        let (typed, from) = (check.field.read(cx).text().trim().to_owned(), check.from.clone());
        if typed.is_empty() {
            check.field.update(cx, |area, cx| area.set_text(&from, cx));
            self.prefs.own_check = false;
        } else if typed != from {
            self.set_check(Check::Command(typed), cx);
        }
    }

    /// Enter in the field, or Save. With nothing typed there is no command, so Kael finds one.
    fn save_check(&mut self, cx: &mut Context<Self>) {
        let typed = self.prefs.check.as_ref().map(|check| check.field.read(cx).text().trim().to_owned());
        match typed.unwrap_or_default() {
            nothing if nothing.is_empty() => self.set_check(Check::Auto, cx),
            command => self.set_check(Check::Command(command), cx),
        }
    }

    /// "My command": the one used last, or the field to type one in.
    fn pick_own_check(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if own(&self.for_new_chats().check).is_some() {
            return;
        }
        if let Some(last) = self.own_check.clone() {
            self.set_check(Check::Command(last), cx);
            return;
        }
        self.prefs.own_check = true;
        if let Some(check) = &self.prefs.check {
            window.focus(&check.field.read(cx).focus_handle(cx), cx);
        }
        cx.notify();
    }

    pub(super) fn start_in_row(&self, t: Type, cx: &mut Context<Self>) -> Div {
        let on = self.for_new_chats().mode;
        let modes = Mode::offered(on);
        let bar = modes.iter().map(|mode| choice(mode.label(), *mode == on)).collect();
        let bar = self.choices("start-in", bar, t, cx, move |this, i, _, cx| {
            if let Some(mode) = modes.get(i).copied() {
                this.set_for_new_chats(SteerPart::Mode, |steer| steer.mode = mode, cx);
            }
        });
        let about = match on {
            Mode::Ask => "Asks before every change.",
            Mode::Edit => "Changes files by itself, and asks before some commands.",
            Mode::Plan => "Makes a plan, and changes nothing.",
            Mode::Auto => "Changes files and runs commands without asking. It still asks about files that hold keys or run by themselves.",
        };
        // The project of the open chat has the last word there.
        let limit = self.session.limit.as_ref().filter(|limit| !limit.allows(on));
        let limit = limit.map(|limit| {
            small(format!("Not in {}: {}, so a chat there starts in {}.", folder_name(&self.session.folder), lower(&limit.why()), limit.held(on).label()), t)
                .text_color(Palette::needs_text())
        });
        let words = says(Setting::StartIn.title(), std::iter::once(small(about, t)).chain(limit), t).min_w(t.len(220.0));
        padded(div().flex().flex_wrap().items_center().gap_x(t.len(16.0)).gap_y(t.len(8.0)).child(words).child(bar), t)
    }

    pub(super) fn ai_choice_row(&self, t: Type, cx: &mut Context<Self>) -> Div {
        let pick = self.for_new_chats().pick;
        let control = self.drop_down(Drop::Ai, t, cx);
        let id = match &pick {
            Pick::Auto => return row(Setting::Ai.title(), "Automatic picks the one that fits each message best.", control, t),
            Pick::Provider(id) | Pick::Model { provider: id, .. } => id,
        };
        let about = "Every message of a new chat goes to it.";
        let idle = self.providers.iter().find(|p| p.id == *id).filter(|p| !p.ready || p.off);
        match idle {
            None => row(Setting::Ai.title(), about, control, t),
            Some(p) => {
                let why = failure(format!("{} can't work now: see Models.", p.name), t);
                padded(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(t.len(12.0))
                        .child(says(Setting::Ai.title(), [small(about, t), why], t).min_w(t.len(220.0)))
                        .child(control),
                    t,
                )
            }
        }
    }

    pub(super) fn effort_row(&self, t: Type, cx: &mut Context<Self>) -> Div {
        let control = self.drop_down(Drop::Effort, t, cx);
        row(Setting::Effort.title(), "How long it thinks before it answers.", control, t)
    }

    pub(super) fn helpers_row(&self, t: Type, cx: &mut Context<Self>) -> Div {
        let on = self.for_new_chats().orchestrate;
        let control = self.flip("new-helpers", on, t, cx, |this, on, cx| {
            this.set_for_new_chats(SteerPart::Helpers, |steer| steer.orchestrate = on, cx);
        });
        row(Setting::Helpers.title(), "Splits big work between several AIs. That uses more of your plans.", control, t)
    }

    pub(super) fn reasoning_row(&self, t: Type, cx: &mut Context<Self>) -> Div {
        let on = self.for_new_chats().reasoning;
        let control = self.flip("new-reasoning", on, t, cx, |this, on, cx| {
            this.set_for_new_chats(SteerPart::Reasoning, |steer| steer.reasoning = on, cx);
        });
        row(Setting::Reasoning.title(), "The AI's own notes, over each answer. Claude and Codex are asked for them only while this is on, and an answer can start a little later then.", control, t)
    }

    pub(super) fn check_setting(&self, t: Type, cx: &mut Context<Self>) -> Div {
        let kept = self.for_new_chats().check;
        let mine = own(&kept).is_some() || self.prefs.own_check;
        let bar = vec![
            choice("Off", kept == Check::Off && !mine),
            choice("Auto", kept == Check::Auto && !mine),
            choice("My command", mine),
        ];
        let bar = self.choices("new-check", bar, t, cx, |this, i, window, cx| match i {
            0 => this.set_check(Check::Off, cx),
            1 => this.set_check(Check::Auto, cx),
            _ => this.pick_own_check(window, cx),
        });
        let about = "After a message that changed files. Auto runs the project's own quick check, such as its build or tests.";
        let setting = row(Setting::Check.title(), about, bar, t);
        let Some(check) = self.prefs.check.as_ref().filter(|_| mine) else {
            return setting;
        };
        let typed = check.field.read(cx).text().trim();
        let new = !typed.is_empty() && typed != check.from;
        let save = new.then(|| self.press("save-check", "Save", Kind::Secondary, t, cx, |this, _, cx| this.save_check(cx)));
        div().flex().flex_col().child(setting).child(
            div()
                .flex()
                .items_center()
                .gap(t.len(8.0))
                .px(t.len(14.0))
                .pb(t.len(12.0))
                .child(self.code_field(&check.field, t, cx).flex_1())
                .children(save.map(|save| buttons(t).child(save))),
        )
    }

    pub(super) fn new_chats_page(&self, t: Type, cx: &mut Context<Self>) -> Div {
        let start = [
            (Setting::StartIn, self.start_in_row(t, cx)),
            (Setting::Ai, self.ai_choice_row(t, cx)),
            (Setting::Effort, self.effort_row(t, cx)),
        ];
        let work = [
            (Setting::Helpers, self.helpers_row(t, cx)),
            (Setting::Check, self.check_setting(t, cx)),
            (Setting::Reasoning, self.reasoning_row(t, cx)),
        ];
        let spots = |rows: [(Setting, Div); 3]| rows.map(|(setting, row)| self.spot(setting, row, t));
        let reset = self.reset_button(
            self.for_new_chats() != standard(),
            |this, cx| this.reset_new_chats(standard(), cx),
            t,
            cx,
        );
        div()
            .flex()
            .flex_col()
            .gap(t.len(20.0))
            .child(card(spots(start)))
            .child(group("While it works", None, spots(work), t))
            .children(reset)
    }

    /// Back to `steer`, as it was before a reset.
    pub(super) fn undo_new_chats(&mut self, steer: Steer, cx: &mut Context<Self>) {
        self.reset_new_chats(steer, cx);
        self.prefs.undo = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reset_goes_over_every_part() {
        let other = Steer {
            mode: Mode::Auto,
            pick: Pick::Provider("claude".into()),
            effort: turnout_core::domain::session::Effort::High,
            orchestrate: true,
            reasoning: true,
            check: Check::Command("make".into()),
        };
        let mut steer = other.clone();
        for part in PARTS {
            steer.take(part, &Steer::default());
        }
        assert_eq!(steer, Steer::default());
        assert_ne!(other, Steer::default());
    }
}
