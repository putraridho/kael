//! The Models page: every AI, whether it can work, its switch and its key, and whether a message
//! may cost money once the plans run out.

use std::sync::Arc;

use gpui::{div, prelude::*, Context, Div, Entity, Focusable, FontWeight, Subscription, Window};
use turnout_core::application::{KeyOf, KeysPort, Provider, SpendingPort};
use turnout_core::domain::settings::{Page, Setting};
use turnout_core::infrastructure::engine::now_ms;

use super::parts::{buttons, failure, group, one_line, padded, row, says, small};
use super::read::Read;
use crate::conversation::state_words;
use crate::input::{FieldEvent, TextArea};
use crate::theme::{Palette, Type};
use crate::ui::{Button, Kind};
use crate::window::Workspace;

/// The list of AIs, for the ids of what is in it.
const LIST: &str = "settings-ais";

/// The keys, and the one that is being typed.
pub(crate) struct KeysView {
    pub(crate) files: Arc<dyn KeysPort + Send + Sync>,
    pub(super) all: Read<Vec<KeyOf>>,
    editing: Option<KeyEdit>,
}

struct KeyEdit {
    /// The id of the AI.
    of: String,
    field: Entity<TextArea>,
    _events: Subscription,
    /// Why the key isn't kept, or gone.
    failed: Option<String>,
    at_work: bool,
}

/// Whether a message may cost money.
pub(crate) struct SpendingView {
    pub(crate) file: Arc<dyn SpendingPort + Send + Sync>,
    pub(super) paid: Read<Result<bool, String>>,
    failed: Option<String>,
    /// What it is to be, while that is written.
    wants: Option<bool>,
}

impl SpendingView {
    pub(super) fn forget_failure(&mut self) {
        self.failed = None;
    }
}

/// A test's window reads none of the files of who runs it, but those the test gives it.
#[cfg(test)]
mod none {
    use super::*;

    pub(super) struct Nothing;

    impl KeysPort for Nothing {
        fn keys(&self) -> Vec<KeyOf> {
            Vec::new()
        }

        fn keep(&self, _: &str, _: &str) -> Result<(), String> {
            Err("a test keeps none".into())
        }

        fn forget(&self, _: &str) -> Result<(), String> {
            Err("a test keeps none".into())
        }
    }

    impl SpendingPort for Nothing {
        fn paid(&self) -> Result<bool, String> {
            Ok(false)
        }

        fn set_paid(&self, _: bool) -> Result<(), String> {
            Err("a test keeps none".into())
        }
    }
}

impl Default for KeysView {
    fn default() -> Self {
        #[cfg(test)]
        let files = Arc::new(none::Nothing);
        #[cfg(not(test))]
        let files = Arc::new(turnout_core::infrastructure::keys::KeyFile::of_this_person());
        Self { files, all: Read::default(), editing: None }
    }
}

impl Default for SpendingView {
    fn default() -> Self {
        #[cfg(test)]
        let file = Arc::new(none::Nothing);
        #[cfg(not(test))]
        let file = Arc::new(turnout_core::infrastructure::spending::SpendingFile::of_this_person());
        Self { file, paid: Read::default(), failed: None, wants: None }
    }
}

impl KeysView {
    fn of(&self, id: &str) -> Option<&KeyOf> {
        self.all.get()?.iter().find(|key| key.provider == id)
    }

    /// Nothing of a key that was being typed stays.
    pub(super) fn shut(&mut self) {
        self.editing = None;
    }

    #[cfg(test)]
    pub(crate) fn typing(&self) -> Option<&Entity<TextArea>> {
        self.editing.as_ref().map(|edit| &edit.field)
    }

    #[cfg(test)]
    pub(crate) fn failed(&self) -> Option<&str> {
        self.editing.as_ref()?.failed.as_deref()
    }
}

/// The key of an AI, in the words after its state.
fn key_words(key: &KeyOf) -> Option<String> {
    let ending = key.ending.as_deref()?;
    let whose = if key.from_shell { "Your shell's key" } else { "Key" };
    Some(if ending.is_empty() { whose.to_owned() } else { format!("{whose} ending in {ending}") })
}

/// What keeps every AI from working, when none can.
pub(crate) fn none_works(all: &[Provider]) -> bool {
    !all.is_empty() && !all.iter().any(|p| p.ready && !p.off)
}

