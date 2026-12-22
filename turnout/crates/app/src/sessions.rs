//! The sessions pane: every saved session, newest first, the open one marked; the folder at the
//! bottom. A dot says what a session is doing, and a second line says it in words.

use gpui::{div, prelude::*, px, Context, FontWeight, Hsla, SharedString};
use turnout_core::domain::session::Status;
use turnout_core::domain::transcript::StepState;
use turnout_core::infrastructure::engine::now_ms;

use crate::drafts::first_line;
use crate::icon::Icon;
use crate::theme::{face, Palette, Radius, Type};
use crate::ui::{dot, icon_button, pane_header};
use crate::window::Workspace;

/// "now", "5m", "2h", "3d" for an age in ms.
pub fn age(ms: u64) -> String {
    let s = ms / 1000;
    match s {
        0..=59 => "now".into(),
        60..=3599 => format!("{}m", s / 60),
        3600..=86_399 => format!("{}h", s / 3600),
        _ => format!("{}d", s / 86_400),
    }
}

/// The last part of a folder path.
pub fn folder_name(folder: &str) -> &str {
    folder
        .trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(folder)
}

/// A path with the home folder shown as `~`.
pub fn tilde(path: &str) -> String {
    match std::env::var("HOME") {
        Ok(home) if !home.is_empty() && path.starts_with(&home) => {
            format!("~{}", &path[home.len()..])
        }
        _ => path.to_owned(),
    }
}

/// Saved sessions the list shows at most.
const SHOWN: usize = 120;

/// The number beside "Sessions": how many are active (running or waiting on you), or else how
/// many rows the list shows.
fn header_count(active: usize, rows: usize) -> String {
    if active > 0 {
        format!("{active} active")
    } else {
        rows.to_string()
    }
}

