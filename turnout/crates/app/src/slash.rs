//! The menu of commands over the composer while it holds a "/". What each does is in
//! [`crate::commands`].

use std::cell::Cell;

use gpui::prelude::*;
use gpui::{
    anchored, deferred, div, px, Anchor, Context, FontWeight, MouseDownEvent, MouseMoveEvent,
    Pixels, Point, ScrollHandle, Size, Window,
};
use turnout_core::domain::palette::typed::{no_such, read};
use turnout_core::domain::palette::{
    by_name, by_whole_name, matching, none_yet, offered, unavailable, Action, Arg, Entry, Group,
    Line, State,
};
use turnout_core::domain::session::{Check, Pick};
use turnout_core::infrastructure::engine::provider_name;
use turnout_core::infrastructure::prefs::named_pick;

use crate::floating::Measured;
use crate::theme::{face, Palette, Radius, Type};
use crate::ui::{cmd, kbd, menu_label, shortcut};
use crate::window::{Centre, Workspace};

/// The menu over the composer.
#[derive(Default)]
pub(crate) struct Slash {
    /// It was shut over the "/" that is still there.
    pub(crate) shut: Option<Shut>,
    /// The command picked with the arrows or the pointer.
    picked: Option<Action>,
    /// Where the pointer was last, so that rows coming up under a still one pick nothing.
    pointer: Point<Pixels>,
    pub(crate) scroll: ScrollHandle,
    /// The text changed: the list goes to the row that is lit.
    typed: Cell<bool>,
    /// How large the window is.
    pub(crate) window: Size<Pixels>,
    /// Where the message box was last drawn, with its buttons.
    pub(crate) message_box: Measured,
}

/// How the menu was shut.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Shut {
    /// With Esc: the text is a message then, also as it goes on. Not another command that comes in
    /// its place, though, so this has the name Esc was pressed on.
    Esc(String),
    /// With a click elsewhere: only out of the way. A command typed by its whole name still runs,
    /// and anything else has the menu back.
    Click,
}

/// The most that can be said after `/compact`, in bytes.
const MOST_FOCUS: usize = 4_000;

const NOT_PINNED: &str = "This chat isn\u{2019}t pinned.";

/// What the composer's text asks of the menu.
pub(crate) struct Asked {
    pub(crate) entries: Vec<Entry>,
    /// What the words after the command ask of it.
    arg: Arg,
    /// Why Enter runs nothing, with no entries.
    pub(crate) why_not: Option<String>,
}

impl Workspace {
    /// What the menu shows; `None` while it is shut.
    pub(crate) fn commands(&self, cx: &Context<Self>) -> Option<Asked> {
        self.asked_for(cx).filter(|_| self.slash.shut.is_none())
    }

    /// The commands the composer's text asks for; `None` when it is a message. Over a card there
    /// are none: a "/" typed there answers the card.
    fn asked_for(&self, cx: &Context<Self>) -> Option<Asked> {
        let elsewhere =
            self.asking() || self.palette.is_some() || self.centre != Centre::Conversation;
        let text = self.composer.read(cx).text();
        // What it says comes first, and only then whether that can be done now: the same words
        // must not be a command at one moment and a message at the next.
        let line = read(text).filter(|_| !elsewhere)?;
        let now = self.state_now(cx);
        let all = offered(&now);
        let (entries, arg, why_not) = match line {
            Line::Name(name) => {
                // "/pin" does both, so "/unpin" would pin one that isn't.
                let unpins = !name.is_empty() && !now.pinned && "unpin".starts_with(&name);
                let is_pin = || by_name(text).is_some_and(|e| e.action == Action::Pin);
                let not_pinned = (unpins && is_pin()).then_some(NOT_PINNED);
                let named = || by_name(text).and_then(|e| unavailable(e.action, &now));
                let named = not_pinned.or_else(named);
                match named.or_else(|| none_yet(text, &now)) {
                    Some(why) => (Vec::new(), Arg::None, Some(why.to_owned())),
                    None => {
                        let (mut found, _) = matching(text, &all).unwrap_or_default();
                        found.retain(|e| !(unpins && e.action == Action::Pin));
                        let none = found.is_empty().then(|| match unpins {
                            true => NOT_PINNED.to_owned(),
                            false => self.no_such(&name),
                        });
                        (found, Arg::None, none)
                    }
                }
            }
            Line::Run(entry, arg) => match self.cannot(&entry, &arg, &now) {
                Some(why) => (Vec::new(), arg, Some(why)),
                // By its own label: "Switch to light" is what it does with no words.
                None => (vec![entry], arg, None),
            },
            Line::Refused(why) => (Vec::new(), Arg::None, Some(why)),
            Line::Unknown(name) => (Vec::new(), Arg::None, Some(self.no_such(&name))),
        };
        Some(Asked { entries, arg, why_not })
    }