impl Workspace {
    pub(super) fn read_keys(&mut self, cx: &mut Context<Self>) {
        let files = self.prefs.keys.files.clone();
        Read::ask(|w| &mut w.prefs.keys.all, move || files.keys(), self, cx);
    }

    pub(super) fn read_spending(&mut self, cx: &mut Context<Self>) {
        let file = self.prefs.spending.file.clone();
        Read::ask(|w| &mut w.prefs.spending.paid, move || file.paid(), self, cx);
    }

    /// Opens the field for the key of the AI `id`, or shuts it.
    pub(crate) fn edit_key(&mut self, id: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.prefs.keys.editing.take().is_some_and(|edit| edit.of == id) {
            return;
        }
        let field = one_line("Paste the key", cx);
        field.update(cx, |area, cx| area.set_secret(cx));
        let events = cx.subscribe_in(&field, window, |this, _, event: &FieldEvent, window, cx| match event {
            FieldEvent::Submit => this.save_key(cx),
            FieldEvent::Escape => this.shut_key(window, cx),
            FieldEvent::Changed => {
                if let Some(edit) = &mut this.prefs.keys.editing {
                    edit.failed = None;
                }
                cx.notify();
            }
            FieldEvent::Files => {}
        });
        // The shell's key can't be changed here: a note says so, and there is no field.
        if self.prefs.keys.of(&id).is_none_or(|key| !key.from_shell) {
            window.focus(&field.read(cx).focus_handle(cx), cx);
        }
        self.prefs.keys.editing = Some(KeyEdit { of: id, field, _events: events, failed: None, at_work: false });
        self.reveal_focused(window, cx);
    }

    /// Whether a key's field, or the note in its place, is open.
    pub(crate) fn editing_key(&self) -> bool {
        self.settings_page == Page::Models && self.prefs.keys.editing.is_some()
    }