impl Workspace {
    pub(crate) fn sessions_pane(
        &self,
        t: Type,
        width: f32,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let now = now_ms();
        let status = self.session.status();
        let (color, line): (Option<Hsla>, String) = match status {
            Status::Working => (Some(Palette::text().into()), self.working_line()),
            Status::NeedsYou => (Some(Palette::needs().into()), self.needs_line()),
            Status::Failed => (
                Some(Palette::failed().into()),
                if matches!(
                    self.session.turns.last().and_then(|t| t.end.as_ref()),
                    Some(turnout_core::domain::transcript::TurnEnd::NoRoute(_))
                ) {
                    "No model could finish".into()
                } else {
                    "Stopped with an error".into()
                },
            ),
            Status::Idle => (
                None,
                match self.session.turns.len() {
                    0 => "No turns yet".to_string(),
                    1 => "1 turn".to_string(),
                    n => format!("{n} turns"),
                },
            ),
        };
        let (color, line) = match (&self.session.elsewhere.turn, self.session.elsewhere.place()) {
            (Some(there), _) if status == Status::Idle => (
                Some(Palette::text().into()),
                if there.by.is_empty() {
                    format!("Running {}", there.place.phrase())
                } else {
                    format!("{} running {}", there.by, there.place.phrase())
                },
            ),
            (_, Some(place)) => (color, format!("{line} · also open {}", place.short())),
            _ => (color, line),
        };
        let line_color: Hsla = match status {
            Status::NeedsYou => Palette::needs().into(),
            Status::Failed => Palette::failed().into(),
            _ => Palette::muted().into(),
        };
        let open_key = self.session.key.clone();
        let open_in_saved = open_key
            .as_ref()
            .is_some_and(|k| self.saved.iter().take(SHOWN).any(|s| &s.key == k));
        // Running or waiting here, plus those running in the terminal. A turn that failed or
        // ended isn't active.
        let here = matches!(status, Status::Working | Status::NeedsYou);
        let elsewhere = self
            .saved
            .iter()
            .filter(|s| s.also_open.is_some() && !(here && Some(&s.key) == open_key.as_ref()))
            .count();
        let drafted = self.drafts.new_sessions();
        let count = header_count(
            usize::from(here) + elsewhere,
            self.saved.len().min(SHOWN) + usize::from(!open_in_saved) + drafted.len(),
        );
        let mut list = div()
            .id("sessions")
            .flex()
            .flex_col()
            .flex_1()
            .overflow_y_scroll()
            .track_scroll(&self.sessions_scroll)
            .px(t.len(8.0))
            .gap(t.len(2.0));
        if !open_in_saved {
            list = list.child(row(
                "open",
                color,
                self.session.title.clone().into(),
                Some(line.clone().into()),
                line_color,
                "now".into(),
                true,
                false,
                t,
            ));
        }
        // A new session left with a draft stays in the list until it's opened again.
        for (i, (folder, draft)) in drafted.into_iter().enumerate() {
            let line = match folder == self.session.folder {
                true => format!("Draft: {}", first_line(draft)),
                false => format!("{} · Draft: {}", folder_name(folder), first_line(draft)),
            };
            let folder = folder.to_owned();
            let kept = row(
                ("new-draft", i),
                None,
                "New session".into(),
                Some(line.into()),
                Palette::muted().into(),
                "".into(),
                false,
                false,
                t,
            )
            .focus_visible(crate::ui::focus_ring)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.open(folder.clone(), None, cx)
            }));
            list = list.child(self.revealing(
                kept,
                ("new-draft-tab", i),
                &self.sessions_scroll,
                cx,
            ));
        }
        let mut group: Option<&str> = None;
        for (i, s) in self.saved.iter().take(SHOWN).enumerate() {
            let is_open = Some(&s.key) == open_key.as_ref();
            let label = group_of(now.saturating_sub(s.saved_ms));
            if group != Some(label) {
                group = Some(label);
                list = list.child(
                    div()
                        .px(t.len(10.0))
                        .pt(t.len(12.0))
                        .pb(t.len(4.0))
                        .text_size(t.small())
                        .text_color(Palette::faint())
                        .child(label),
                );
            }
            if is_open {
                list = list.child(row(
                    ("saved", i),
                    color,
                    self.session.title.clone().into(),
                    Some(line.clone().into()),
                    line_color,
                    age(now.saturating_sub(s.saved_ms)).into(),
                    true,
                    s.pinned,
                    t,
                ));
                continue;
            }
            let (folder, key) = (s.folder.clone(), s.key.clone());
            let mut note: Vec<String> = Vec::new();
            if s.folder != self.session.folder {
                note.push(folder_name(&s.folder).to_owned());
            }
            if let Some(place) = s.also_open {
                note.push(format!("Also open {}", place.short()));
            }
            let note: Option<SharedString> = (!note.is_empty()).then(|| note.join(" · ").into());
            let saved = row(
                ("saved", i),
                None,
                s.title.clone().into(),
                note,
                Palette::muted().into(),
                age(now.saturating_sub(s.saved_ms)).into(),
                false,
                s.pinned,
                t,
            )
            .focus_visible(crate::ui::focus_ring)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.open(folder.clone(), Some(key.clone()), cx)
            }));
            list = list.child(self.revealing(
                saved,
                ("saved-tab", i),
                &self.sessions_scroll,
                cx,
            ));
        }
        let folder = self.session.folder.clone();
        div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(width))
            .h_full()
            .bg(Palette::chrome())
            .border_r_1()
            .border_color(Palette::line())
            .child(
                pane_header("Sessions", Some(count.into()), t)
                    .child(
                        icon_button("new-session", Icon::Plus, false, t)
                            .tooltip(crate::tooltip::text(format!(
                                "New session  {}",
                                crate::ui::shortcut("N")
                            )))
                            .on_click(cx.listener(|this, _, _, cx| {
                                let folder = this.session.folder.clone();
                                this.open(folder, None, cx);
                            })),
                    )
                    .child(
                        icon_button("fold-sessions", Icon::ChevronsLeft, false, t)
                            .tooltip(crate::tooltip::text("Hide sessions"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.left_open = false;
                                this.left_narrow = false;
                                cx.notify();
                            })),
                    ),
            )
            .child(list)
            .child(
                div()
                    .id("folder")
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(t.len(8.0))
                    .m(t.len(8.0))
                    .p(t.len(10.0))
                    .rounded(Radius::CONTROL)
                    .border_1()
                    .border_color(Palette::line())
                    .cursor_pointer()
                    .hover(|s| s.bg(Palette::hover()))
                    .tab_index(0)
                    .focus_visible(crate::ui::focus_ring)
                    .tooltip(crate::tooltip::text("Open another folder"))
                    .on_click(cx.listener(|this, _, _, cx| this.choose_folder(cx)))
                    .child(Icon::Folder.view(t.icon(), Palette::text2()))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .min_w_0()
                            .child(div().truncate().child(folder_name(&folder).to_owned()))
                            .child(
                                div()
                                    .truncate()
                                    .font_family(face::MONO)
                                    .text_size(t.mono())
                                    .text_color(Palette::muted())
                                    .child(tilde(&folder)),
                            ),
                    )
                    .child(Icon::ChevronsUpdown.view(t.icon(), Palette::muted())),
            )
    }

    /// What the open session waits on you for, in a few words.
    pub(crate) fn needs_line(&self) -> String {
        if self.session.questions.is_some() {
            return "Has a question for you".into();
        }
        match self.session.approval.as_ref().map(|a| a.tool.as_str()) {
            Some("Bash" | "Shell" | "run_command" | "exec") => "Wants to run a command".into(),
            Some("Edit" | "Write" | "MultiEdit" | "NotebookEdit" | "apply_patch") => {
                "Wants to change a file".into()
            }
            Some(_) => "Wants your OK".into(),
            None => "Needs you".into(),
        }
    }

    /// "Step 47", "Thinking" or "Writing" for the running turn: the same word as the
    /// conversation header (see [`turnout_core::domain::transcript::Turn::activity`]).
    pub(crate) fn working_line(&self) -> String {
        match self.session.running() {
            Some(_)
                if self.session.workers.iter().any(|w| {
                    matches!(
                        w.state,
                        turnout_core::domain::team::WorkerState::Running
                            | turnout_core::domain::team::WorkerState::Starting
                    )
                }) =>
            {
                let n = self
                    .session
                    .workers
                    .iter()
                    .filter(|w| !matches!(w.state, turnout_core::domain::team::WorkerState::Failed))
                    .count();
                format!("Team of {n} working")
            }
            Some(turn) if turn.steps.last().is_some_and(|s| s.state == StepState::Running) => {
                format!("Step {}", turn.steps.len())
            }
            Some(turn) if turn.route.is_none() => "Choosing a model".into(),
            Some(turn) => turn.activity().into(),
            None => "Working".into(),
        }
    }
}