    fn no_such(&self, name: &str) -> String {
        no_such(name, &shortcut("K"))
    }

    /// Why `entry` can't do now what `arg` asks of it.
    fn cannot(&self, entry: &Entry, arg: &Arg, now: &State) -> Option<String> {
        if let Some(why) = unavailable(entry.action, now) {
            return Some(why.to_owned());
        }
        match arg {
            // The one that is on can be picked again.
            Arg::Mode(mode) if *mode != now.mode => {
                unavailable(Action::Mode(*mode), now).map(str::to_owned)
            }
            Arg::Model(name) => self.model_named(name).err(),
            Arg::Switch(name, _) => self.ai_called(name).err(),
            Arg::Message(number) => self.message_to_fork(*number).err(),
            // The engine would leave out the middle of more.
            Arg::Text(words) if entry.action == Action::Compact && words.len() > MOST_FOCUS => {
                Some("That is more than /compact can pass on. Shorten it.".into())
            }
            _ => None,
        }
    }

    /// The model or provider the person calls `name`, or why it can't be picked.
    pub(crate) fn model_named(&self, name: &str) -> Result<Pick, String> {
        let of_that_id = || {
            let (provider, model) = self.models.iter().find(|(_, model)| model == name)?;
            Some(Pick::Model { provider: provider.clone(), model: model.clone() })
        };
        if self.providers.is_empty() && name != "auto" {
            return Err("Still looking for your models. Try again in a moment.".into());
        }
        let pick = named_pick(name)
            .or_else(of_that_id)
            .ok_or_else(|| format!("There\u{2019}s no model called {name}. /model alone lists them."))?;
        let provider = match &pick {
            Pick::Auto => return Ok(pick),
            Pick::Provider(p) | Pick::Model { provider: p, .. } => p,
        };
        match self.providers.iter().find(|p| p.id == *provider) {
            Some(p) if p.ready => Ok(pick),
            // Turned off in the terminal, say, or paused after it failed.
            Some(p) if p.set_up => Err(format!("{} can\u{2019}t take a turn now: {}.", p.name, p.detail.trim_end_matches('.'))),
            _ => Err(format!("{} isn\u{2019}t set up here.", provider_name(provider))),
        }
    }

    /// Esc: shuts the menu, and what is typed is a message from here on.
    pub(crate) fn commands_escaped(&mut self, cx: &mut Context<Self>) {
        let name = typed_name(self.composer.read(cx).text()).map(str::to_lowercase);
        self.shut_commands(name.map(Shut::Esc), cx);
    }

    /// A click elsewhere, or another menu: shuts this one.
    pub(crate) fn close_commands(&mut self, cx: &mut Context<Self>) {
        let is_open = read(self.composer.read(cx).text()).is_some();
        self.shut_commands(is_open.then_some(Shut::Click), cx);
    }

    fn shut_commands(&mut self, how: Option<Shut>, cx: &mut Context<Self>) {
        self.slash.shut = how;
        self.slash.picked = None;
        cx.notify();
    }

