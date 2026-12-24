//! The About page: which Turnout and which Kael this is, where they keep their settings, and what
//! changed in each.

use std::path::PathBuf;

use gpui::{div, prelude::*, ClipboardItem, Context, Div};
use turnout_core::domain::changelog::{parts, releases, Part};
use turnout_core::domain::settings::Setting;
use turnout_core::infrastructure::engine::{settings_files_problems, KAEL_VERSION};

use super::parts::{buttons, card, failure, group, padded, row, says, small};
use crate::conversation::styled;
use crate::icon::Icon;
use crate::prose::inline;
use crate::sessions::tilde;
use crate::theme::{face, Palette, Type};
use crate::ui::Kind;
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

/// What the "Show more" of a part is kept under among the window's folds.
fn fold(part: &Part) -> &'static str {
    match part.version {
        Some(_) => "news of a version",
        None => "news since",
    }
}

/// What the news of Kael are kept under there.
const KAEL_FOLD: &str = "news of Kael";

/// The newest change in Turnout: news once it is another one than the person has seen.
pub(crate) fn newest() -> String {
    let first = parts(OF_TURNOUT).into_iter().find_map(|part| part.changes.into_iter().next());
    first.map(|change| change.title).unwrap_or_default()
}

/// The folder with Kael's settings.
fn kael_folder() -> Option<PathBuf> {
    // A test's window shows none of the folders of who runs it.
    if cfg!(test) {
        return None;
    }
    turnout_core::infrastructure::engine::settings_folder()
}

/// One change, its first words and the rest.
fn change(title: &str, about: &str, t: Type) -> Div {
    let about = (!about.is_empty()).then(|| div().text_size(t.small()).text_color(Palette::text2()).child(styled(&inline(about))));
    padded(div().flex().flex_col().gap(t.len(2.0)).child(div().child(styled(&inline(title)))).children(about), t)
}

impl Workspace {
    pub(super) fn about_page(&self, t: Type, cx: &mut Context<Self>) -> Div {
        let rows = [
            (Setting::Versions, self.versions_row(t, cx)),
            (Setting::Setup, self.setup_row(t, cx)),
            (Setting::Files, self.files_row(t, cx)),
        ];
        let rows = rows.map(|(setting, row)| self.spot(setting, row, t));
        let news = div().flex().flex_col().gap(t.len(16.0)).child(self.news_of_turnout(t, cx)).child(self.news_of_kael(t, cx));
        div().flex().flex_col().gap(t.len(20.0)).child(card(rows)).child(self.spot_card(Setting::News, news, t))
    }

