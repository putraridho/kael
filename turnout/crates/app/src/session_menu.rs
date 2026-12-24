//! The session's own actions, behind the "…" beside its title: rename, pin, tag, fork, compact,
//! reasoning, change checks, copy, save as Markdown, open in the terminal and archive. Pin, tag
//! and archive are the same marks the terminal's `/sessions` sets; reasoning and checks are its
//! `/thinking` and `/verify`.

use gpui::prelude::*;
use gpui::{canvas, deferred, div, px, Context, Div, Focusable, Window};
use turnout_core::domain::session::{Check, SessionMark};

use crate::icon::Icon;
use crate::input::{FieldEvent, Height, TextArea};
use crate::theme::{Palette, Type};
use crate::ui::{divider, icon_button, menu, MenuRow};
use crate::window::{Menu, Workspace};

impl Workspace {
    /// This session's tags, as the store has them.
    pub(crate) fn tags(&self) -> Vec<String> {
        self.session
            .key
            .as_ref()
            .and_then(|k| self.saved.iter().find(|r| &r.key == k))
            .map(|r| r.tags.clone())
            .unwrap_or_default()
    }

    /// Whether the store has this session pinned.
    pub(crate) fn pinned(&self) -> bool {
        self.session
            .key
            .as_ref()
            .is_some_and(|k| self.saved.iter().any(|r| &r.key == k && r.pinned))
    }

    /// Whether this session is archived: it can be open all the same.
    pub(crate) fn archived(&self) -> bool {
        self.session.key.as_deref().is_some_and(|k| self.panel.archived(k))
    }