    /// The composer's text is `text` now; `recalled` when Up or Down brought it.
    pub(crate) fn commands_typed(&mut self, text: &str, recalled: bool) {
        self.slash.picked = None;
        self.slash.typed.set(true);
        // Esc holds while that same text goes on, and no longer once it is begun anew.
        let goes_on = |on: &str| {
            let name = typed_name(text).map(str::to_lowercase);
            let another = by_whole_name(text).is_some() && name.as_deref() != Some(on);
            name.is_some_and(|name| !name.is_empty()) && !another && !recalled
        };
        self.slash.shut = self.slash.shut.take().filter(|how| matches!(how, Shut::Esc(on) if goes_on(on)));
    }

    /// The highlighted one of `entries`: the one picked with the arrows or the pointer, else the
    /// one typed by its name, else the only one there is, when its name starts so and it is no
    /// careful one. `None` with none of these, when Enter runs nothing.
    pub(crate) fn highlighted(&self, entries: &[Entry], cx: &Context<Self>) -> Option<usize> {
        let text = self.composer.read(cx).text();
        let at = |action: Action| entries.iter().position(|e| e.action == action);
        let named = || match read(text)? {
            Line::Run(entry, _) => at(entry.action),
            _ => by_name(text).and_then(|e| at(e.action)),
        };
        let only = || {
            let start = text.trim_start().strip_prefix('/')?.trim_end().to_lowercase();
            let it = entries.first().filter(|e| entries.len() == 1 && !e.careful)?;
            it.names().any(|n| n.starts_with(&start)).then_some(0)
        };
        self.slash.picked.and_then(at).or_else(named).or_else(only)
    }

    /// Whether Up and Down move in the menu: there is a row to go to, and the text isn't a line
    /// they just brought back, where they go on through the ones before and after it.
    pub(crate) fn steps_commands(&self, cx: &Context<Self>) -> bool {
        let Some(Asked { entries, .. }) = self.commands(cx) else {
            return false;
        };
        let alone = entries.len() == 1 && self.highlighted(&entries, cx).is_some();
        !entries.is_empty() && !alone && !self.composer.read(cx).recalled()
    }

    /// Moves the highlight up or down, wrapping, and brings it into view; from no highlight,
    /// Down takes the first row and Up the last.
    pub(crate) fn command_step(&mut self, by: isize, cx: &mut Context<Self>) {
        let Some(Asked { entries, .. }) = self.commands(cx) else {
            return;
        };
        let n = entries.len() as isize;
        let at = match self.highlighted(&entries, cx) {
            _ if n == 0 => return,
            Some(at) => (at as isize + by).rem_euclid(n),
            None if by < 0 => n - 1,
            None => 0,
        };
        let at = usize::try_from(at).unwrap_or(0);
        self.slash.scroll.scroll_to_item(place_of(&entries, at, by < 0));
        self.slash.picked = entries.get(at).map(|e| e.action);
        cx.notify();
    }

    /// Enter, or Send: runs the highlighted command. False when the text goes to the AI instead:
    /// it is no command, or Esc shut the menu over it. A command that can't run, one that doesn't
    /// take the words after it and a name no command has are neither run nor sent: the text stays,
    /// under the menu that says why.
    pub(crate) fn run_highlighted(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(asked) = self.asked_for(cx).filter(|_| !matches!(self.slash.shut, Some(Shut::Esc(_)))) else {
            return false;
        };
        let text = self.composer.read(cx).text();
        let whole = by_whole_name(text).is_some() || read(text).is_some_and(|l| l.command().is_some());
        let out_of_sight = self.slash.shut.take().is_some() && !whole;
        let at = self.highlighted(&asked.entries, cx).filter(|_| !out_of_sight);
        match at.and_then(|at| asked.entries.get(at)) {
            Some(entry) => self.run_typed(entry, asked.arg, window, cx),
            None => cx.notify(),
        }
        true
    }

    /// Runs a command of the menu, in place of the "/" typed for it. Up brings the line back.
    fn run_typed(
        &mut self,
        entry: &Entry,
        arg: Arg,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.composer.update(cx, |a, cx| {
            let says_it = match read(a.text()) {
                Some(Line::Run(..)) => true,
                _ => by_whole_name(a.text()).is_some_and(|e| e.action == entry.action),
            };
            let line = if says_it { a.text().to_owned() } else { format!("/{}", entry.slug) };
            a.remember(&line);
            a.take(window, cx);
        });
        self.run_command(entry.action, arg, window, cx);
    }