fn group_of(age_ms: u64) -> &'static str {
    match age_ms / 3_600_000 {
        0..=23 => "Today",
        24..=47 => "Yesterday",
        48..=167 => "This week",
        _ => "Earlier",
    }
}

#[allow(clippy::too_many_arguments)]
fn row(
    id: impl Into<gpui::ElementId>,
    status: Option<Hsla>,
    title: SharedString,
    line: Option<SharedString>,
    line_color: Hsla,
    when: SharedString,
    current: bool,
    pinned: bool,
    t: Type,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex()
        .gap(t.len(8.0))
        .px(t.len(10.0))
        .py(t.len(6.0))
        .rounded(Radius::CONTROL)
        .when(current, |d| d.bg(Palette::raised()))
        .when(!current, |d| {
            d.cursor_pointer().hover(|s| s.bg(Palette::hover()))
        })
        .child(
            div()
                .flex()
                .items_center()
                .h(t.len(20.0))
                .child(dot(status)),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .truncate()
                        .when(current, |d| d.font_weight(FontWeight::MEDIUM))
                        .text_color(if current {
                            Palette::text()
                        } else {
                            Palette::text2()
                        })
                        .child(title),
                )
                .when_some(line, |d, l| {
                    d.child(
                        div()
                            .truncate()
                            .text_size(t.small())
                            .text_color(line_color)
                            .child(l),
                    )
                }),
        )
        .child(
            div()
                .flex()
                .flex_none()
                .items_center()
                .h(t.len(20.0))
                .gap(t.len(4.0))
                .text_size(t.small())
                .text_color(Palette::muted())
                .when(pinned, |d| d.child(Icon::Pin.view(t.small(), Palette::muted())))
                .child(when),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ages_read_short() {
        assert_eq!(age(10_000), "now");
        assert_eq!(age(5 * 60_000), "5m");
        assert_eq!(age(3 * 3_600_000), "3h");
        assert_eq!(age(2 * 86_400_000), "2d");
    }

    #[test]
    fn the_header_counts_active_sessions_or_else_the_rows_shown() {
        assert_eq!(header_count(1, 3), "1 active");
        assert_eq!(header_count(0, 2), "2");
    }

    #[test]
    fn folders_read_by_their_last_part() {
        assert_eq!(folder_name("/home/r/proj/parser/"), "parser");
        assert_eq!(folder_name("C:\\code\\app"), "app");
        assert_eq!(group_of(1000), "Today");
        assert_eq!(group_of(30 * 3_600_000), "Yesterday");
    }
}