    pub(crate) fn shut_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.prefs.keys.shut();
        window.focus(&self.focus_handle(cx), cx);
        cx.notify();
    }

    fn save_key(&mut self, cx: &mut Context<Self>) {
        let Some(edit) = &self.prefs.keys.editing else { return };
        let key = edit.field.read(cx).text().to_owned();
        self.change_key(move |files, of| files.keep(of, &key), cx);
    }

    /// Does `change` to the key that is being edited, then asks the AIs again.
    fn change_key(
        &mut self,
        change: impl FnOnce(&dyn KeysPort, &str) -> Result<(), String> + Send + 'static,
        cx: &mut Context<Self>,
    ) {
        let files = self.prefs.keys.files.clone();
        let Some(edit) = self.prefs.keys.editing.as_mut().filter(|edit| !edit.at_work) else { return };
        (edit.at_work, edit.failed) = (true, None);
        let (of, field) = (edit.of.clone(), edit.field.entity_id());
        let done = cx.background_executor().spawn(async move { change(&*files, &of) });
        cx.spawn(async move |this, cx| {
            let done = done.await;
            this.update(cx, |this, cx| {
                let same = this.prefs.keys.editing.as_mut().filter(|edit| edit.field.entity_id() == field);
                match (done, same) {
                    (Err(why), Some(edit)) => (edit.at_work, edit.failed) = (false, Some(why)),
                    (Err(why), None) => this.notice = Some(format!("The key wasn't changed: {why}.")),
                    (Ok(()), same) => {
                        if same.is_some() {
                            this.prefs.keys.shut();
                        }
                        // Also when they are being asked: that may have begun with the old key.
                        this.asking_ais = false;
                        this.look_at_ais_again(cx);
                    }
                }
                this.read_keys(cx);
                cx.notify();
            })
        })
        .detach_and_log_err(cx);
        cx.notify();
    }

    fn set_paid(&mut self, on: bool, cx: &mut Context<Self>) {
        let view = &mut self.prefs.spending;
        // It shows at once; the file has the last word.
        view.paid.put(Ok(on));
        view.failed = None;
        // One write at a time, so that the last press has the last word.
        if view.wants.replace(on).is_none() {
            self.write_paid(on, cx);
        }
    }

    fn write_paid(&mut self, on: bool, cx: &mut Context<Self>) {
        let file = self.prefs.spending.file.clone();
        let done = cx.background_executor().spawn(async move { file.set_paid(on) });
        cx.spawn(async move |this, cx| {
            let done = done.await;
            this.update(cx, |this, cx| {
                let wants = this.prefs.spending.wants.take();
                if let Some(wants) = wants.filter(|wants| *wants != on && done.is_ok()) {
                    this.prefs.spending.wants = Some(wants);
                    return this.write_paid(wants, cx);
                }
                this.prefs.spending.failed = done.err();
                this.read_spending(cx);
                cx.notify();
            })
        })
        .detach_and_log_err(cx);
    }

    /// "Use paid AIs when your plans run out", with its switch.
    pub(super) fn paid_row(&self, t: Type, cx: &mut Context<Self>) -> Div {
        let about = "Off: a message that runs into a limit stops, and doesn't go on with an AI that you pay for each use. Automatic can still pick one for a new message, so turn it off above to never use it.";
        let title = Setting::Paid.title();
        let view = &self.prefs.spending;
        match view.paid.get() {
            Some(Ok(on)) => {
                let control = self.flip("paid", *on, t, cx, Self::set_paid);
                let failed = view.failed.as_ref().map(|why| failure(format!("It is as it was: {why}."), t));
                match failed {
                    None => row(title, about, control, t),
                    Some(failed) => padded(div().flex().items_center().gap(t.len(16.0)).child(says(title, [small(about, t), failed], t)).child(control), t),
                }
            }
            Some(Err(why)) => padded(says(title, [failure(format!("Turnout can't tell: {why}."), t)], t), t),
            None => row(title, about, div(), t),
        }
    }

    pub(super) fn models_page(&self, t: Type, cx: &mut Context<Self>) -> Div {
        let page = div().flex().flex_col().gap(t.len(20.0));
        let all = self.providers.clone();
        if all.is_empty() {
            return page.child(small("Looking at your AIs\u{2026}", t)).child(self.spending_card(t, cx));
        }
        let (yours, others): (Vec<_>, Vec<_>) = all.into_iter().partition(|p| p.set_up || p.off);
        let again = self.look_again_button(LIST, &self.page_scroll(t), t, cx);
        let yours: Vec<Div> = yours.iter().map(|p| self.ai_row(p, t, cx)).collect();
        let others: Vec<Div> = others.iter().map(|p| self.ai_row(p, t, cx)).collect();
        let (first, second) = if yours.is_empty() { (None, again) } else { (again, None) };
        let none = yours.is_empty();
        page.children((!yours.is_empty()).then(|| self.spot_card(Setting::Ais, group(Setting::Ais.title(), first, yours, t), t)))
            .children((!others.is_empty()).then(|| {
                let group = group("Not set up", second, others, t);
                if none { self.spot_card(Setting::Ais, group, t) } else { group }
            }))
            .child(self.spending_card(t, cx))
    }

    fn spending_card(&self, t: Type, cx: &mut Context<Self>) -> Div {
        let paid = self.paid_row(t, cx);
        self.spot_card(Setting::Paid, group("Spending", None, [paid], t), t)
    }

    /// The AIs that `query` starts to name.
    pub(super) fn ais_called(&self, query: &str) -> Vec<Provider> {
        let query = query.trim().to_lowercase();
        let named = |p: &&Provider| p.name.to_lowercase().starts_with(&query) || p.id.starts_with(&query);
        // One letter is in half of the names there are.
        self.providers.iter().filter(|p| query.chars().count() > 1 && named(p)).cloned().collect()
    }

    /// An AI: its mark, its name and state, what can be done about that, and its switch.
    pub(super) fn ai_row(&self, p: &Provider, t: Type, cx: &mut Context<Self>) -> Div {
        let now = now_ms();
        let key = self.prefs.keys.of(&p.id);
        let on = self.prefs.switching.get(&p.id).copied().unwrap_or(!p.off);
        let state = match key {
            // It is still at work on the running turn, or not yet.
            _ if on == p.off => format!("Turns {} once the running turn ends", if on { "on" } else { "off" }),
            _ if p.off => "You turned this off. Nothing is sent to it.".to_owned(),
            Some(key) if key.ending.is_none() => "Needs a key".to_owned(),
            _ => state_words(p, now),
        };
        let has = key.and_then(key_words);
        let state = has.map_or(state.clone(), |key| format!("{state} \u{b7} {key}"));
        let dot = match () {
            () if p.off || !on || !p.set_up => Palette::faint(),
            () if p.ready && p.limited(now).is_none() => Palette::added(),
            () => Palette::needs(),
        };
        let words = div()
            .flex()
            .gap(t.len(6.0))
            // By the first line, where there are more.
            .child(div().flex_none().size(t.len(6.0)).mt(t.len(6.0)).rounded_full().bg(dot))
            .child(small(state, t).min_w_0());
        let mark = if p.off || !p.set_up { Palette::muted() } else { Palette::text() };
        let mut actions = buttons(t);
        if !p.off && p.sign_in.is_some() {
            actions = actions.children(self.ai_help(LIST, p, &self.page_scroll(t), t, cx));
        }
        if let Some(key) = key {
            let id = p.id.clone();
            let label = if key.ending.is_some() { "Key" } else { "Add key" };
            actions = actions.child(self.press(format!("key-{id}"), label, Kind::Secondary, t, cx, move |this, window, cx| {
                this.edit_key(id.clone(), window, cx);
            }));
        }
        if p.set_up || p.off {
            let id = p.id.clone();
            actions = actions.child(self.flip(format!("ai-{id}"), on, t, cx, move |this, on, cx| {
                this.prefs.switching.insert(id.clone(), on);
                this.switch_ai(id.clone(), on, cx);
            }));
        }
        let line = div()
            .flex()
            .items_center()
            .gap(t.len(12.0))
            .child(crate::icon::provider(&p.id, t.len(18.0), mark))
            .child(says(p.name.clone(), [words], t))
            .child(actions);
        let editor = self.prefs.keys.editing.as_ref().filter(|edit| edit.of == p.id);
        let editor = editor.zip(key).map(|(edit, key)| self.key_editor(p, key, edit, t, cx));
        padded(div().flex().flex_col().gap(t.len(10.0)).child(line).children(editor), t)
    }

    fn key_editor(&self, p: &Provider, key: &KeyOf, edit: &KeyEdit, t: Type, cx: &mut Context<Self>) -> Div {
        // In line with the AI's name.
        let editor = div().flex().flex_col().gap(t.len(8.0)).pl(t.len(30.0));
        let done = self.press("key-cancel", "Cancel", Kind::Quiet, t, cx, |this, window, cx| this.shut_key(window, cx));
        if key.from_shell {
            let says = format!("Your shell sets this key, and that one counts before any kept here. Change it there, and start Turnout again from that shell to have {} use it.", p.name);
            return editor.child(small(says, t)).child(div().flex().child(done));
        }
        let empty = edit.field.read(cx).text().trim().is_empty();
        let save = Button::new("key-save", "Save").kind(Kind::Primary).disabled(empty || edit.at_work);
        let save = save.on_click(cx.listener(|this, _, _, cx| this.save_key(cx))).render(t).relative();
        let save = self.revealing(save, "key-save-tab", &self.page_scroll(t), cx);
        let remove = key.ending.is_some().then(|| {
            self.press("key-remove", "Remove key", Kind::Quiet, t, cx, |this, _, cx| {
                this.change_key(|files, of| files.forget(of), cx);
            })
        });
        let title = if key.ending.is_some() { format!("A new key for {}", p.name) } else { format!("Your key for {}", p.name) };
        editor
            .child(div().text_size(t.small()).font_weight(FontWeight::MEDIUM).child(title))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(t.len(8.0))
                    .child(self.code_field(&edit.field, t, cx).flex_1().min_w(t.len(200.0)))
                    .child(buttons(t).child(save).child(done).children(remove)),
            )
            .children(edit.failed.as_ref().map(|why| failure(format!("Not changed: {why}."), t)))
            .child(small("Kept with Kael's keys on this computer, for the terminal too. Turnout doesn't show it again.", t))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_is_told_by_its_end_and_by_who_sets_it() {
        let key = |ending: Option<&str>, from_shell| KeyOf { provider: "deepseek".into(), ending: ending.map(Into::into), from_shell };
        assert_eq!(key_words(&key(Some("4f2a"), false)).as_deref(), Some("Key ending in 4f2a"));
        assert_eq!(key_words(&key(Some(""), true)).as_deref(), Some("Your shell's key"));
        assert_eq!(key_words(&key(None, false)), None);
    }
}