    /// The menu over the composer, or nothing while it's shut.
    pub(crate) fn command_menu(&self, t: Type, cx: &mut Context<Self>) -> Option<impl IntoElement> {
        let Asked { entries, arg, why_not } = self.commands(cx)?;
        let at = self.highlighted(&entries, cx);
        // Under the window's edge, with the message box it is typed in still in sight.
        let room = (self.slash.window.height - t.len(180.0) - px(18.0)).max(t.len(120.0));
        if self.slash.typed.take() && !entries.is_empty() {
            self.slash.scroll.scroll_to_item(at.map_or(0, |at| place_of(&entries, at, true)));
        }
        let head = div()
            .flex()
            .items_center()
            .gap(t.len(8.0))
            .h(t.len(40.0))
            .px(t.len(12.0))
            .border_b_1()
            .border_color(Palette::line())
            .child(
                div()
                    .text_size(t.body())
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(Palette::text())
                    .child("Commands"),
            )
            .child(
                div()
                    .flex_1()
                    .text_size(t.small())
                    .text_color(Palette::muted())
                    .child("Type to filter"),
            )
            .child(
                div()
                    .flex()
                    .gap(t.len(4.0))
                    .child(kbd("↑", t))
                    .child(kbd("↓", t)),
            )
            .child(kbd("Enter", t))
            .child(kbd("Esc", t));
        let mut list = div()
            .id("command-list")
            .flex()
            .flex_col()
            .max_h(t.len(440.0).min(room))
            .overflow_y_scroll()
            .track_scroll(&self.slash.scroll)
            .p(t.len(4.0));
        if entries.is_empty() {
            list = list.child(
                div()
                    .px(t.len(8.0))
                    .py(t.len(10.0))
                    .text_size(t.small())
                    .text_color(Palette::text2())
                    .children(why_not),
            );
        }
        let mut group: Option<Group> = None;
        for (i, entry) in entries.iter().enumerate() {
            if group.replace(entry.group) != Some(entry.group) {
                list = list.child(menu_label(entry.group.label(), t));
            }
            list = list.child(self.command_row(i, entry, at == Some(i), t, cx));
        }
        // Nothing is highlighted: Enter waits for a pick, so say how to pick.
        let picks = !entries.is_empty() && at.is_none();
        let takes = at.map(|at| entries[at]).filter(|e| !e.takes.is_empty());
        let does = match (entries.is_empty(), takes) {
            (true, _) => "Esc, then Enter, sends it to the AI as it is.".into(),
            _ if picks => "Enter runs a command typed by its name. Pick another with".into(),
            (false, _) if arg != Arg::None => with_words(&arg, entries[0].action).into(),
            (_, Some(entry)) => format!("/{} also takes {}.", entry.slug, entry.takes),
            _ => entries.get(at.unwrap_or(0)).map_or(String::new(), |entry| format!("Enter {}.", entry.does())),
        };
        let foot = div()
            .flex()
            .items_center()
            .gap(t.len(6.0))
            .h(t.len(36.0))
            .px(t.len(12.0))
            .border_t_1()
            .border_color(Palette::line())
            .text_size(t.small())
            .text_color(Palette::muted())
            .child(div().flex_1().min_w_0().truncate().child(does))
            .map(|d| match picks {
                true => d.child(kbd("↑", t)).child(kbd("↓", t)),
                false => d
                    .child(div().flex_none().child("Find a chat with"))
                    .child(kbd(cmd(), t))
                    .child(kbd("K", t)),
            });
        let panel = div()
            .flex()
            .flex_col()
            .w(t.len(520.0).min(self.slash.window.width - px(16.0)))
            .mb(t.len(8.0))
            .rounded(Radius::CARD)
            .border_1()
            .border_color(Palette::line_strong())
            .bg(Palette::surface())
            .shadow(crate::ui::elevation())
            .occlude()
            .on_mouse_down_out(cx.listener(|this, e: &MouseDownEvent, _, cx| {
                // Send runs what the menu shows, and a click in the text only moves the caret.
                if !this.slash.message_box.get().contains(&e.position) {
                    this.close_commands(cx);
                }
            }))
            .child(head)
            .child(list)
            .child(foot);
        Some(
            deferred(
                anchored()
                    .anchor(Anchor::BottomLeft)
                    .snap_to_window_with_margin(px(8.0))
                    .child(panel),
            )
            .with_priority(1),
        )
    }