    /// The "…" button and, while open, its menu under it, right-aligned.
    pub(crate) fn session_actions(&self, t: Type, cx: &mut Context<Self>) -> Div {
        let open = matches!(self.menu, Some(Menu::Session | Menu::Check));
        let button = icon_button("session-more", Icon::More, open, t);
        let button = self
            .revealing(button, "session-more-tab", &crate::focus::InView, cx)
            .tooltip(crate::tooltip::text("Chat actions"))
            .on_click(cx.listener(|this, _, _, cx| {
                this.menu = if matches!(this.menu, Some(Menu::Session | Menu::Check)) {
                    None
                } else {
                    Some(Menu::Session)
                };
                cx.notify();
            }));
        let mut el = div().relative().flex_none().child(button);
        if open {
            let check = (self.menu == Some(Menu::Check)).then(|| self.check_menu(t, cx));
            el = el.child(
                deferred(
                    div()
                        .absolute()
                        .top(t.control() + px(6.0))
                        .right_0()
                        .occlude()
                        .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                            if matches!(this.menu, Some(Menu::Session | Menu::Check)) {
                                this.menu = None;
                                cx.notify();
                            }
                        }))
                        .child(
                            div()
                                .relative()
                                .flex()
                                .items_start()
                                .gap(px(6.0))
                                .child({
                                    let at = self.check_at.clone();
                                    canvas(
                                        move |bounds, _, _| at.set((bounds.top(), at.get().1)),
                                        |_, _, _, _| {},
                                    )
                                    .absolute()
                                    .top_0()
                                    .left_0()
                                    .size_full()
                                })
                                .when_some(check, |d, sub| {
                                    // Level with its row: the row's top, less the menu's own
                                    // border and padding above its first row.
                                    let (top, row) = self.check_at.get();
                                    let down = (row - top - px(5.0)).max(px(0.0));
                                    d.child(crate::ui::enter(
                                        "check-menu",
                                        sub.mt(down),
                                        0.0,
                                    ))
                                })
                                .child(crate::ui::enter(
                                    "session-menu",
                                    self.session_menu(t, cx),
                                    -6.0,
                                )),
                        ),
                )
                .with_priority(1),
            );
        }
        el
    }

    /// "Compact the chat", with how full the context is and what compacting does.
    fn compact_row(&self, t: Type, cx: &mut Context<Self>) -> impl IntoElement {
        let pct = self.session.context_percent();
        let mut row = MenuRow::new("session-compact", "Compact the chat")
            .lead(Icon::Layers.view(t.icon(), Palette::text2()))
            .off(self.session.turns.is_empty() || self.session.busy());
        if let Some(p) = pct {
            row = row.hint(format!("{p}% full"));
        }
        div()
            .flex()
            .flex_col()
            .child(row.render(t).on_click(cx.listener(|this, _, _, cx| {
                this.menu = None;
                this.compact(None, cx);
                cx.notify();
            })))
            .children(pct.map(|p| div().px(t.len(8.0)).child(crate::ui::usage_bar(p, t))))
            .child(
                div()
                    .px(t.len(8.0))
                    .pt(t.len(4.0))
                    .pb(t.len(6.0))
                    .max_w(t.len(300.0))
                    .text_size(t.small())
                    .text_color(Palette::muted())
                    .child("Sums up the chat so far and carries on in a fresh one with more room"),
            )
    }

    fn session_menu(&self, t: Type, cx: &mut Context<Self>) -> Div {
        let saved = self.session.key.is_some();
        let pinned = self.pinned();
        let busy = self.session.busy();
        let lead = |i: Icon| i.view(t.icon(), Palette::text2());
        let mut pin = MenuRow::new(
            "session-pin",
            if pinned { "Unpin" } else { "Pin to the top" },
        )
        .lead(lead(Icon::Pin))
        .off(!saved);
        let archived = self.archived();
        let (says, icon, tip) = if archived {
            ("Restore", Icon::Rewind, "Puts it back in the list")
        } else {
            let tip = "Takes it off the list. It waits under Archived at the list's end.";
            ("Archive", Icon::Archive, tip)
        };
        let mut archive = MenuRow::new("session-archive", says)
            .lead(lead(icon))
            .off(!saved || busy);
        let mut tag = MenuRow::new("session-tag", "Add a tag")
            .lead(lead(Icon::Tag))
            .off(!saved);
        let mut fork = MenuRow::new("session-fork", "Fork")
            .lead(lead(Icon::Branch))
            .off(!saved);
        if !saved {
            fork = fork.hint("After the first turn");
            tag = tag.hint("After the first turn");
            pin = pin.hint("After the first turn");
            archive = archive.hint("After the first turn");
        } else if busy {
            archive = archive.hint("Stop the turn first");
        }
        menu(t)
            .min_w(t.len(280.0))
            .child(
                MenuRow::new("session-rename", "Rename")
                    .lead(lead(Icon::Edit))
                    .render(t)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.menu = None;
                        this.start_rename(window, cx);
                    })),
            )
            .child(
                pin.render(t)
                    .tooltip(crate::tooltip::text(
                        "Pinned chats stay at the top here and in Kael",
                    ))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.menu = None;
                        if this.session.key.is_some() {
                            this.mark_session(SessionMark::Pin(!pinned), cx);
                        }
                    })),
            )
            .child(
                tag.render(t)
                    .tooltip(crate::tooltip::text(
                        "The same tags as Kael's /sessions tag",
                    ))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.menu = None;
                        if this.session.key.is_some() {
                            this.start_tag(window, cx);
                        }
                    })),
            )
            .child(divider())
            .child(
                fork.render(t)
                    .tooltip(crate::tooltip::text(
                        "Goes on in a copy. This chat and your files stay as they are.",
                    ))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.menu = None;
                        this.fork_here(cx);
                        cx.notify();
                    })),
            )
            .child(self.compact_row(t, cx))
            .child(
                MenuRow::new("session-reasoning", "Open the model's reasoning")
                    .lead(lead(Icon::Brain))
                    .toggle(self.session.reasoning)
                    .render(t)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.session.reasoning = !this.session.reasoning;
                        this.flipped_reasoning.clear();
                        this.menu = Some(Menu::Session);
                        this.keep_steer(cx);
                        cx.notify();
                    })),
            )
            .child(self.check_row(t, cx))
            .child(divider())
            .child(
                MenuRow::new("session-copy", "Copy the last answer")
                    .lead(lead(Icon::Copy))
                    .render(t)
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.menu = None;
                        this.copy_last_answer(cx);
                        cx.notify();
                    })),
            )
            .child(
                MenuRow::new("session-export", "Save as Markdown")
                    .lead(lead(Icon::Download))
                    .render(t)
                    .tooltip(crate::tooltip::text(
                        "Saves the chat to your Downloads folder",
                    ))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.menu = None;
                        this.export(cx);
                        cx.notify();
                    })),
            )
            .child(
                MenuRow::new("session-terminal", "Open in the terminal")
                    .lead(lead(Icon::Terminal))
                    .render(t)
                    .tooltip(crate::tooltip::text(
                        "Opens Kael in this folder, on its latest session",
                    ))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.menu = None;
                        this.open_in_terminal();
                        cx.notify();
                    })),
            )
            .child(
                archive
                    .render(t)
                    .tooltip(crate::tooltip::text(tip))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.menu = None;
                        if this.session.key.is_some() && !this.session.busy() {
                            this.mark_session(SessionMark::Archive(!archived), cx);
                        }
                        cx.notify();
                    })),
            )
    }

    /// "Check each turn's changes", with the choice and, while open, Auto and Off beside it.
    fn check_row(&self, t: Type, cx: &mut Context<Self>) -> impl IntoElement {
        let at = self.check_at.clone();
        let row = MenuRow::new("session-check", "Check each turn's changes")
            .lead(Icon::Done.view(t.icon(), Palette::text2()))
            .hint(self.session.check.label())
            .submenu_left()
            .render(t)
            .tooltip(crate::tooltip::text(
                "After a turn that changed files, runs the project's cheapest check",
            ))
            .on_click(cx.listener(|this, _, _, cx| {
                this.menu = Some(Menu::Check);
                cx.notify();
            }));
        // Note where the row is drawn, so Auto and Off open level with it.
        div().relative().child(row).child(
            canvas(move |bounds, _, _| at.set((at.get().0, bounds.top())), |_, _, _, _| {})
                .absolute()
                .top_0()
                .left_0()
                .size_full(),
        )
    }

    fn check_menu(&self, t: Type, cx: &mut Context<Self>) -> Div {
        let mut choices = vec![Check::Auto, Check::Off];
        if let Check::Command(_) = &self.session.check {
            choices.push(self.session.check.clone());
        }
        let mut m = menu(t).min_w(t.len(200.0));
        for (i, choice) in choices.into_iter().enumerate() {
            let on = choice == self.session.check;
            m = m.child(
                MenuRow::new(("check-choice", i), choice.label())
                    .checked(on)
                    .render(t)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.session.check = choice.clone();
                        this.menu = Some(Menu::Session);
                        this.keep_steer(cx);
                        cx.notify();
                    })),
            );
        }
        m
    }

    /// Opens jev-code in a terminal window, in this session's folder, on its latest session.
    fn open_in_terminal(&mut self) {
        let folder = self.session.folder.clone();
        if let Err(e) = crate::elsewhere::open_terminal(&folder) {
            self.notice = Some(format!("Couldn't open a terminal: {e}."));
        }
    }

    /// Saves a pin, tag or archive mark; archiving moves to a new session in the same folder.
    /// The panel of chats says what became of it, or the session does while that is hidden.
    pub(crate) fn mark_session(&mut self, mark: SessionMark, cx: &mut Context<Self>) {
        let Some(key) = self.session.key.clone() else {
            return;
        };
        if let SessionMark::Archive(on) = mark {
            let title = self.session.title.clone();
            let says = if on {
                self.archive_chats(&[key], cx);
                format!("Archived \u{201c}{title}\u{201d}. It waits under Archived, at the end of the list.")
            } else {
                self.restore_chats(&[key], cx);
                self.back_to_chats(cx);
                format!("Restored \u{201c}{title}\u{201d}. It is back in the list.")
            };
            if !self.panel.shown {
                self.notice = Some(says);
            }
            return;
        }
        self.mark_chats(vec![key], mark, cx);
    }

    /// Turns the title into a field for a tag; Enter adds it, Esc leaves the session as it was.
    pub(crate) fn start_tag(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.start_rename(window, cx);
        self.tagging = true;
        if let Some((field, _)) = &self.title_edit {
            field.update(cx, |a, cx| {
                a.set_text("", cx);
                a.set_placeholder("A tag, one word", cx);
            });
        }
    }

    /// Turns the title into a field; Enter keeps the new name, Esc puts the old one back, and
    /// leaving the field (a click elsewhere, Tab) keeps a changed name as Enter does.
    pub(crate) fn start_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.tagging = false;
        let title = self.session.title.clone();
        let field = cx.new(|cx| {
            let mut area = TextArea::new("Name this chat", None, cx);
            area.set_height(
                Height {
                    min: px(0.0),
                    max_rows: 1,
                },
                cx,
            );
            area.set_single_line(cx);
            area.set_text(&title, cx);
            area
        });
        let events = cx.subscribe_in(
            &field,
            window,
            |this, _, event: &FieldEvent, window, cx| match event {
                FieldEvent::Submit => this.finish_rename(true, window, cx),
                FieldEvent::Escape => this.end_rename(window, cx),
                FieldEvent::Changed | FieldEvent::Files => {}
            },
        );
        let focus = field.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
        self.title_edit = Some((field, events));
        cx.notify();
    }

    /// Enter, or the field left: renames to a changed, non-empty title (or adds the tag) and
    /// shuts the field; an empty or unchanged one just shuts it. `refocus` gives the composer
    /// the keyboard; otherwise it stays where it went, or goes to the composer if nothing took
    /// it.
    pub(crate) fn finish_rename(
        &mut self,
        refocus: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((field, _)) = &self.title_edit else {
            return;
        };
        let text = field.read(cx).text().to_owned();
        let left_here = field.read(cx).focus_handle(cx).is_focused(window);
        let tagging = self.tagging;
        self.title_edit = None;
        self.tagging = false;
        if refocus || left_here {
            let area = self.composer.read(cx).focus_handle(cx);
            window.focus(&area, cx);
        }
        if tagging {
            if !text.trim().is_empty() {
                self.mark_session(SessionMark::Tag(text), cx);
            }
        } else {
            self.rename(text, cx);
        }
        cx.notify();
    }

    /// The chat is being left with its title field open: keeps a changed title (or adds the
    /// tag) as leaving the field does.
    pub(crate) fn keep_title(&mut self, cx: &mut Context<Self>) {
        let Some((field, _)) = self.title_edit.take() else {
            return;
        };
        let text = field.read(cx).text().to_owned();
        if !std::mem::take(&mut self.tagging) {
            self.rename(text, cx);
        } else if !text.trim().is_empty() {
            self.mark_session(SessionMark::Tag(text), cx);
        }
    }

    /// Shuts the title field; the title stays as it was unless Enter renamed it first.
    pub(crate) fn end_rename(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.title_edit = None;
        self.tagging = false;
        let area = self.composer.read(cx).focus_handle(cx);
        window.focus(&area, cx);
        cx.notify();
    }
}