    pub(super) fn versions_row(&self, t: Type, cx: &mut Context<Self>) -> Div {
        let versions = format!("Turnout {TURNOUT_VERSION}, Kael {KAEL_VERSION}");
        let label = if self.prefs.copied { "Copied" } else { "Copy versions" };
        let copy = self.press("copy-versions", label, Kind::Secondary, t, cx, move |this, _, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(versions.clone()));
            this.prefs.copied = true;
        });
        row(
            format!("Turnout {TURNOUT_VERSION}"),
            format!("With Kael {KAEL_VERSION}: the same engine, chats and settings as the terminal."),
            copy,
            t,
        )
    }

    pub(super) fn setup_row(&self, t: Type, cx: &mut Context<Self>) -> Div {
        let check = self.press("check-setup", "Check", Kind::Secondary, t, cx, |this, _, _| {
            let done = crate::elsewhere::stay_in_terminal("kael doctor");
            this.prefs.no_terminal = done.err().map(|why| format!("Couldn't open a terminal: {why}. Run kael doctor in one."));
        });
        let about = "Opens a terminal, where Kael looks at your AIs and settings, and says what to fix.";
        let failed = self.prefs.no_terminal.clone().map(|why| failure(why, t));
        let words = says(Setting::Setup.title(), std::iter::once(small(about, t)).chain(failed), t).min_w(t.len(220.0));
        padded(div().flex().flex_wrap().items_center().gap(t.len(12.0)).child(words).child(check), t)
    }

    pub(super) fn files_row(&self, t: Type, cx: &mut Context<Self>) -> Div {
        let is = |of: Option<PathBuf>, whose: &str| of.map(|folder| format!("{whose} {}.", tilde(&folder.display().to_string())));
        let folders = [is(kael_folder(), "Kael's, which the terminal uses too, is"), is(super::folder(), "Turnout's own is")];
        let about = folders.into_iter().flatten().collect::<Vec<_>>().join(" ");
        // One that isn't there yet is made with the first setting that goes in it.
        let there = |of: Option<PathBuf>| of.filter(|folder| folder.is_dir());
        let (kael, turnout) = (there(kael_folder()), there(super::folder()));
        let both = kael.is_some() && turnout.is_some();
        let mut open = buttons(t);
        for (id, of, name) in [("open-kael-folder", kael, "Open Kael's"), ("open-turnout-folder", turnout, "Open Turnout's")] {
            let Some(folder) = of else { continue };
            let label = if both { name } else { "Open" };
            open = open.child(self.press(id, label, Kind::Secondary, t, cx, move |_, _, cx| cx.open_with_system(&folder)));
        }
        let read = "Turnout reads Kael's config.env when it starts, so start it again after you change that file.";
        let wrong = settings_files_problems().iter().map(|why| failure(format!("Doesn't count: {why}"), t));
        let words = says(Setting::Files.title(), [small(about, t), small(read, t)].into_iter().chain(wrong), t).min_w(t.len(260.0));
        padded(div().flex().flex_wrap().items_center().gap(t.len(12.0)).child(words).child(open), t)
    }

    fn news_of_turnout(&self, t: Type, cx: &mut Context<Self>) -> Div {
        let mut all = div().flex().flex_col().gap(t.len(16.0));
        for (i, part) in parts(OF_TURNOUT).iter().enumerate() {
            let (name, beside) = called(part);
            let fold = fold(part);
            let shown = if self.folds.contains(fold) { part.changes.len() } else { FIRST };
            let more = part.changes.len().saturating_sub(shown);
            let mut rows: Vec<Div> = part.changes.iter().take(shown).map(|c| change(&c.title, &c.about, t)).collect();
            if more > 0 {
                let button = self.press(format!("more-news-{i}"), format!("Show {more} more"), Kind::Quiet, t, cx, move |this, _, _| {
                    this.folds.insert(fold);
                });
                rows.push(padded(div().flex().child(button), t).py(t.len(6.0)));
            }
            let title = if i == 0 { format!("{} in {name}", Setting::News.title()) } else { name };
            all = all.child(group(title, beside.map(|words| small(words, t)), rows, t));
        }
        all
    }

    /// Folded: it is the other program's.
    fn news_of_kael(&self, t: Type, cx: &mut Context<Self>) -> Div {
        let open = self.folds.contains(KAEL_FOLD);
        let icon = if open { Icon::ChevronDown } else { Icon::ChevronRight };
        let fold = padded(
            div()
                .flex()
                .items_center()
                .gap(t.len(16.0))
                .child(says(format!("What's new in Kael {KAEL_VERSION}"), [small("What Turnout runs on, and what you use in the terminal.", t)], t))
                .child(icon.view(t.icon(), Palette::muted())),
            t,
        );
        let fold = fold.id("kael-news").relative().focus_visible(crate::ui::focus_ring);
        let fold = self.revealing(fold, "kael-news-tab", &self.page_scroll(t), cx).cursor_pointer().on_click(cx.listener(|this, _, _, cx| {
            if !this.folds.remove(KAEL_FOLD) {
                this.folds.insert(KAEL_FOLD);
            }
            cx.notify();
        }));
        let news = if open { releases(OF_KAEL, 8) } else { Vec::new() };
        let news = news.iter().map(|release| {
            let name = named(format!("Kael {}", release.version), yours(&release.version, KAEL_VERSION), t);
            let what = div().text_size(t.small()).text_color(Palette::text2()).child(styled(&inline(&release.summary)));
            padded(div().flex().flex_col().gap(t.len(2.0)).child(name).child(what), t)
        });
        card(std::iter::once(div().child(fold)).chain(news.collect::<Vec<_>>()))
    }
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