    fn command_row(
        &self,
        i: usize,
        entry: &Entry,
        lit: bool,
        t: Type,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let hint = (!entry.hint.is_empty()).then(|| {
            div()
                .truncate()
                .text_size(t.small())
                .text_color(Palette::muted_on(lit))
                .child(entry.hint)
        });
        let (action, entry) = (entry.action, *entry);
        div()
            .id(("command", i))
            .flex()
            .flex_none()
            .items_center()
            .gap(t.len(12.0))
            .h(t.len(30.0))
            .px(t.len(8.0))
            .rounded(Radius::ROW)
            .cursor_pointer()
            .when(lit, |d| d.bg(Palette::hover()))
            .on_mouse_move(cx.listener(move |this, e: &MouseMoveEvent, _, cx| {
                if std::mem::replace(&mut this.slash.pointer, e.position) != e.position
                    && this.slash.picked != Some(action)
                {
                    this.slash.picked = Some(action);
                    cx.notify();
                }
            }))
            .on_click(cx.listener(move |this, _, window, cx| {
                let arg = this.commands(cx).map(|asked| asked.arg).unwrap_or_default();
                this.run_typed(&entry, arg, window, cx);
            }))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .min_w_0()
                    .items_baseline()
                    .gap(t.len(8.0))
                    .child(
                        div()
                            .flex_none()
                            .text_size(t.body())
                            .text_color(Palette::text())
                            .child(entry.label),
                    )
                    .children(hint),
            )
            .child(
                div()
                    .flex_none()
                    .font_family(face::MONO)
                    .text_size(t.mono())
                    .text_color(Palette::muted_on(lit))
                    .child(format!("/{}", entry.slug)),
            )
    }
}

/// The name after the "/" in `text`, all of it or not.
fn typed_name(text: &str) -> Option<&str> {
    text.trim_start().strip_prefix('/')?.split(char::is_whitespace).next()
}

/// The place of entry `at` among what the list holds: a heading stands over the first of each
/// group. The heading's own, with `from_below`, or for the first of all, so that it shows too.
fn place_of(entries: &[Entry], at: usize, from_below: bool) -> usize {
    let headed = |i: usize| i == 0 || entries[i].group != entries[i - 1].group;
    let headings = (0..=at).filter(|i| headed(*i)).count();
    let with_heading = headed(at) && (from_below || at == 0);
    at + headings - usize::from(with_heading)
}

/// What Enter does with the words after a command, where that isn't plain from the words.
fn with_words(arg: &Arg, action: Action) -> &'static str {
    match (arg, action) {
        (Arg::Mode(mode), _) => mode.meaning(),
        (Arg::Text(_), Action::New) => "Enter puts these words in the new chat's box, not sent.",
        (Arg::Text(_), Action::Stop) => "Enter stops the turn and leaves these words here.",
        (Arg::Text(_), Action::Commit | Action::Compact) => "Enter asks the AI, with these words.",
        (Arg::Message(_), _) => "Enter opens a copy that ends with the answer to that message.",
        (Arg::Switch(_, true), _) => "Enter lets this AI take turns, here and in the terminal.",
        (Arg::Switch(_, false), _) => "Enter keeps turns from this AI, here and in the terminal.",
        (Arg::Check(Check::Command(_)), _) => "Enter has this run after each turn that changes files.",
        _ => "Enter does it with these words.",
    }
}
