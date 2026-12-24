//! What's new, and About: which Turnout and which Kael this is, and what changed in each.

use gpui::{div, prelude::*, Context, Div};
use turnout_core::domain::changelog::{parts, releases, Part};
use turnout_core::infrastructure::engine::KAEL_VERSION;

use super::{heading, note, note_of};
use crate::conversation::styled;
use crate::prose::inline;
use crate::theme::{face, Palette, Type};
use crate::ui::Button;
use crate::window::Workspace;

const TURNOUT_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Turnout's own changelog and Kael's, as built into this copy.
const OF_TURNOUT: &str = include_str!("../../../../CHANGELOG.md");
const OF_KAEL: &str = include_str!("../../../../../CHANGELOG.md");

/// How many changes of one version show at first.
const FIRST: usize = 5;

/// What stands beside the name of a version: the one this copy is, or `None` for another.
fn yours(version: &str, own: &str) -> Option<&'static str> {
    (version == own).then_some("You're on this one")
}

/// How a part of Turnout's changelog is called, and what stands beside it. What no version has yet
/// is in this copy all the same: the list is the one it was built with.
fn called(part: &Part) -> (String, Option<&'static str>) {
    match &part.version {
        Some(version) => (format!("Turnout {version}"), yours(version, TURNOUT_VERSION)),
        None => (format!("Turnout, since {TURNOUT_VERSION}"), Some("In your copy already")),
    }
}

/// A version's name, and muted words beside it.
fn named(name: String, beside: Option<&'static str>, t: Type) -> Div {
    div()
        .flex()
        .flex_wrap()
        .items_baseline()
        .gap_x(t.len(10.0))
        .child(div().font_family(face::MONO).text_size(t.mono()).child(name))
        .children(beside.map(|words| {
            div().text_size(t.small()).text_color(Palette::muted()).child(words)
        }))
}

fn section(t: Type, first: bool) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(t.len(6.0))
        .py(t.len(16.0))
        .when(!first, |d| d.border_t_1().border_color(Palette::line()))
}

/// What the "Show more" of a part is kept under among the window's folds.
fn fold(part: &Part) -> &'static str {
    match part.version {
        Some(_) => "news of a version",
        None => "news since",
    }
}

impl Workspace {
    pub(super) fn whats_new(&self, t: Type, cx: &mut Context<Self>) -> impl IntoElement {
        let own = parts(OF_TURNOUT);
        let mut turnout = div().flex().flex_col();
        for (i, part) in own.iter().enumerate() {
            let (name, beside) = called(part);
            let fold = fold(part);
            let all = self.folds.contains(fold);
            let shown = if all { part.changes.len() } else { FIRST };
            let more = part.changes.len().saturating_sub(shown);
            let changes = part.changes.iter().take(shown).map(|change| {
                div()
                    .flex()
                    .flex_col()
                    .gap(t.len(2.0))
                    .py(t.len(4.0))
                    .child(div().child(styled(&inline(&change.title))))
                    .children((!change.about.is_empty()).then(|| {
                        div()
                            .text_size(t.small())
                            .text_color(Palette::text2())
                            .child(styled(&inline(&change.about)))
                    }))
            });
            turnout = turnout.child(
                section(t, i == 0)
                    .child(named(name, beside, t))
                    .children(changes)
                    .children((more > 0).then(|| {
                        let button = Button::new(("more-news", i), format!("Show {more} more"));
                        div().flex().child(button.render(t).on_click(cx.listener(move |this, _, _, cx| {
                            this.folds.insert(fold);
                            cx.notify();
                        })))
                    })),
            );
        }
        let mut kael = div().flex().flex_col();
        for (i, release) in releases(OF_KAEL, 8).iter().enumerate() {
            kael = kael.child(
                section(t, i == 0)
                    .child(named(format!("Kael {}", release.version), yours(&release.version, KAEL_VERSION), t))
                    .child(div().text_color(Palette::text2()).child(styled(&inline(&release.summary)))),
            );
        }
        div()
            .flex()
            .flex_col()
            .child(heading("Turnout"))
            .child(note("The window you are in.", t))
            .child(turnout)
            .child(heading("Kael").mt(gpui::px(16.0)))
            .child(note("What Turnout runs on, and what you use in the terminal.", t))
            .child(kael)
    }
}

pub(super) fn about(t: Type) -> impl IntoElement {
    let version = |name: String| div().child(name);
    div()
        .flex()
        .flex_col()
        .gap(t.len(6.0))
        .child(version(format!("Turnout {TURNOUT_VERSION}")))
        .child(version(format!("Kael {KAEL_VERSION}")))
        .child(note_of(
            "Turnout is Kael in a window: the same engine, chats and settings as the terminal.".into(),
            t,
        ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_version_this_copy_is_says_so() {
        let part = |version: Option<&str>| Part { version: version.map(Into::into), changes: Vec::new() };
        let beside = |version| called(&part(version)).1;
        assert_eq!(beside(Some(TURNOUT_VERSION)), Some("You're on this one"));
        assert_eq!(beside(None), Some("In your copy already"));
        assert_eq!(beside(Some(KAEL_VERSION)), None, "Kael's version isn't Turnout's");
        assert_eq!(yours(KAEL_VERSION, KAEL_VERSION), Some("You're on this one"));
        let marked = releases(OF_KAEL, 8).into_iter().filter(|r| yours(&r.version, KAEL_VERSION).is_some());
        assert!(marked.count() <= 1);
        assert_ne!(TURNOUT_VERSION, KAEL_VERSION);
    }

    #[test]
    fn each_part_of_the_news_is_named_after_its_program() {
        for part in parts(OF_TURNOUT) {
            assert!(called(&part).0.starts_with("Turnout"));
        }
        let newer = Part { version: Some("9.0.0".into()), changes: Vec::new() };
        assert_eq!(called(&newer), ("Turnout 9.0.0".to_owned(), None));
    }
}
